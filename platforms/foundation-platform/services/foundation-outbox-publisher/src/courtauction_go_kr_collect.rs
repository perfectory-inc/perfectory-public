//! 법원경매정보 (courtauction.go.kr) list searches, Bronze collection (root ADR-0280, ADR-0289).
//!
//! The collector asks as a browser and does not give up (root ADR-0289); every value it uses is
//! the contract's (`courtauction-go-kr.contract.json`), and this module only carries them out:
//!
//! - a pool of browser sessions (`collection_infrastructure::BrowserSessionPool`, no proxy) and
//!   each endpoint group's adaptive width (`collection.pace`);
//! - a block (`collection.block_signals`: the site's `ipcheck=false`, a redirect, HTML where JSON
//!   belongs) is not a refusal: `collection_application::ask` waits the contract's next step,
//!   renews the blocked session and asks again, with no bound on how many times. A failure that is
//!   not a block is asked again the contract's number of times, then its page is recorded as
//!   failed in the manifest and the pass is incomplete; nothing is dropped silently;
//! - no hours of its own: an operator may narrow the hours for a bounded time (root ADR-0282,
//!   `switches/<job>.window`, read before every page);
//! - the run's time budget (`collection.session.run_time_budget_seconds`) is the only thing that
//!   ends the asking early; the pages it left are asked again by the next run. A run that got no
//!   answer at all fails, which is what the readiness report and the unit's failure alert read.
//!
//! Each search's answers of one run land as one gzip JSON Lines Bronze object, one line per page:
//! the request body, the HTTP status and the response body as received. The Silver load
//! (`load-courtauction-go-kr-silver`, `courtauction_silver_stage`) parses them.
//!
//! After a list pass that was not cut short, the same run asks the site's 공통코드 once ([`codes`],
//! root ADR-0540 §5), then the 물건상세 of the properties due, on the same pool and tally, and stores
//! their photos once in the shared media store ([`detail`], root ADR-0384), then the 사건상세,
//! 현황조사 and 감정평가 of the cases due ([`cases`], root ADR-0540 §1), then the 감정평가서 PDFs not
//! yet stored ([`reports`]).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, Context};
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use collection_application::ports::BronzeIngestUnitOfWork;
use collection_application::{
    ask, AskCounts, AskRules, AskTally, Asked, CourtAuctionSessions, PaceGate, SessionRecord,
    SiteMethod, SiteRequest,
};
use collection_domain::court_auction::{BlockSignals, PaceRule, RecrawlRule};
use collection_domain::{source_slug, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat};
use collection_infrastructure::{
    BrowserSessionConfig, BrowserSessionPool, PgBronzeIngestUnitOfWork,
};
use foundation_outbox::ObjectStorageService;
use foundation_publisher_core::ledger_pool;
use foundation_shared_kernel::ids::SourceCatalogId;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use tokio::time::Instant;
use uuid::Uuid;

use crate::bronze_line_objects::{JsonLinesWriter, LineObject, LineObjects, Target};
use crate::bronze_object_storage::{
    live_write_bronze_object_storage_from_env, live_write_bronze_streaming_object_storage_from_env,
    live_write_target_preflight,
};
use crate::media_store::MediaStore;
use crate::public_data_control_support::write_json_file;
use foundation_shared_kernel::settings;

/// `infra/lakehouse/contracts/courtauction-go-kr.contract.json`, as compiled in.
pub(crate) const CONTRACT_JSON: &str =
    include_str!("../../../infra/lakehouse/contracts/courtauction-go-kr.contract.json");
const PROVIDER: &str = "courtauction.go.kr";
const PREFIX: &str = "FOUNDATION_PLATFORM_COURT_AUCTION";
const MANIFEST_SCHEMA: &str = "foundation-platform.courtauction_go_kr_collect.v2";
const KST_HOURS: i64 = 9;
/// This collection's job in orchestration/jobs.v1.json: its window override is `<switches>/<id>.window`.
const JOB_ID: &str = "court_auction_collect";
/// Where foundation-api writes the operators' switches (root ADR-0282 §3).
const SWITCHES_DIR_ENV: &str = "FOUNDATION_JOB_SWITCHES_DIR";
const SWITCHES_DIR: &str = "/var/lib/foundation-jobs/switches";

/// Hours an operator narrowed the asking to (KST, root ADR-0282).
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Window {
    pub(crate) start: String,
    pub(crate) end: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Search {
    pub(crate) dataset_slug: String,
    pub(crate) operation: String,
    pub(crate) path: String,
    pub(crate) page_size: u32,
    /// The `collection.pace` group this search's requests are paced in.
    pub(crate) pace_group: String,
    /// The headers the site's own screen sends to this endpoint.
    pub(crate) headers: BTreeMap<String, String>,
    pub(crate) conditions: Vec<BTreeMap<String, String>>,
    /// The bid-date range every request of the search carries (root ADR-0290 §1-§2).
    #[serde(default)]
    pub(crate) date_window: Option<DateWindow>,
}

/// A bid-date range fixed for a whole run: `days_before` to `days_after` around its KST start date.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct DateWindow {
    pub(crate) start_field: String,
    pub(crate) end_field: String,
    pub(crate) days_before: i64,
    pub(crate) days_after: i64,
}

/// The condition a request asks: the contract's condition with the search's date range, if it has
/// one, around `day` (the run's KST start date, so every page of the run asks the same range).
pub(crate) fn asked_condition(
    search: &Search,
    condition: &BTreeMap<String, String>,
    day: NaiveDate,
) -> BTreeMap<String, String> {
    let mut asked = condition.clone();
    if let Some(window) = &search.date_window {
        let ymd = |days: i64| {
            (day + chrono::Duration::days(days))
                .format("%Y%m%d")
                .to_string()
        };
        asked.insert(window.start_field.clone(), ymd(-window.days_before));
        asked.insert(window.end_field.clone(), ymd(window.days_after));
    }
    asked
}

/// How sessions are opened, renewed and given time (`collection.session`, root ADR-0289 §2-§3).
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SessionContract {
    pub(crate) browser_profile: String,
    pub(crate) pool_size: usize,
    pub(crate) opening_path: String,
    pub(crate) request_timeout_seconds: u64,
    pub(crate) block_waits_seconds: Vec<u64>,
    pub(crate) failure_retries: u32,
    pub(crate) failure_wait_seconds: u64,
    pub(crate) run_time_budget_seconds: u64,
    pub(crate) headers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Collection {
    pub(crate) block_signals: BlockSignals,
    #[serde(deserialize_with = "pace_groups")]
    pub(crate) pace: BTreeMap<String, PaceRule>,
    pub(crate) session: SessionContract,
    /// The list-row fields whose change makes a detail due again (root ADR-0290 §2).
    pub(crate) change_fields: detail::ChangeFields,
    /// When a detail is due again (root ADR-0290 §3).
    pub(crate) recrawl: RecrawlRule,
}

/// `collection.pace`: every key but its `$comment` is an endpoint group.
fn pace_groups<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, PaceRule>, D::Error> {
    let mut groups = BTreeMap::<String, JsonValue>::deserialize(deserializer)?;
    groups.remove("$comment");
    groups
        .into_iter()
        .map(|(group, rule)| {
            serde_json::from_value(rule)
                .map(|rule| (group, rule))
                .map_err(serde::de::Error::custom)
        })
        .collect()
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SourceContract {
    pub(crate) base_url: String,
    pub(crate) item_search: Search,
    pub(crate) sale_result_search: Search,
    pub(crate) item_detail: detail::ItemDetail,
    pub(crate) common_codes: codes::CommonCodes,
    pub(crate) case_documents: cases::CaseDocuments,
    pub(crate) appraisal_reports: reports::AppraisalReports,
    pub(crate) sale_specifications: specs::SaleSpecifications,
    pub(crate) sale_notices: notices::SaleNotices,
    pub(crate) dividend_notices: dividends::DividendNotices,
    pub(crate) collection: Collection,
}

pub(crate) fn source_contract() -> anyhow::Result<SourceContract> {
    serde_json::from_str(CONTRACT_JSON).context("courtauction-go-kr.contract.json is not valid")
}

/// The two searches, by the role the manifest names them with.
pub(crate) fn searches(contract: &SourceContract) -> [(&'static str, &Search); 2] {
    [
        ("item_search", &contract.item_search),
        ("sale_result_search", &contract.sale_result_search),
    ]
}

/// The contract's waits and retries, as the asking reads them.
pub(crate) fn ask_rules(contract: &SourceContract) -> AskRules {
    let session = &contract.collection.session;
    AskRules {
        signals: contract.collection.block_signals.clone(),
        block_waits: session
            .block_waits_seconds
            .iter()
            .copied()
            .map(Duration::from_secs)
            .collect(),
        failure_retries: session.failure_retries,
        failure_wait: Duration::from_secs(session.failure_wait_seconds),
    }
}

/// The pool the contract describes, against `base_url` (the contract's, or a test server).
pub(crate) fn session_pool(
    contract: &SourceContract,
    base_url: &str,
) -> anyhow::Result<BrowserSessionPool> {
    let session = &contract.collection.session;
    BrowserSessionPool::new(BrowserSessionConfig {
        base_url: base_url.to_owned(),
        browser_profile: session.browser_profile.clone(),
        pool_size: session.pool_size,
        opening_path: session.opening_path.clone(),
        request_timeout: Duration::from_secs(session.request_timeout_seconds),
    })
    .map_err(|error| anyhow::anyhow!("courtauction.go.kr session pool: {error}"))
}

fn clock(text: &str) -> anyhow::Result<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M").with_context(|| format!("{text:?} is not HH:MM"))
}

/// Whether `at` falls inside `window` (KST, start inclusive, end exclusive; across midnight when the
/// end comes first; the whole day when the two are equal).
pub(crate) fn in_window(window: &Window, at: DateTime<Utc>) -> anyhow::Result<bool> {
    let local = (at + chrono::Duration::hours(KST_HOURS)).time();
    let (start, end) = (clock(&window.start)?, clock(&window.end)?);
    Ok(if start == end {
        true
    } else if start < end {
        start <= local && local < end
    } else {
        local >= start || local < end
    })
}

/// The hours an operator narrowed this job to at `at` (`<switches>/<job>.window`, root ADR-0282),
/// while its `until` lies ahead, with who set it and why. A switch that cannot be read is not one:
/// the job asks at any hour.
pub(crate) fn operator_window(switches: &Path, at: DateTime<Utc>) -> Option<(Window, String)> {
    let text = std::fs::read_to_string(switches.join(format!("{JOB_ID}.window"))).ok()?;
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .map(str::to_owned)
    };
    let (start, end, until) = (field("start")?, field("end")?, field("until")?);
    let ahead = DateTime::parse_from_rfc3339(&until).is_ok_and(|until| until > at);
    // HH:MM exactly, as the ledger keeps it: chrono's %H alone also reads `9:00`.
    let strict = |text: &str| text.len() == 5 && clock(text).is_ok();
    (ahead && strict(&start) && strict(&end)).then(|| {
        let who = field("actor").unwrap_or_default();
        let why = field("reason").unwrap_or_default();
        (
            Window { start, end },
            format!("until {until}, set by {who}: {why}"),
        )
    })
}

/// Whether the job may ask at `at`: always, unless an operator's window is set and `at` is outside it.
pub(crate) fn may_ask(switches: &Path, at: DateTime<Utc>) -> anyhow::Result<bool> {
    operator_window(switches, at).map_or(Ok(true), |(window, _)| in_window(&window, at))
}

fn switches_dir() -> PathBuf {
    settings::one(SWITCHES_DIR_ENV)
        .ok()
        .flatten()
        .map_or_else(|| PathBuf::from(SWITCHES_DIR), PathBuf::from)
}

/// Why a run ended before every page was read, if it did.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) enum Stop {
    /// The run's time budget ran out; the next run asks again.
    TimeBudget,
    /// An operator's window ended (root ADR-0282).
    WindowEnded,
}

/// A page that failed past its retries, kept so nothing is dropped silently (root ADR-0289 §3).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct FailedPage {
    pub(crate) condition: BTreeMap<String, String>,
    pub(crate) page_no: u64,
    pub(crate) reason: String,
}

/// One search's lines and whether every condition was read to its last page.
#[derive(Clone, Debug, Default)]
pub(crate) struct SearchResult {
    pub(crate) lines: Vec<String>,
    pub(crate) complete: bool,
    pub(crate) rows: u64,
    pub(crate) failed: Vec<FailedPage>,
}

/// What one run's asking needs: the pool, one gate per pace group, the rules and the deadline.
pub(crate) struct Asking<'a> {
    pub(crate) sessions: &'a dyn CourtAuctionSessions,
    pub(crate) gates: BTreeMap<String, PaceGate>,
    pub(crate) rules: AskRules,
    pub(crate) tally: AskTally,
    pub(crate) deadline: Instant,
    pub(crate) switches: PathBuf,
}

impl<'a> Asking<'a> {
    pub(crate) fn new(
        contract: &SourceContract,
        sessions: &'a dyn CourtAuctionSessions,
        deadline: Instant,
        switches: PathBuf,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            sessions,
            gates: contract
                .collection
                .pace
                .iter()
                .map(|(group, rule)| {
                    PaceGate::new(group, rule)
                        .map(|gate| (group.clone(), gate))
                        .map_err(anyhow::Error::msg)
                })
                .collect::<anyhow::Result<_>>()?,
            rules: ask_rules(contract),
            tally: AskTally::default(),
            deadline,
            switches,
        })
    }
}

/// What one page came to.
enum Paged {
    Rows {
        line: String,
        rows: u64,
        total: u64,
    },
    Failed {
        line: Option<String>,
        reason: String,
    },
    Stopped(Stop),
}

/// The request of one page of one condition of a list search, and its body.
pub(crate) fn list_request(
    contract: &SourceContract,
    search: &Search,
    condition: &BTreeMap<String, String>,
    page_no: u64,
) -> (SiteRequest, JsonValue) {
    let body = json!({
        "dma_pageInfo": {"pageNo": page_no, "pageSize": search.page_size, "totalYn": "Y"},
        "dma_srchGdsDtlSrchInfo": condition,
    });
    let request = SiteRequest {
        method: SiteMethod::Post,
        path: search.path.clone(),
        headers: contract
            .collection
            .session
            .headers
            .iter()
            .chain(&search.headers)
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        body: Some(body.clone()),
    };
    (request, body)
}

/// Asks one page of one condition. The page's line holds the request and the answer as received.
async fn page(
    asking: &Asking<'_>,
    contract: &SourceContract,
    search: &Search,
    condition: &BTreeMap<String, String>,
    page_no: u64,
    now: &(dyn Fn() -> DateTime<Utc> + Sync),
) -> anyhow::Result<Paged> {
    let at = now();
    if !may_ask(&asking.switches, at)? {
        return Ok(Paged::Stopped(Stop::WindowEnded));
    }
    let gate = asking
        .gates
        .get(&search.pace_group)
        .with_context(|| format!("no collection.pace group {:?}", search.pace_group))?;
    let (request, body) = list_request(contract, search, condition, page_no);
    let line = |status: u16, text: &str| {
        serde_json::to_string(&json!({
            "operation": search.operation,
            "request": body,
            "requested_at_utc": at.to_rfc3339(),
            "http_status": status,
            "body": text,
        }))
    };
    Ok(
        match ask(
            asking.sessions,
            gate,
            &asking.rules,
            &asking.tally,
            &request,
            asking.deadline,
        )
        .await
        {
            Asked::Data { data, reply } => {
                let total = match &data["dma_pageInfo"]["totalCnt"] {
                    JsonValue::String(text) => text.trim().parse().ok(),
                    JsonValue::Number(number) => number.as_u64(),
                    _ => None,
                };
                let line = line(reply.status, &reply.body)?;
                match total {
                    Some(total) => Paged::Rows {
                        line,
                        rows: data["dlt_srchResult"].as_array().map_or(0, Vec::len) as u64,
                        total,
                    },
                    None => Paged::Failed {
                        line: Some(line),
                        reason: "an answer without data.dma_pageInfo.totalCnt".to_owned(),
                    },
                }
            }
            Asked::Failed { reason, reply } => Paged::Failed {
                line: reply
                    .map(|reply| line(reply.status, &reply.body))
                    .transpose()?,
                reason,
            },
            Asked::Unfinished => Paged::Stopped(Stop::TimeBudget),
        },
    )
}

/// Runs both searches: for each condition its first page, which tells how many there are, then
/// every other page at once, as many in flight as the search's pace group allows. `now` is asked
/// before every page.
pub(crate) async fn collect(
    contract: &SourceContract,
    asking: &Asking<'_>,
    now: impl Fn() -> DateTime<Utc> + Sync,
) -> anyhow::Result<(BTreeMap<&'static str, SearchResult>, Option<Stop>)> {
    let mut results: BTreeMap<&'static str, SearchResult> = BTreeMap::new();
    let mut stop = None;
    // The run's KST date, taken from its start, fixes the date range of every page.
    let day = (now() + chrono::Duration::hours(KST_HOURS)).date_naive();
    for (role, search) in searches(contract) {
        let result = results.entry(role).or_default();
        let mut complete = true;
        for condition in &search.conditions {
            let asked = asked_condition(search, condition, day);
            let failed = |page_no: u64, reason: String| FailedPage {
                condition: asked.clone(),
                page_no,
                reason,
            };
            let (first_rows, total) = match page(asking, contract, search, &asked, 1, &now).await? {
                Paged::Rows { line, rows, total } => {
                    result.lines.push(line);
                    (rows, total)
                }
                Paged::Failed { line, reason } => {
                    result.lines.extend(line);
                    result.failed.push(failed(1, reason));
                    complete = false;
                    continue;
                }
                Paged::Stopped(why) => {
                    stop.get_or_insert(why);
                    complete = false;
                    break;
                }
            };
            result.rows += first_rows;
            if first_rows == 0 || first_rows >= total {
                continue;
            }
            let pages = total.div_ceil(u64::from(search.page_size.max(1)));
            let rest = join_all(
                (2..=pages).map(|page_no| page(asking, contract, search, &asked, page_no, &now)),
            )
            .await;
            for (page_no, paged) in (2..=pages).zip(rest) {
                match paged? {
                    Paged::Rows { line, rows, .. } => {
                        result.lines.push(line);
                        result.rows += rows;
                    }
                    Paged::Failed { line, reason } => {
                        result.lines.extend(line);
                        result.failed.push(failed(page_no, reason));
                        complete = false;
                    }
                    Paged::Stopped(why) => {
                        stop.get_or_insert(why);
                        complete = false;
                    }
                }
            }
            if stop.is_some() {
                break;
            }
        }
        result.complete = complete;
        if stop.is_some() {
            break;
        }
    }
    Ok((results, stop))
}

/// The run's id and every object's `source_snapshot_id`: when the run started.
pub(crate) fn run_id(at: DateTime<Utc>) -> String {
    at.format("%Y%m%dT%H%M%SZ").to_string()
}

/// The provider file id of a search's object: `<dataset>`, or with its `part` `<dataset>-partNNNN`.
/// The key adds the object's checksum (root ADR-0152), so a night's objects never meet another
/// night's; when the run collected one is its ledger row's `collected_at`, which the Silver load
/// reads, never a part of the key (root ADR-0626 rule 5, G5).
pub(crate) fn file_id(search: &Search, part: Option<u32>) -> String {
    let dataset = search.dataset_slug.replace('_', "-");
    match part {
        Some(n) => format!("{dataset}-part{n:04}"),
        None => dataset,
    }
}

/// The run's objects of one search, written through the one Bronze line writer (root ADR-0616
/// §3-1): the 물건상세's objects carry a part number from the first (`parts`), every other search's
/// only past its first. `night` is what each object records of the run as it closes.
pub(crate) fn objects_of<'a, Uow, Storage>(
    search: &'a Search,
    at: DateTime<Utc>,
    parts: bool,
    night: impl Fn() -> JsonValue + Send + Sync + 'a,
    output_dir: &'a Path,
    live: Option<(&'a Uow, &'a Storage)>,
) -> anyhow::Result<JsonLinesWriter<'a, Uow, Storage>>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    JsonLinesWriter::new(
        LineObjects {
            source: source_catalog_entry(search, at)?,
            operation: &search.operation,
            collected_at: at,
            file_id: Box::new(move |n| file_id(search, (parts || n > 0).then_some(n + 1))),
            content_qualified: true,
            params: Box::new(move || json!({ "night": night() })),
        },
        Target::of(live, output_dir),
    )
}

/// An object's manifest entry.
pub(crate) fn manifest_entry(object: &LineObject) -> JsonValue {
    json!({
        "object_key": object.object_key,
        "checksum_sha256": object.checksum_sha256,
        "local_path": object.local_path,
        "written": object.written,
    })
}

/// What the whole run did, recorded with every object it landed: requests, blocks and renewals
/// (root ADR-0289 §2-§3), every session the pool opened, and every page that failed past its
/// retries. Bronze's ledger rows are append-only, so this is the run's failure ledger too (root
/// ADR-0352 §2); nobody estimates any of it from a clock.
pub(crate) fn night_summary(
    counts: AskCounts,
    sessions: &[SessionRecord],
    failed: &BTreeMap<&str, &[FailedPage]>,
    stop: Option<&Stop>,
) -> JsonValue {
    json!({
        "requests_sent": counts.requests,
        "asking": counts,
        "sessions": sessions,
        "failed_pages": failed,
        "stopped": stop,
    })
}

/// Commits one search's lines as one object (a search is one group, never split), with the
/// night's summary in its ledger row and its run, and returns its manifest entry.
pub(crate) async fn persist<Uow, Storage>(
    search: &Search,
    output_dir: &Path,
    lines: &[String],
    at: DateTime<Utc>,
    night: &JsonValue,
    live: Option<(&Uow, &Storage)>,
) -> anyhow::Result<JsonValue>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let mut objects = objects_of(search, at, false, || night.clone(), output_dir, live)?;
    objects.push_group(lines).await?;
    let landed = objects.finish().await?;
    match landed.as_slice() {
        [object] => Ok(manifest_entry(object)),
        _ => bail!(
            "{} landed as {} objects: one group is one object",
            search.dataset_slug,
            landed.len()
        ),
    }
}

fn source_catalog_entry(search: &Search, now: DateTime<Utc>) -> anyhow::Result<SourceCatalogEntry> {
    let contract = source_contract()?;
    Ok(SourceCatalogEntry {
        id: SourceCatalogId::new(Uuid::new_v4()),
        slug: source_slug(PROVIDER, &search.dataset_slug)?,
        name: search.dataset_slug.clone(),
        provider: PROVIDER.to_owned(),
        dataset_name: search.dataset_slug.clone(),
        base_url: Some(contract.base_url),
        auth_kind: SourceAuthKind::NoAuth,
        payload_format: SourcePayloadFormat::Json,
        license_name: None,
        license_url: None,
        terms_url: None,
        collection_frequency: Some(
            "on the court_auction_collect schedule (orchestration/jobs.v1.json)".to_owned(),
        ),
        is_active: true,
        created_at: now,
        updated_at: now,
        version: 1,
    })
}

struct Config {
    base_uri: String,
    live_write: bool,
    output_dir: PathBuf,
    /// Whether the run asks ca.kapanet.or.kr for the 감정평가서: off on the AWS lane, whose
    /// addresses kapanet blocks (root ADR-0635 §7, owner decision (d); #1801/#1802).
    appraisal_reports: bool,
}

/// The lane's `APPRAISAL_REPORTS`: `on` (or unset) asks, `off` does not.
fn appraisal_reports_on(raw: Option<&str>) -> anyhow::Result<bool> {
    match raw.map(str::trim) {
        None | Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(other) => bail!("{PREFIX}_APPRAISAL_REPORTS must be on or off, not {other:?}"),
    }
}

impl Config {
    fn from_env(contract: &SourceContract) -> anyhow::Result<Self> {
        Ok(Self {
            base_uri: settings::one(&format!("{PREFIX}_BASE_URI"))?
                .unwrap_or_else(|| contract.base_url.clone()),
            live_write: matches!(
                settings::one(&format!("{PREFIX}_LIVE_WRITE"))?
                    .map(|value| value.trim().to_ascii_lowercase())
                    .as_deref(),
                Some("1" | "true" | "yes")
            ),
            output_dir: PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?),
            appraisal_reports: appraisal_reports_on(
                settings::one(&format!("{PREFIX}_APPRAISAL_REPORTS"))?.as_deref(),
            )?,
        })
    }
}

/// The detail phase of a run whose list pass was not cut short: the frontier from this run's item
/// search and the lakehouse's last reads, then the reads, on the same pool and tally, until
/// `deadline`. A failure to read the last reads skips the phase (the lists still land); it never
/// asks blind.
async fn detail_frontier(
    contract: &SourceContract,
    results: &BTreeMap<&'static str, SearchResult>,
    storage: Option<&dyn ObjectStorageService>,
) -> anyhow::Result<(Vec<detail::Wanted>, JsonValue)> {
    let item = &contract.item_detail;
    let lines = results
        .get("item_search")
        .map(|r| r.lines.as_slice())
        .unwrap_or_default();
    let wanted = detail::wanted_from_lines(lines, item, &contract.collection);
    let last = if storage.is_some() {
        match detail::last_reads_from_lakehouse(item).await {
            Ok(last) => last,
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "courtauction.go.kr: the detail frontier could not be read; no detail asked");
                let report = json!({"asked": 0, "skipped": format!("{error:#}")});
                return Ok((Vec::new(), report));
            }
        }
    } else {
        std::collections::HashMap::new()
    };
    let today = (Utc::now() + chrono::Duration::hours(KST_HOURS)).date_naive();
    let candidates = wanted.len();
    let asked = detail::frontier(
        wanted,
        &last,
        &contract.collection.recrawl,
        today,
        item.per_run_limit,
    );
    let report = json!({
        "in_progress": candidates,
        "read_before": last.len(),
        "frontier": asked.len(),
    });
    Ok((asked, report))
}

/// The case-document phase: the cases of this run's item search against the lakehouse's last reads,
/// then their documents until `deadline`. A failure to read the last reads skips the phase; it
/// never asks blind.
async fn run_cases(
    contract: &SourceContract,
    asking: &Asking<'_>,
    deadline: Instant,
    wanted: Vec<cases::WantedCase>,
    live: bool,
) -> anyhow::Result<(cases::CasesResult, Option<Stop>, JsonValue)> {
    let documents = &contract.case_documents;
    let last = if live {
        match cases::last_reads_from_lakehouse(documents).await {
            Ok(last) => last,
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "courtauction.go.kr: the case frontier could not be read; no case document asked");
                let report = json!({"asked": 0, "skipped": format!("{error:#}")});
                return Ok((cases::CasesResult::default(), None, report));
            }
        }
    } else {
        std::collections::HashMap::new()
    };
    let today = (Utc::now() + chrono::Duration::hours(KST_HOURS)).date_naive();
    let candidates = wanted.len();
    let asked = cases::frontier(
        wanted,
        &last,
        &contract.collection.recrawl,
        today,
        documents.per_run_limit,
    );
    let (result, stop) =
        cases::collect_case_documents(contract, asking, deadline, &asked, Utc::now).await?;
    let report = json!({
        "in_progress": candidates,
        "read_before": last.len(),
        "frontier": asked.len(),
        "cases": result.cases,
        "requests": result.requests,
        "failed": result.failed,
    });
    println!("courtauction.go.kr case documents: {report}");
    Ok((result, stop, report))
}

/// The appraisal-report phase: the reports the lakehouse's 감정평가 rounds want, then their PDFs
/// until `deadline`, into the shared store. A dry run (no store) or a frontier that cannot be read
/// asks nothing.
async fn run_reports(
    contract: &SourceContract,
    asking: &Asking<'_>,
    deadline: Instant,
    storage: Option<MediaStore<'_>>,
) -> anyhow::Result<(reports::ReportsResult, Option<Stop>, JsonValue)> {
    let item = &contract.appraisal_reports;
    if storage.is_none() {
        let report = json!({"asked": 0, "skipped": "a dry run stores no report"});
        return Ok((reports::ReportsResult::default(), None, report));
    }
    let today = (Utc::now() + chrono::Duration::hours(KST_HOURS)).date_naive();
    let gone_since = today - chrono::Duration::days(contract.collection.recrawl.max_age_days);
    let wanted = match reports::frontier_from_lakehouse(item, gone_since).await {
        Ok(wanted) => wanted,
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "courtauction.go.kr: the appraisal report frontier could not be read; none asked");
            let report = json!({"asked": 0, "skipped": format!("{error:#}")});
            return Ok((reports::ReportsResult::default(), None, report));
        }
    };
    let on = reports::ReportAsking {
        reports: item,
        http: reports::http_client(item)?,
        prefix: detail::photo_prefix_of(&item.object_prefix_from)?,
        storage,
        captchas_in_a_row: std::sync::atomic::AtomicU32::new(0),
        rate: outbound_http_infrastructure::ProviderRate::new("ca.kapanet.or.kr"),
        deadline,
    };
    let (result, stop) = reports::collect_reports(&on, asking, deadline, &wanted, Utc::now).await?;
    let mut report = json!(result);
    report["frontier"] = json!(wanted.len());
    println!("courtauction.go.kr appraisal reports: {report}");
    Ok((result, stop, report))
}

/// The 매각물건명세서 phase: the versions this run's 물건상세 offered against the lakehouse's record,
/// then their PDFs until `deadline`, under the contract's own prefix (root ADR-0575). A dry run (no
/// store) or a record that cannot be read asks nothing: the log step writes the court's view log,
/// so nothing is asked blind.
async fn run_specs(
    contract: &SourceContract,
    asking: &Asking<'_>,
    deadline: Instant,
    offered: Vec<specs::WantedSpec>,
    storage: Option<MediaStore<'_>>,
) -> anyhow::Result<(specs::SpecsResult, Option<Stop>, JsonValue)> {
    let item = &contract.sale_specifications;
    if storage.is_none() {
        let report = json!({"asked": 0, "skipped": "a dry run stores no specification"});
        return Ok((specs::SpecsResult::default(), None, report));
    }
    let reads = match specs::reads_from_lakehouse(item).await {
        Ok(reads) => reads,
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "courtauction.go.kr: the sale specification record could not be read; none asked");
            let report = json!({"asked": 0, "skipped": format!("{error:#}")});
            return Ok((specs::SpecsResult::default(), None, report));
        }
    };
    let today = (Utc::now() + chrono::Duration::hours(KST_HOURS)).date_naive();
    let candidates = offered.len();
    let wanted = specs::frontier(offered, reads.iter(), today, item.per_run_limit);
    let gate = asking
        .gates
        .get(&item.pace_group)
        .with_context(|| format!("no collection.pace group {:?}", item.pace_group))?;
    let on = specs::SpecAsking {
        specs: item,
        session_headers: &contract.collection.session.headers,
        gate,
        http: specs::http_client(item)?,
        prefix: item.prefix()?,
        storage,
        captcha_seen: std::sync::atomic::AtomicBool::new(false),
    };
    let (result, stop) = specs::collect_specs(&on, asking, deadline, &wanted, Utc::now).await?;
    let mut report = json!(result);
    report["offered"] = json!(candidates);
    report["frontier"] = json!(wanted.len());
    println!("courtauction.go.kr sale specifications: {report}");
    Ok((result, stop, report))
}

/// The rows of `named` (one of the collector's frontier tables, `contract`'s) at its head (root ADR-0289:
/// the frontier is the lakehouse's last reads), read by the publisher's `DuckDB` (root ADR-0559 §1) and
/// rendered as the collector's readers take them (`scan_shaped_select`). The head is resolved from the
/// catalog in the same run, so the head keeps the snapshot it reads. On the current catalog `DuckDB` reads
/// with the read-only token and key pair, and a table with no snapshot yet holds no row (a first run); on
/// the Lakekeeper catalog (the AWS lane, root ADR-0624) it reads with the lane's client, and the run has
/// already waited for every table to hold one ([`waiting_on_lakekeeper`]), so an empty one is refused.
pub(crate) async fn head_rows(
    named: &str,
    contract: &lakehouse_domain::LakehouseTableContract,
    section: &str,
) -> anyhow::Result<Vec<serde_json::Map<String, serde_json::Value>>> {
    use foundation_publisher_silver::duckdb_parquet_stage::{
        scan_shaped_select, table_at, DuckDbParquetStage, LakehouseRead,
    };

    anyhow::ensure!(
        named == contract.table_name,
        "{section} names {named}, the collector reads {}",
        contract.table_name
    );
    let settings =
        foundation_publisher_core::lakehouse_catalog::CatalogSettings::reader_from_env()?;
    let Some(head) = settings
        .rest_catalog()
        .await?
        .load_current_snapshot_manifest_list(named)
        .await
        .with_context(|| format!("failed to resolve {named}"))?
    else {
        anyhow::ensure!(
            settings.client.is_none(),
            "{named} holds no snapshot, though the run waited for it"
        );
        return Ok(Vec::new());
    };
    let stage = DuckDbParquetStage::open_reading_lakehouse(
        &std::env::temp_dir(),
        &LakehouseRead::from_env()?,
    )?;
    stage
        .json_rows(&scan_shaped_select(
            contract,
            &table_at(named, head.snapshot_id)?,
        )?)?
        .iter()
        .map(|row| Ok(serde_json::from_str(row)?))
        .collect()
}

/// On the Lakekeeper catalog (the AWS lane, root ADR-0624 A1), the first frontier table that holds no snapshot
/// yet: its load's rebuild from Bronze comes first, so the collector never starts from empty state (root
/// ADR-0616 §7) and asks the site nothing. `None` elsewhere, where a table with no snapshot is a first run.
async fn waiting_on_lakekeeper(contract: &SourceContract) -> anyhow::Result<Option<String>> {
    let settings =
        foundation_publisher_core::lakehouse_catalog::CatalogSettings::reader_from_env()?;
    if settings.client.is_none() {
        return Ok(None);
    }
    let catalog = settings.rest_catalog().await?;
    let reports = &contract.appraisal_reports;
    for table in [
        &contract.item_detail.read_from,
        &contract.case_documents.read_from,
        &contract.dividend_notices.objects_from,
        &contract.sale_specifications.reads_from,
        &reports.read_from,
        &reports.reports_from,
        &reports.reads_from,
    ] {
        let head = catalog
            .load_current_snapshot_manifest_list(table)
            .await
            .with_context(|| format!("failed to resolve {table}"))?;
        if head.is_none() {
            return Ok(Some(table.clone()));
        }
    }
    Ok(None)
}

/// Collects one run into Bronze.
///
/// # Errors
/// Returns an error when the configuration is invalid, a Bronze commit fails, the manifest cannot
/// be written, or the run got no answer at all (no progress: the unit's failure is the alert).
pub async fn run() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let config = Config::from_env(&contract)?;
    if let Some(table) = waiting_on_lakekeeper(&contract).await? {
        foundation_publisher_core::pipes::not_ready(&format!(
            "{table} holds no snapshot yet: its load's rebuild from Bronze comes first, before courtauction.go.kr is asked anything"
        ));
        foundation_publisher_core::pipes::outcome("waiting", None);
        return Ok(());
    }
    std::fs::create_dir_all(&config.output_dir)?;
    let started = Utc::now();
    let switches = switches_dir();
    match operator_window(&switches, started) {
        Some((window, by)) => println!(
            "courtauction.go.kr: the operator's window {}-{} KST ({by})",
            window.start, window.end
        ),
        None => println!("courtauction.go.kr: no operator window; asking at any hour"),
    }
    if !may_ask(&switches, started)? {
        println!("courtauction.go.kr: outside the operator's window; nothing asked");
        foundation_publisher_core::pipes::outcome("unchanged", None);
        return Ok(());
    }
    let pool = session_pool(&contract, &config.base_uri)?;
    let deadline =
        Instant::now() + Duration::from_secs(contract.collection.session.run_time_budget_seconds);
    let asking = Asking::new(&contract, &pool, deadline, switches)?;
    let uow;
    let storage;
    // Fetched files (appraisal reports, sale specifications) are sent from disk through this port.
    let streaming;
    let (live, files) = if config.live_write {
        live_write_target_preflight().context("court auction live-write preflight failed")?;
        let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?).await?;
        uow = PgBronzeIngestUnitOfWork::new(pool);
        storage = live_write_bronze_object_storage_from_env().await?;
        streaming = live_write_bronze_streaming_object_storage_from_env().await?;
        (
            Some((&uow, storage.as_ref())),
            Some(MediaStore {
                head: storage.as_ref(),
                stream: streaming.as_ref(),
            }),
        )
    } else {
        (None, None)
    };
    let (results, mut stop) = collect(&contract, &asking, Utc::now).await?;
    // The lists commit as soon as they are read: a run killed later keeps them (root ADR-0540 §2).
    // Owned, so the list lines can go once the detail frontier is read (below).
    let failed_pages: BTreeMap<&str, Vec<FailedPage>> = results
        .iter()
        .map(|(role, result)| (*role, result.failed.clone()))
        .collect();
    let failed: BTreeMap<&str, &[FailedPage]> = failed_pages
        .iter()
        .map(|(role, pages)| (*role, pages.as_slice()))
        .collect();
    let lists_night = night_summary(
        asking.tally.counts(),
        &pool.sessions(),
        &failed,
        stop.as_ref(),
    );
    let mut objects = Vec::new();
    for (role, search) in searches(&contract) {
        let Some(result) = results.get(role).filter(|result| !result.lines.is_empty()) else {
            continue;
        };
        let mut entry = persist(
            search,
            &config.output_dir,
            &result.lines,
            started,
            &lists_night,
            live,
        )
        .await?;
        entry["role"] = json!(role);
        entry["complete"] = json!(result.complete);
        entry["rows"] = json!(result.rows);
        objects.push(entry);
    }
    // The 공통코드 are asked once and commit at once, as the lists do (root ADR-0540 §5).
    if stop.is_none() {
        let (result, codes_stop) = codes::collect_codes(&contract, &asking, Utc::now).await?;
        println!(
            "courtauction.go.kr common codes: {:?} codes{}",
            result.codes,
            result
                .failure
                .as_deref()
                .map(|why| format!(", failed: {why}"))
                .unwrap_or_default()
        );
        stop = codes_stop;
        if !result.lines.is_empty() {
            let mut entry = persist(
                &contract.common_codes.as_search(),
                &config.output_dir,
                &result.lines,
                started,
                &lists_night,
                live,
            )
            .await?;
            entry["role"] = json!("common_codes");
            entry["complete"] = json!(result.codes.is_some());
            entry["rows"] = json!(result.codes.unwrap_or(0));
            objects.push(entry);
        }
    }
    // The 매각공고 are read whole and commit at once, as the lists are (root ADR-0575 §6).
    let mut notices_report = json!({"asked": 0, "skipped": "the list pass did not end cleanly"});
    let mut court_codes: Vec<String> = Vec::new();
    if stop.is_none() {
        let budget = Duration::from_secs(contract.sale_notices.run_time_budget_seconds);
        let notices_deadline = (Instant::now() + budget).min(deadline);
        let today = (Utc::now() + chrono::Duration::hours(KST_HOURS)).date_naive();
        let (result, notices_stop) =
            notices::collect_notices(&contract, &asking, notices_deadline, today, Utc::now).await?;
        notices_report = json!(result);
        court_codes.clone_from(&result.court_codes);
        println!("courtauction.go.kr sale notices: {notices_report}");
        // The phase's own deadline ends only the phase; an operator's window that ended ends the run.
        let complete = notices_stop.is_none();
        if matches!(notices_stop, Some(Stop::WindowEnded)) {
            stop = notices_stop;
        }
        if !result.lines.is_empty() {
            let mut entry = persist(
                &contract.sale_notices.as_search(),
                &config.output_dir,
                &result.lines,
                started,
                &lists_night,
                live,
            )
            .await?;
            entry["role"] = json!("sale_notices");
            entry["complete"] = json!(complete);
            entry["rows"] = json!(result.lines.len());
            objects.push(entry);
        }
    }
    // The 배당요구종기공고 of the courts the 매각공고 read, likewise (root ADR-0575 §6).
    let mut dividends_report = json!({"asked": 0, "skipped": "the list pass did not end cleanly"});
    if stop.is_none() && !court_codes.is_empty() {
        let budget = Duration::from_secs(contract.dividend_notices.run_time_budget_seconds);
        let dividends_deadline = (Instant::now() + budget).min(deadline);
        let known = if live.is_some() {
            match dividends::known_from_lakehouse(&contract.dividend_notices).await {
                Ok(known) => Some(known),
                Err(error) => {
                    tracing::warn!(error = %format!("{error:#}"), "courtauction.go.kr: the dividend object table could not be read; no 물건 list asked");
                    None
                }
            }
        } else {
            None
        };
        let (result, dividends_stop) = dividends::collect_dividends(
            &contract,
            &asking,
            dividends_deadline,
            &court_codes,
            known.as_ref(),
            Utc::now,
        )
        .await?;
        dividends_report = json!(result);
        println!("courtauction.go.kr dividend notices: {dividends_report}");
        let complete = dividends_stop.is_none();
        if matches!(dividends_stop, Some(Stop::WindowEnded)) {
            stop = dividends_stop;
        }
        if !result.lines.is_empty() {
            let mut entry = persist(
                &contract.dividend_notices.as_search(),
                &config.output_dir,
                &result.lines,
                started,
                &lists_night,
                live,
            )
            .await?;
            entry["role"] = json!("dividend_notices");
            entry["complete"] = json!(complete);
            entry["rows"] = json!(result.lines.len());
            objects.push(entry);
        }
    }
    let mut details: Option<(detail::DetailResult, JsonValue)> = None;
    let mut case_wanted: Vec<cases::WantedCase> = Vec::new();
    // The 감정평가서 end the run, the case documents before them, the 매각물건명세서 before those and
    // the 물건상세 first (root ADR-0540 §1, ADR-0575). The photos' display ladders are the hourly
    // backlog's, not the run's (ADR-0566).
    let reports_deadline = deadline;
    let cases_deadline = reports_deadline
        .checked_sub(Duration::from_secs(
            contract.appraisal_reports.run_time_budget_seconds,
        ))
        .unwrap_or(reports_deadline);
    let specs_deadline = cases_deadline
        .checked_sub(Duration::from_secs(
            contract.case_documents.run_time_budget_seconds,
        ))
        .unwrap_or(cases_deadline);
    if stop.is_none() {
        let detail_deadline = specs_deadline
            .checked_sub(Duration::from_secs(
                contract.sale_specifications.run_time_budget_seconds,
            ))
            .unwrap_or(specs_deadline);
        let (asked, mut report) =
            detail_frontier(&contract, &results, live.map(|(_, s)| s)).await?;
        // The cases of this run's in-progress list rows, taken before the lines go (root ADR-0540 §3).
        case_wanted = cases::cases_of(&detail::wanted_from_lines(
            results
                .get("item_search")
                .map(|r| r.lines.as_slice())
                .unwrap_or_default(),
            &contract.item_detail,
            &contract.collection,
        ));
        // The list lines are in Bronze and the frontier is read from them: nothing reads them again,
        // and the detail asking runs for hours. 2026-11-08 a run that read the lists only peaked at
        // 546 MB, and from 11-10 the details were asked with the lists still held: 922 MB, then an
        // OOM at the 1 GiB cap (11-12), then 2.07 GB held at MemoryHigh for five hours (11-13).
        drop(results);
        let store = detail::PhotoStore {
            prefix: detail::photo_prefix(&contract.item_detail)?,
            storage: live.map(|(_, s)| s),
        };
        // The 물건상세 go to Bronze as each property is read, one property one group: the writer
        // closes an object every close_after_seconds (bronze-line-objects.contract.json), so a run
        // killed at its memory cap or its unit's limit keeps every object it closed, and the next
        // run's frontier (the Silver read record) asks only what is left (root ADR-0352). Each
        // object records the night as it closes; the last one, the phase's stop.
        let detail_search = contract.item_detail.as_search();
        let detail_stop = std::sync::OnceLock::new();
        let tally = &asking.tally;
        let sessions = &pool;
        let failed_so_far = &failed;
        let mut writer = objects_of(
            &detail_search,
            started,
            true,
            || {
                night_summary(
                    tally.counts(),
                    &sessions.sessions(),
                    failed_so_far,
                    detail_stop.get(),
                )
            },
            &config.output_dir,
            live,
        )?;
        let collected = detail::collect_details(
            &contract,
            &asking,
            detail_deadline,
            &asked,
            &store,
            Utc::now,
            &mut writer,
        )
        .await;
        if let Ok((_, Some(why))) = &collected {
            let _ = detail_stop.set(why.clone());
        }
        // What was read is committed, also when the phase failed part way.
        let landed = writer.finish().await?;
        let (total, phase_stop) = collected?;
        stop = phase_stop;
        for object in &landed {
            let mut entry = manifest_entry(object);
            entry["role"] = json!("item_detail");
            entry["complete"] = json!(stop.is_none());
            entry["rows"] = json!(object.lines);
            objects.push(entry);
        }
        let parts = landed.len();
        report["asked"] = json!(total.asked);
        report["failed"] = json!(total.failed);
        report["photos"] = json!(total.photos);
        report["parts"] = json!(parts);
        println!("courtauction.go.kr item detail: {report}");
        details = Some((total, report));
    }
    // The 물건상세 phase ends at its own deadline (TimeBudget), which still leaves the specifications
    // and the case documents theirs; an operator's window that ended does not.
    let mut sale_specifications = None;
    if matches!(stop, None | Some(Stop::TimeBudget)) {
        if let Some((total, _)) = details.as_mut() {
            let offered = std::mem::take(&mut total.specs);
            let (result, specs_stop, report) =
                run_specs(&contract, &asking, specs_deadline, offered, files).await?;
            stop = specs_stop.or(stop);
            sale_specifications = Some((result, report));
        }
    }
    let mut case_documents = None;
    if matches!(stop, None | Some(Stop::TimeBudget)) && details.is_some() {
        let (result, cases_stop, report) = run_cases(
            &contract,
            &asking,
            cases_deadline,
            case_wanted,
            live.is_some(),
        )
        .await?;
        stop = cases_stop.or(stop);
        case_documents = Some((result, report));
    }
    let mut appraisal_reports = None;
    if config.appraisal_reports
        && matches!(stop, None | Some(Stop::TimeBudget))
        && details.is_some()
    {
        let (result, reports_stop, report) =
            run_reports(&contract, &asking, reports_deadline, files).await?;
        stop = reports_stop.or(stop);
        appraisal_reports = Some((result, report));
    }
    let counts = asking.tally.counts();
    let sessions = pool.sessions();
    let night = night_summary(counts, &sessions, &failed, stop.as_ref());
    let mut cases_report = json!({"asked": 0, "skipped": "the 물건상세 phase did not end cleanly"});
    if let Some((result, report)) = case_documents {
        for (document, lines) in contract.case_documents.documents.iter().zip(&result.lines) {
            if lines.is_empty() {
                continue;
            }
            let search = document.as_search(&contract.case_documents.pace_group);
            let mut entry =
                persist(&search, &config.output_dir, lines, started, &night, live).await?;
            entry["role"] = json!(document.role);
            entry["complete"] = json!(stop.is_none());
            entry["rows"] = json!(lines.len());
            objects.push(entry);
        }
        cases_report = report;
    }
    let mut specs_report = json!({"asked": 0, "skipped": "the 물건상세 phase did not end cleanly"});
    if let Some((result, report)) = sale_specifications {
        if !result.lines.is_empty() {
            let search = contract.sale_specifications.as_search();
            let mut entry = persist(
                &search,
                &config.output_dir,
                &result.lines,
                started,
                &night,
                live,
            )
            .await?;
            entry["role"] = json!("sale_specifications");
            entry["complete"] = json!(stop.is_none());
            entry["rows"] = json!(result.lines.len());
            objects.push(entry);
        }
        specs_report = report;
    }
    let mut reports_report = if config.appraisal_reports {
        json!({"asked": 0, "skipped": "the 물건상세 phase did not end cleanly"})
    } else {
        json!({"asked": 0, "skipped": "off on this lane: ca.kapanet.or.kr blocks its addresses (root ADR-0635 §7)"})
    };
    if let Some((result, report)) = appraisal_reports {
        if !result.lines.is_empty() {
            let search = contract.appraisal_reports.as_search();
            let mut entry = persist(
                &search,
                &config.output_dir,
                &result.lines,
                started,
                &night,
                live,
            )
            .await?;
            entry["role"] = json!("appraisal_reports");
            entry["complete"] = json!(stop.is_none());
            entry["rows"] = json!(result.lines.len());
            objects.push(entry);
        }
        reports_report = report;
    }
    let detail_report = match details {
        Some((_, report)) => report,
        None => json!({"asked": 0, "skipped": "the list pass did not end cleanly"}),
    };
    write_json_file(
        &config.output_dir.join("manifest.json"),
        &json!({
            "schema_version": MANIFEST_SCHEMA,
            "source_snapshot_id": run_id(started),
            "collected_at_utc": started.to_rfc3339(),
            "night": night,
            "objects": objects,
            "item_detail": detail_report,
            "sale_notices": notices_report,
            "dividend_notices": dividends_report,
            "sale_specifications": specs_report,
            "case_documents": cases_report,
            "appraisal_reports": reports_report,
        }),
    )?;
    tracing::info!(
        ?counts,
        sessions = sessions.len(),
        ?stop,
        "courtauction.go.kr collection ended"
    );
    println!("courtauction.go.kr: {night}");
    if counts.answered == 0 {
        bail!(
            "courtauction.go.kr answered nothing in this run ({} requests, {} blocks, {} renewals): no progress",
            counts.requests,
            counts.blocks,
            counts.renewals
        );
    }
    foundation_publisher_core::pipes::outcome(
        if objects
            .iter()
            .any(|o| o["written"] == JsonValue::Bool(true))
        {
            "changed"
        } else {
            "unchanged"
        },
        None,
    );
    Ok(())
}

pub(crate) mod cases;
pub(crate) mod codes;
pub(crate) mod detail;
pub(crate) mod dividends;
pub(crate) mod notices;
pub(crate) mod reach;
pub(crate) mod reports;
pub(crate) mod specs;

#[cfg(test)]
mod tests;
