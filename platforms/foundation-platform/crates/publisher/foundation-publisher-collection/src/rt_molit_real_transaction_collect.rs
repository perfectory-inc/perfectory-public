//! 국토교통부 실거래가 from the `rt.molit.go.kr` 조건별 자료제공 bulk export, scheduled (root ADR-0348).
//!
//! The unit is one (dataset, 계약 달) nationwide CSV: the provider allows one month per nationwide
//! export and answers every row of it (95,786 for 2025-09 아파트 전월세, measured). A run plans the
//! months it owes from its state and the contract (`plan_work`): the recent months first (age 0-2,
//! asked again daily), then the older refresh tiers (3-12 weekly, 13-24 monthly: cancellations
//! arrive up to 442 days after a contract), then the history never asked: first the newest
//! `recent_history_months` of every dataset, newest month first across them all, then the older rest,
//! the industrial datasets first, each newest month first (root ADR-0479). Any hour, at normal speed (사장 결정 2026-10-31): `concurrency` exports
//! in flight on one session, at most `max_downloads_per_run` a run and `daily_download_limit` a KST
//! day (the provider's own limit is 100 downloads a day).
//!
//! Every export lands content-qualified (`export--sha256-<hex>.csv`): a month whose bytes did not
//! change since its last pull is not written again, and one whose bytes changed lands beside the
//! earlier object (append-only). The state is saved after every export, so a stopped run loses at
//! most the export in flight.
//!
//! Every request waits for the site's adaptive rate (root ADR-0629, no fixed spacing). A busy
//! answer (HTTP 429 or a 5xx) is asked again after the shared retry backoff, `retry.attempts` times
//! at most. An outright refusal (HTTP 403, or a page where JSON or CSV belongs), or a busy answer that
//! outlasts the retries, ends the run, fails it (the unit's failure alert) and waits: the n-th refusal
//! in a row waits `manners.refusal_waits_seconds[n]` (the last repeats), runs inside the wait send
//! no request, and the first run after it asks the provider again; an export answered resets the
//! count (root ADR-0446). Every refusal is appended to `refusals.jsonl`. No file stops a run and no
//! person clears anything; a `refused.json` left by the old collector is recorded there once as
//! legacy and never read again. The provider's daily-limit answer ends the run and waits for the
//! next KST day. Any other provider error fails the run.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use collection_application::{
    plan_rt_molit_real_transaction_export_content_addressed, RtMolitExportScope,
    RtMolitRealTransactionExportPlanInput, RtMolitRealTransactionExportRequest,
};
use foundation_shared_kernel::settings::{self, non_blank};
use outbound_http_infrastructure::{
    execute_retryable, AttemptError, OutboundHttpError, ProviderRate, ResilienceAudit,
    ResilienceCtx, ResiliencePolicy,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};

use crate::public_data_control_support::write_json_file;
use crate::rt_molit_real_transaction_export_ingest::{
    persist_plan, RtMolitBusy, RtMolitExportClient, RtMolitExportIngestConfig,
    RtMolitExportIngestInput, RtMolitRefusal,
};

/// `datasets/sources/rt-molit/rt-molit-real-transaction.contract.json`, as compiled in.
pub const CONTRACT_JSON: &str =
    include_str!("../../../../datasets/sources/rt-molit/rt-molit-real-transaction.contract.json");
const STATE_SCHEMA: &str = "foundation-platform.rt_molit_real_transaction_state.v1";
const MANIFEST_SCHEMA: &str = "foundation-platform.rt_molit_real_transaction_collect.v1";
const KST_HOURS: i64 = 9;

#[derive(Clone, Debug, Deserialize)]
pub struct Dataset {
    pub thing_code: String,
    pub deal_type_code: String,
    /// The first 계약 달 the provider holds (`YYYY-MM`, measured; root ADR-0348).
    pub first_month: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Tier {
    pub max_age_months: u32,
    pub every_days: i64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Retry {
    pub attempts: u32,
    pub initial_backoff_seconds: u64,
    pub max_backoff_seconds: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Manners {
    pub concurrency: usize,
    pub max_downloads_per_run: u32,
    pub daily_download_limit: u32,
    pub run_time_budget_seconds: u64,
    pub retry: Retry,
    /// After the n-th refusal in a row the collector waits the n-th of these (the last repeats).
    pub refusal_waits_seconds: Vec<u64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SourceContract {
    pub base_url: String,
    pub user_agent: String,
    pub manners: Manners,
    /// Words of the provider's count-check error that mean its daily download limit is spent.
    pub daily_limit_messages: Vec<String>,
    #[serde(flatten)]
    pub plan: MonthPlan,
    pub datasets: BTreeMap<String, Dataset>,
}

/// Which months a real-transaction collector owes and in what order (root ADR-0348 §4, ADR-0479):
/// one plan for every channel, so the data.go.kr RTMS lane asks months as this export did (it reads
/// this contract's, `Default` only until it does).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct MonthPlan {
    pub refresh_tiers: Vec<Tier>,
    /// How many whole months before the current one every dataset fills first, month by month
    /// across them all, before the older history goes by `priority` (root ADR-0479).
    pub recent_history_months: u32,
    pub priority: Vec<String>,
}

impl MonthPlan {
    fn priority_of(&self, name: &str) -> usize {
        self.priority
            .iter()
            .position(|p| p == name)
            .unwrap_or(self.priority.len())
    }

    fn tier_of(&self, age: i32) -> Option<usize> {
        let age = u32::try_from(age).unwrap_or(0);
        self.refresh_tiers
            .iter()
            .position(|tier| age <= tier.max_age_months)
    }

    /// # Errors
    /// When the tiers do not grow in age.
    pub fn check(&self) -> anyhow::Result<()> {
        ensure!(
            self.refresh_tiers
                .windows(2)
                .all(|w| w[0].max_age_months < w[1].max_age_months),
            "refresh_tiers must grow in max_age_months"
        );
        Ok(())
    }
}

/// The compiled-in contract, checked.
///
/// # Errors
/// When the contract does not parse or names a bad month, tier order or concurrency.
pub fn source_contract() -> anyhow::Result<SourceContract> {
    let contract: SourceContract = serde_json::from_str(CONTRACT_JSON)
        .context("rt-molit-real-transaction.contract.json is not valid")?;
    let mut pairs = std::collections::BTreeSet::new();
    for (name, dataset) in &contract.datasets {
        month_index(&dataset.first_month)
            .with_context(|| format!("{name}: first_month {:?}", dataset.first_month))?;
        ensure!(
            pairs.insert((&dataset.thing_code, &dataset.deal_type_code)),
            "{name}: its thing/deal codes already name another dataset"
        );
    }
    contract.plan.check()?;
    ensure!(
        (1..=4).contains(&contract.manners.concurrency),
        "manners.concurrency must be 1 to 4 (root ADR-0348 §2)"
    );
    ensure!(
        contract.manners.retry.attempts >= 1,
        "manners.retry.attempts must be at least 1"
    );
    ensure!(
        !contract.manners.refusal_waits_seconds.is_empty()
            && contract
                .manners
                .refusal_waits_seconds
                .iter()
                .all(|&w| w > 0),
        "manners.refusal_waits_seconds must hold at least one wait above 0 (root ADR-0446)"
    );
    Ok(contract)
}

/// A calendar month as `year * 12 + (month - 1)`.
pub type Month = i32;

/// `YYYY-MM` or `YYYYMM` as a [`Month`].
///
/// # Errors
/// When the text is not a month.
pub fn month_index(text: &str) -> anyhow::Result<Month> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    ensure!(digits.len() == 6, "not a YYYY-MM month: {text:?}");
    let year: i32 = digits[..4].parse()?;
    let month: i32 = digits[4..].parse()?;
    ensure!((1..=12).contains(&month), "not a month: {text:?}");
    Ok(year * 12 + month - 1)
}

#[must_use]
pub fn yyyymm(month: Month) -> String {
    format!("{:04}{:02}", month.div_euclid(12), month.rem_euclid(12) + 1)
}

fn month_dates(month: Month) -> anyhow::Result<(NaiveDate, NaiveDate)> {
    let year = month.div_euclid(12);
    let number = u32::try_from(month.rem_euclid(12) + 1)?;
    let first = NaiveDate::from_ymd_opt(year, number, 1).context("a month's first day")?;
    let next = if number == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, number + 1, 1)
    }
    .context("the next month's first day")?;
    Ok((first, next.pred_opt().context("a month's last day")?))
}

fn kst(at: DateTime<Utc>) -> chrono::NaiveDateTime {
    (at + chrono::Duration::hours(KST_HOURS)).naive_utc()
}

fn kst_month(at: DateTime<Utc>) -> Month {
    let date = kst(at).date();
    date.year() * 12 + i32::try_from(date.month0()).unwrap_or(0)
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub kst_date: Option<NaiveDate>,
    pub downloads: u32,
    /// The provider answered its daily-limit message on this day.
    #[serde(default)]
    pub provider_limit_reached: bool,
}

/// One (dataset, month): when it was last read whole, and the checksum of that export.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct MonthMark {
    pub completed_utc: Option<DateTime<Utc>>,
    pub checksum_sha256: Option<String>,
    pub provider_count: Option<u64>,
    /// The stored export passed `export_problem` (root ADR-0364). A month stored before that check,
    /// or by a run that stored an export the check would refuse, is owed again at once.
    #[serde(default)]
    pub verified: bool,
    /// For a channel that asks by 시군구 (data.go.kr), the digest of the 시군구 the month was asked for:
    /// a month asked for another list, or before the list was recorded, is owed again at once.
    #[serde(default)]
    pub districts_sha256: Option<String>,
}

/// The refusals in a row and when the provider is asked again (root ADR-0446).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RefusalWait {
    pub in_a_row: u32,
    pub ask_again_utc: Option<DateTime<Utc>>,
}

impl RefusalWait {
    /// Counts one more refusal at `now` and sets when to ask again.
    pub fn refused(&mut self, manners: &Manners, now: DateTime<Utc>) {
        self.in_a_row = self.in_a_row.saturating_add(1);
        let step = usize::try_from(self.in_a_row - 1).unwrap_or(usize::MAX);
        let wait = manners
            .refusal_waits_seconds
            .get(step)
            .or(manners.refusal_waits_seconds.last())
            .copied()
            .unwrap_or(0);
        self.ask_again_utc =
            Some(now + chrono::Duration::seconds(i64::try_from(wait).unwrap_or(i64::MAX)));
    }

    #[must_use]
    pub fn waiting(&self, now: DateTime<Utc>) -> bool {
        self.ask_again_utc.is_some_and(|at| now < at)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub budget: Budget,
    #[serde(default)]
    pub refusal: RefusalWait,
    /// `"<dataset>/<YYYYMM>"` → its mark.
    #[serde(default)]
    pub months: BTreeMap<String, MonthMark>,
}

#[must_use]
pub fn month_key(dataset: &str, month: Month) -> String {
    format!("{dataset}/{}", yyyymm(month))
}

impl State {
    fn load(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw: JsonValue = serde_json::from_slice(
            &std::fs::read(path).with_context(|| format!("failed to read {}", path.display()))?,
        )
        .with_context(|| format!("{} is not JSON", path.display()))?;
        ensure!(
            raw["schema_version"] == STATE_SCHEMA,
            "{} is not a {STATE_SCHEMA} file",
            path.display()
        );
        serde_json::from_value(raw["state"].clone())
            .with_context(|| format!("{} does not hold a state", path.display()))
    }

    fn save(&self, path: &Path) -> anyhow::Result<()> {
        let tmp = path.with_extension("json.tmp");
        write_json_file(
            &tmp,
            &json!({"schema_version": STATE_SCHEMA, "state": self}),
        )?;
        std::fs::rename(&tmp, path).with_context(|| format!("failed to install {}", path.display()))
    }

    pub fn roll_budget(&mut self, now: DateTime<Utc>) {
        let today = kst(now).date();
        if self.budget.kst_date != Some(today) {
            self.budget = Budget {
                kst_date: Some(today),
                ..Budget::default()
            };
        }
    }
}

/// Why a month is owed, in the order a run asks them (root ADR-0348 §4).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
pub enum Stage {
    /// A month of the first refresh tier (age 0-2), asked again daily.
    Recent,
    /// A month whose stored export was never checked (root ADR-0364), or that was asked for other
    /// 시군구 than a month is asked for now: asked again at once, whatever its age, so a clean copy
    /// lands beside the earlier one.
    Recheck,
    /// A later refresh tier (`tier` is its index in the contract).
    Refresh { tier: usize },
    /// A month never read whole within `recent_history_months` of the current one: every dataset's,
    /// newest month first across them all (`newest_first` is the negated month), so each fills its
    /// recent years before any dataset's older ones (root ADR-0479).
    RecentHistory { newest_first: Month },
    /// A month never read whole, older than that: the history.
    Backfill,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct WorkItem {
    pub stage: Stage,
    pub priority: usize,
    /// Newest month first: the negated month index.
    pub newest_first: Month,
    pub dataset: String,
    pub month: Month,
}

/// Every month owed now, in asking order.
///
/// # Errors
/// When a dataset's first month does not parse.
pub fn plan_work(
    contract: &SourceContract,
    state: &State,
    now: DateTime<Utc>,
) -> anyhow::Result<Vec<WorkItem>> {
    let first_months = contract
        .datasets
        .iter()
        .map(|(name, dataset)| (name.as_str(), dataset.first_month.as_str()));
    plan_months(&contract.plan, first_months, &state.months, None, now)
}

/// Every month owed now of the datasets `first_months` names (each from its first month), given the
/// marks of the months read so far, in asking order. `districts` is the digest of the 시군구 a channel
/// that asks by 시군구 asks a month for now (`MonthMark::districts_sha256`); `None` for the export.
///
/// # Errors
/// When a dataset's first month does not parse.
pub fn plan_months<'a>(
    plan: &MonthPlan,
    first_months: impl IntoIterator<Item = (&'a str, &'a str)>,
    months: &BTreeMap<String, MonthMark>,
    districts: Option<&str>,
    now: DateTime<Utc>,
) -> anyhow::Result<Vec<WorkItem>> {
    let current = kst_month(now);
    let mut work = Vec::new();
    for (name, first_month) in first_months {
        for month in month_index(first_month)?..=current {
            let mark = months.get(&month_key(name, month));
            let completed = mark.and_then(|mark| mark.completed_utc);
            let tier = plan.tier_of(current - month);
            let unchecked = completed.is_some()
                && !mark.is_some_and(|mark| {
                    mark.verified
                        && districts
                            .is_none_or(|asked| mark.districts_sha256.as_deref() == Some(asked))
                });
            let recent_history =
                u32::try_from(current - month).is_ok_and(|age| age <= plan.recent_history_months);
            let stage = match (completed, tier) {
                _ if unchecked => Stage::Recheck,
                (None, Some(0)) => Stage::Recent,
                (None, _) if recent_history => Stage::RecentHistory {
                    newest_first: -month,
                },
                (None, _) => Stage::Backfill,
                (Some(at), Some(tier)) => {
                    if now - at < chrono::Duration::days(plan.refresh_tiers[tier].every_days) {
                        continue;
                    }
                    if tier == 0 {
                        Stage::Recent
                    } else {
                        Stage::Refresh { tier }
                    }
                }
                (Some(_), None) => continue,
            };
            work.push(WorkItem {
                stage,
                priority: plan.priority_of(name),
                newest_first: -month,
                dataset: name.to_owned(),
                month,
            });
        }
    }
    work.sort();
    Ok(work)
}

/// How one export ended.
#[derive(Debug)]
pub enum Asked {
    /// The export's bytes and the provider's count.
    Export { count: u64, bytes: Vec<u8> },
    /// The provider's daily download limit is spent.
    DailyLimit(String),
}

/// Reads an error of the client: a refusal stays a refusal, the provider's daily-limit message is
/// [`Asked::DailyLimit`], anything else is the run's failure.
fn classify(contract: &SourceContract, error: anyhow::Error) -> anyhow::Result<Asked> {
    if error.downcast_ref::<RtMolitRefusal>().is_some() {
        return Err(error);
    }
    let text = format!("{error:#}");
    if contract
        .daily_limit_messages
        .iter()
        .any(|words| text.contains(words.as_str()))
    {
        return Ok(Asked::DailyLimit(text));
    }
    Err(error)
}

/// An export the provider answered that does not hold what was asked (root ADR-0364): its rows are
/// not the count check's, its row numbers do not run 1..N, or its preamble names other dates. Asked
/// again in a new session; never landed in Bronze.
#[derive(Debug)]
pub struct InconsistentExport(pub String);

impl std::fmt::Display for InconsistentExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "rt.molit.go.kr export inconsistent: {}", self.0)
    }
}

impl std::error::Error for InconsistentExport {}

/// Why an export is not the one asked for, or None when it is.
///
/// The provider keeps an export's search conditions in its session: two exports in flight on one
/// session answered one with the other's rows (2026-10-30: 오피스텔 전월세 2026-10, 13,180 rows by
/// the count check, landed with 14-column 토지 rows after them). Checked here, from the bytes:
/// the preamble's 계약일자 is the month asked, the data rows are the count check's, and their `NO`
/// runs 1..N.
#[must_use]
pub fn export_problem(
    bytes: &[u8],
    count: u64,
    request: &RtMolitRealTransactionExportRequest,
) -> Option<String> {
    let (text, _, _) = encoding_rs::EUC_KR.decode(bytes);
    let mut lines = text.split('\n').map(|line| line.trim_end_matches('\r'));
    let dates = format!(
        "계약일자 : {} ~ {}",
        request.contract_from, request.contract_to
    );
    let mut saw_dates = false;
    let mut header = false;
    for line in lines.by_ref() {
        if line.contains(&dates) {
            saw_dates = true;
        }
        if line.starts_with("\"NO\"") {
            header = true;
            break;
        }
    }
    if !header {
        return Some("no header line".to_owned());
    }
    if !saw_dates {
        return Some(format!("the preamble does not name {dates}"));
    }
    let mut rows = 0_u64;
    for line in lines.filter(|line| !line.trim().is_empty()) {
        rows += 1;
        let number = line
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next());
        if number != Some(rows.to_string().as_str()) {
            return Some(format!("row {rows} is numbered {number:?}"));
        }
    }
    (rows != count).then(|| format!("{rows} rows against the count check's {count}"))
}

/// One export with the contract's retries, each attempt in a session of its own.
///
/// A busy answer is asked again, as is an inconsistent export, after the shared retry backoff
/// (`outbound_http_infrastructure::execute_retryable`, exponential with full jitter between the
/// contract's two bounds); every request waits for the site's adaptive rate (root ADR-0629). A busy
/// answer that outlasts the retries becomes a refusal (the site keeps saying no), an export still
/// inconsistent stays an [`InconsistentExport`].
async fn fetch_with_retry(
    contract: &SourceContract,
    client: &RtMolitExportClient,
    request: &RtMolitRealTransactionExportRequest,
    rate: &ProviderRate,
) -> anyhow::Result<crate::rt_molit_real_transaction_export_ingest::RtMolitFetchedExport> {
    let retry = &contract.manners.retry;
    let policy = ResiliencePolicy {
        max_attempts: retry.attempts.saturating_add(1),
        initial_backoff: Duration::from_secs(retry.initial_backoff_seconds),
        max_backoff: Duration::from_secs(retry.max_backoff_seconds),
        jitter: true,
        // The executor reads only the attempts and the backoff; the session's client has the timeouts.
        ..outbound_http_infrastructure::HUB
    };
    let audit = ResilienceAudit::new("rt.molit.go.kr");
    let ctx = ResilienceCtx {
        breaker: None,
        policy: &policy,
        audit: &audit,
    };
    let last = std::sync::Mutex::new(None::<anyhow::Error>);
    let keep = |error: anyhow::Error| {
        let message = format!("{error:#}");
        *last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(error);
        message
    };
    let fetched = execute_retryable(&ctx, || async {
        let fetched = match client.open_session().await {
            Ok(session) => client.fetch_in_session(&session, request, rate).await,
            Err(error) => Err(error),
        };
        match fetched {
            Ok(export) => match export_problem(&export.raw_payload, export.provider_count, request)
            {
                None => Ok(export),
                Some(problem) => Err(AttemptError::Retryable {
                    message: keep(anyhow::Error::new(InconsistentExport(problem))),
                    retry_after: None,
                }),
            },
            Err(error) if error.downcast_ref::<RtMolitBusy>().is_some() => {
                Err(AttemptError::Retryable {
                    message: keep(error),
                    retry_after: None,
                })
            }
            Err(error) => Err(AttemptError::Fatal(OutboundHttpError::new(keep(error)))),
        }
    })
    .await;
    match fetched {
        Ok(export) => Ok(export),
        Err(exhausted) => {
            let error = last
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
                .unwrap_or_else(|| anyhow::anyhow!("{exhausted}"));
            if error.downcast_ref::<RtMolitBusy>().is_some() {
                return Err(RtMolitRefusal(format!(
                    "still busy after {} retries: {error:#}",
                    retry.attempts
                ))
                .into());
            }
            Err(error)
        }
    }
}

/// What one run did.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct RunReport {
    pub owed_at_start: usize,
    pub owed_by_stage: BTreeMap<String, usize>,
    pub exports: usize,
    pub written: usize,
    pub unchanged: usize,
    pub rows: u64,
    /// Exports still inconsistent after the retries (root ADR-0364): not landed, asked again next run.
    pub inconsistent: Vec<String>,
    /// `run_limit`, `daily_limit`, `provider_daily_limit`, `time_budget`, `refusal_wait`.
    pub stopped_by: Option<String>,
}

fn stage_name(stage: Stage) -> String {
    match stage {
        Stage::Recent => "recent".to_owned(),
        Stage::Recheck => "recheck".to_owned(),
        Stage::Refresh { tier } => format!("refresh_tier_{tier}"),
        Stage::RecentHistory { .. } => "recent_history".to_owned(),
        Stage::Backfill => "backfill".to_owned(),
    }
}

struct Config {
    base_uri: String,
    live_write: bool,
    output_dir: PathBuf,
    state_dir: PathBuf,
}

/// The settings of the rt.molit.go.kr collector (root ADR-0410 R1).
#[derive(clap::Args, Clone, Debug)]
pub struct RtMolitCollectSettings {
    #[arg(long = "rt-molit-collect-base-uri", env = "FOUNDATION_PLATFORM_RT_MOLIT_COLLECT_BASE_URI", value_parser = non_blank)]
    base_uri: Option<String>,
    #[arg(long = "rt-molit-collect-live-write", env = "FOUNDATION_PLATFORM_RT_MOLIT_COLLECT_LIVE_WRITE", value_parser = non_blank)]
    live_write: Option<String>,
    #[arg(long = "rt-molit-collect-output-dir", env = "FOUNDATION_PLATFORM_RT_MOLIT_COLLECT_OUTPUT_DIR", value_parser = non_blank)]
    output_dir: String,
    #[arg(long = "rt-molit-collect-state-dir", env = "FOUNDATION_PLATFORM_RT_MOLIT_COLLECT_STATE_DIR", value_parser = non_blank)]
    state_dir: String,
}

impl Config {
    fn from_env(contract: &SourceContract) -> anyhow::Result<Self> {
        let given: RtMolitCollectSettings = settings::load()?;
        Ok(Self {
            base_uri: given.base_uri.unwrap_or_else(|| contract.base_url.clone()),
            live_write: matches!(
                given
                    .live_write
                    .map(|value| value.to_ascii_lowercase())
                    .as_deref(),
                Some("1" | "true" | "yes")
            ),
            output_dir: PathBuf::from(given.output_dir),
            state_dir: PathBuf::from(given.state_dir),
        })
    }
}

fn request_for(
    contract: &SourceContract,
    item: &WorkItem,
) -> anyhow::Result<RtMolitRealTransactionExportRequest> {
    let dataset = &contract.datasets[&item.dataset];
    let (contract_from, contract_to) = month_dates(item.month)?;
    Ok(RtMolitRealTransactionExportRequest {
        thing_code: dataset.thing_code.clone(),
        deal_type_code: dataset.deal_type_code.clone(),
        contract_from,
        contract_to,
        scope: RtMolitExportScope::Nationwide,
        response_format: "csv".to_owned(),
    })
}

/// Collects the months owed and writes the run's manifest.
///
/// # Errors
/// When the provider refuses (the wait is then set and the refusal appended to the ledger), answers
/// an unknown error, or a Bronze commit, the state, the ledger or the manifest cannot be written.
pub async fn run() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let config = Config::from_env(&contract)?;
    std::fs::create_dir_all(&config.output_dir)
        .with_context(|| format!("failed to create {}", config.output_dir.display()))?;
    std::fs::create_dir_all(&config.state_dir)
        .with_context(|| format!("failed to create {}", config.state_dir.display()))?;
    let ledger_path = config.state_dir.join(REFUSAL_LEDGER);
    record_legacy_refusal_file(&config.state_dir, &ledger_path)?;
    let now = Utc::now();
    let started = Instant::now();
    let state_path = config.state_dir.join("state.json");
    let mut state = State::load(&state_path)?;
    state.roll_budget(now);
    let waiting = state.refusal.waiting(now);
    let work = plan_work(&contract, &state, now)?;
    let mut report = RunReport {
        owed_at_start: work.len(),
        ..RunReport::default()
    };
    for item in &work {
        *report
            .owed_by_stage
            .entry(stage_name(item.stage))
            .or_insert(0) += 1;
    }
    let manners = &contract.manners;
    let mut objects = Vec::new();
    if waiting {
        report.stopped_by = Some("refusal_wait".to_owned());
    }
    if !work.is_empty() && !waiting {
        if config.live_write {
            crate::bronze_object_storage::live_write_target_preflight()
                .context("rt.molit.go.kr collection live-write preflight failed")?;
        }
        let client =
            RtMolitExportClient::new(config.base_uri.clone(), contract.user_agent.clone())?;
        let rate = ProviderRate::new("rt.molit.go.kr");
        let per_run = usize::try_from(manners.max_downloads_per_run).unwrap_or(0);
        let mut queue = work.iter();
        'run: loop {
            // The next batch: as many as the bounds still allow, `concurrency` at most.
            let mut batch = Vec::new();
            while batch.len() < manners.concurrency {
                let stop = if state.budget.provider_limit_reached {
                    Some("provider_daily_limit")
                } else if state.budget.downloads >= manners.daily_download_limit {
                    Some("daily_limit")
                } else if report.exports + batch.len() >= per_run {
                    Some("run_limit")
                } else if started.elapsed() >= Duration::from_secs(manners.run_time_budget_seconds)
                {
                    Some("time_budget")
                } else {
                    None
                };
                if let Some(reason) = stop {
                    report.stopped_by = Some(reason.to_owned());
                    break;
                }
                let Some(item) = queue.next() else { break };
                state.budget.downloads += 1;
                batch.push((item, request_for(&contract, item)?));
            }
            if batch.is_empty() {
                break;
            }
            let fetched = futures_util::future::join_all(
                batch
                    .iter()
                    .map(|(_, request)| fetch_with_retry(&contract, &client, request, &rate)),
            )
            .await;
            for ((item, request), outcome) in batch.into_iter().zip(fetched) {
                let asked = match outcome {
                    Ok(export) => Asked::Export {
                        count: export.provider_count,
                        bytes: export.raw_payload,
                    },
                    Err(error) if error.downcast_ref::<InconsistentExport>().is_some() => {
                        tracing::warn!(error = %error, dataset = %item.dataset, "export not landed");
                        report.inconsistent.push(format!(
                            "{} {}: {error:#}",
                            item.dataset,
                            yyyymm(item.month)
                        ));
                        continue;
                    }
                    Err(error) => match classify(&contract, error) {
                        Ok(asked) => asked,
                        Err(error) if error.downcast_ref::<RtMolitRefusal>().is_some() => {
                            state.refusal.refused(manners, Utc::now());
                            state.save(&state_path)?;
                            return refuse(&ledger_path, error, &state.refusal, &report);
                        }
                        Err(error) => {
                            state.save(&state_path)?;
                            return Err(error).with_context(|| {
                                format!("{} {}", item.dataset, yyyymm(item.month))
                            });
                        }
                    },
                };
                let (count, bytes) = match asked {
                    Asked::DailyLimit(message) => {
                        tracing::info!(message, "rt.molit.go.kr daily download limit reached");
                        state.budget.provider_limit_reached = true;
                        report.stopped_by = Some("provider_daily_limit".to_owned());
                        continue;
                    }
                    Asked::Export { count, bytes } => (count, bytes),
                };
                state.refusal = RefusalWait::default();
                report.exports += 1;
                report.rows += count;
                let key = month_key(&item.dataset, item.month);
                let source_slug = collection_domain::source_slug("rt.molit.go.kr", &item.dataset)?;
                let plan = plan_rt_molit_real_transaction_export_content_addressed(
                    RtMolitRealTransactionExportPlanInput {
                        source_slug: &source_slug,
                        request: request.clone(),
                        raw_payload: bytes,
                    },
                )?;
                let unchanged = state
                    .months
                    .get(&key)
                    .and_then(|mark| mark.checksum_sha256.as_deref())
                    == Some(plan.checksum_sha256.as_str());
                if unchanged {
                    report.unchanged += 1;
                } else if config.live_write {
                    let ingest = RtMolitExportIngestConfig::from_input(RtMolitExportIngestInput {
                        request,
                        base_uri: Some(config.base_uri.clone()),
                        user_agent: Some(contract.user_agent.clone()),
                        live_write: Some("1".to_owned()),
                    })?;
                    let object_key = plan.object_key.as_str().to_owned();
                    persist_plan(&ingest, count, plan.clone()).await?;
                    objects.push(json!({"dataset": item.dataset, "month": yyyymm(item.month),
                                        "object_key": object_key, "rows": count}));
                    report.written += 1;
                } else {
                    objects.push(json!({"dataset": item.dataset, "month": yyyymm(item.month),
                                        "object_key": plan.object_key.as_str(), "rows": count,
                                        "planned_only": true}));
                }
                let mark = state.months.entry(key).or_default();
                mark.completed_utc = Some(Utc::now());
                mark.checksum_sha256 = Some(plan.checksum_sha256.clone());
                mark.provider_count = Some(count);
                mark.verified = true;
                if config.live_write {
                    state.save(&state_path)?;
                }
            }
            if report.stopped_by.is_some() {
                break 'run;
            }
        }
        tracing::info!(
            rate = %serde_json::to_string(&rate.evidence()).unwrap_or_default(),
            "rt.molit.go.kr rate evidence (root ADR-0629)"
        );
    }
    if config.live_write {
        state.save(&state_path)?;
    }
    let manifest = json!({
        "schema_version": MANIFEST_SCHEMA,
        "collected_at_utc": now.to_rfc3339(),
        "live_write": config.live_write,
        "report": report,
        "downloads_today": state.budget.downloads,
        "objects": objects,
    });
    write_json_file(&config.output_dir.join("manifest.json"), &manifest)?;
    println!(
        "rt-molit-collect-summary-json {}",
        serde_json::to_string(&manifest["report"]).unwrap_or_default()
    );
    foundation_publisher_core::pipes::outcome(
        if report.written > 0 {
            "changed"
        } else {
            "unchanged"
        },
        None,
    );
    // What landed stays landed; an export the provider kept answering wrongly fails the run so the
    // alert names it (root ADR-0364).
    if !report.inconsistent.is_empty() {
        bail!(
            "{} export(s) were not what was asked and were not landed: {}",
            report.inconsistent.len(),
            report.inconsistent.join("; ")
        );
    }
    Ok(())
}

/// The append-only refusal ledger in the state directory (root ADR-0446).
const REFUSAL_LEDGER: &str = "refusals.jsonl";
/// The old collector's stop file (root ADR-0348 §3, superseded by root ADR-0446).
const LEGACY_REFUSAL_FILE: &str = "refused.json";

fn append_ledger(path: &Path, line: &JsonValue) -> anyhow::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("failed to open {}", path.display()))?;
    writeln!(file, "{line}").with_context(|| format!("failed to append to {}", path.display()))
}

/// Copies a `refused.json` the old collector left into the ledger, once; the file stays where it is
/// and nothing reads it again.
///
/// # Errors
/// When the file or the ledger cannot be read or the ledger cannot be appended to.
pub fn record_legacy_refusal_file(state_dir: &Path, ledger: &Path) -> anyhow::Result<()> {
    let legacy = state_dir.join(LEGACY_REFUSAL_FILE);
    if !legacy.exists() {
        return Ok(());
    }
    let recorded = match std::fs::read_to_string(ledger) {
        Ok(text) => text
            .lines()
            .filter_map(|line| serde_json::from_str::<JsonValue>(line).ok())
            .any(|line| line["legacy_file"] == LEGACY_REFUSAL_FILE),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(error).with_context(|| format!("failed to read {}", ledger.display()))
        }
    };
    if recorded {
        return Ok(());
    }
    let raw = std::fs::read_to_string(&legacy)
        .with_context(|| format!("failed to read {}", legacy.display()))?;
    append_ledger(
        ledger,
        &json!({
            "legacy_file": LEGACY_REFUSAL_FILE,
            "recorded_at_utc": Utc::now().to_rfc3339(),
            "content": serde_json::from_str::<JsonValue>(&raw).unwrap_or(JsonValue::String(raw)),
        }),
    )
}

/// Appends the refusal to the ledger and fails the run, so the unit's failure alert names it; the
/// wait in the state decides when the provider is asked again (root ADR-0446).
fn refuse(
    ledger: &Path,
    error: anyhow::Error,
    wait: &RefusalWait,
    report: &RunReport,
) -> anyhow::Result<()> {
    append_ledger(
        ledger,
        &json!({
            "refused_at_utc": Utc::now().to_rfc3339(),
            "reason": format!("{error:#}"),
            "in_a_row": wait.in_a_row,
            "ask_again_utc": wait.ask_again_utc,
            "report": report,
        }),
    )?;
    let at = wait
        .ask_again_utc
        .map_or_else(String::new, |at| at.to_rfc3339());
    Err(error.context(format!(
        "rt.molit.go.kr refused ({} in a row); runs send no request until {at}, then ask again",
        wait.in_a_row
    )))
}

#[cfg(test)]
mod tests;
