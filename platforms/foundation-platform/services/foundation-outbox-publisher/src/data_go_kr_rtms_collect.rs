//! 국토교통부 실거래가, 12 kinds, from the data.go.kr RTMS `OpenAPI`: the one channel (owner 2026-11-28),
//! run as an AWS lane.
//!
//! The unit is one (kind, 계약 달) nationwide: every 시군구 (`LAWD_CD`) and page of
//! that month is asked, and the month lands as one Bronze object only when every call answered and every
//! 시군구 answered all the rows it counted. Silver keeps its whole-month rule: a month is
//! never half there. The months owed and their order are `months`: the recent months daily, the older refresh tiers weekly and monthly, then the history from
//! `history_from_month` (the owner's history decision is that one value).
//!
//! Each kind's API asks at its own adaptive rate and uses the provider's whole quota (the
//! data.go.kr call every collector shares: `data_go_kr_onbid_collect::call_gateway`). A month is started
//! unless the API gave the day's quota answer (code 22, or HTTP 429 saying its quota is exceeded); the
//! gateway's X-RateLimit fields are recorded, never read as what is left of the day (they carry no window,
//! and some APIs count seconds there). A month the provider's quota stops is dropped whole and asked again
//! on a later day. The 시군구 are
//! the active 5-digit codes of the newest code.go.kr 법정동 table in Bronze, read by the parser the
//! reference table's load uses (`legal_dong_code_snapshot_stage::FullTableContract`).
//!
//! Every response is kept raw as a Bronze line (operation, request, time, HTTP status, body); the
//! object's key carries its checksum, so a month whose answers did not change is the same object.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use collection_application::ports::BronzeIngestUnitOfWork;
use collection_domain::{source_slug, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat};
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_outbox::object_storage::{
    R2InventoryRequest, R2ObjectStorage, R2ObjectStorageConfig,
};
use foundation_outbox::ObjectStorageService;
use foundation_publisher_core::ledger_pool;
use foundation_publisher_silver::legal_dong_code_snapshot_stage::{
    CodeRow, FullTableContract, EXISTS,
};
use foundation_publisher_silver::rt_molit_silver_stage;
use foundation_shared_kernel::ids::SourceCatalogId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use crate::bronze_line_objects::{JsonLinesWriter, LineObjects, Target};
use crate::bronze_object_storage::{
    live_write_bronze_object_storage_from_env, live_write_target_preflight,
};
use crate::data_go_kr_onbid_collect::{
    all_parked, call_gateway, kst_date, parked_until, quota_reset, read_answer, run_warning,
    Answer, ResultCodes,
};
use crate::public_data_control_support::write_json_file;
use foundation_shared_kernel::settings;
use outbound_http_infrastructure::{ApiRates, LearnedRate, RateEvidence};

mod months;
use months::{month_index, month_key, plan_months, yyyymm, Month, MonthMark, MonthPlan};

/// `datasets/sources/real-transaction-open-api/data-go-kr-rtms.contract.json`, as compiled in.
const CONTRACT_JSON: &str = include_str!(
    "../../../datasets/sources/real-transaction-open-api/data-go-kr-rtms.contract.json"
);
const PROVIDER: &str = "data.go.kr";
const PREFIX: &str = "FOUNDATION_PLATFORM_DATA_GO_KR_RTMS";
const SERVICE_KEY_ENV: &str = "DATA_GO_KR_SERVICE_KEY";
const MANIFEST_SCHEMA: &str = "foundation-platform.data_go_kr_rtms_collect.v1";
const STATE_SCHEMA: &str = "foundation-platform.data_go_kr_rtms_state.v1";

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Kind {
    pub(crate) service: String,
    pub(crate) operation: String,
    /// The first 계약 달 the provider holds (`YYYY-MM`): its dataset's in
    /// `rt-molit-real-transaction.contract.json`, filled by [`source_contract`].
    #[serde(skip)]
    pub(crate) first_month: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Districts {
    pub(crate) source_prefix: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SourceContract {
    pub(crate) base_url: String,
    pub(crate) user_agent: String,
    pub(crate) result_type: String,
    pub(crate) result_codes: ResultCodes,
    pub(crate) page_size: u64,
    pub(crate) request_timeout_seconds: u64,
    pub(crate) history_from_month: String,
    pub(crate) districts: Districts,
    /// The months owed; its `recent_history_months` is filled by [`source_contract`].
    #[serde(flatten)]
    pub(crate) plan: MonthPlan,
    pub(crate) kinds: BTreeMap<String, Kind>,
}

/// `rt-molit-real-transaction.contract.json`, as far as the collector reads it.
#[derive(Debug, Deserialize)]
struct RealTransactions {
    recent_history_months: u32,
    datasets: BTreeMap<String, Dataset>,
}

#[derive(Debug, Deserialize)]
struct Dataset {
    first_month: String,
}

impl SourceContract {
    /// Each kind's first month asked: the later of its first month and `history_from_month`.
    pub(crate) fn first_months(&self) -> anyhow::Result<BTreeMap<String, String>> {
        let from = month_index(&self.history_from_month)?;
        self.kinds
            .iter()
            .map(|(name, kind)| {
                let first = month_index(&kind.first_month)?;
                Ok((name.clone(), yyyymm(first.max(from))))
            })
            .collect()
    }
}

/// The compiled-in contract, checked.
///
/// # Errors
/// When the contract does not parse, names a bad month, tier order or page size, or its plan names
/// a kind it does not have.
pub(crate) fn source_contract() -> anyhow::Result<SourceContract> {
    let mut contract: SourceContract = serde_json::from_str(CONTRACT_JSON)
        .context("data-go-kr-rtms.contract.json is not valid")?;
    let real_transactions: RealTransactions =
        serde_json::from_str(rt_molit_silver_stage::SOURCE_CONTRACT)
            .context("rt-molit-real-transaction.contract.json is not valid")?;
    for (name, kind) in &mut contract.kinds {
        kind.first_month = real_transactions
            .datasets
            .get(name)
            .with_context(|| {
                format!("{name} is no dataset of rt-molit-real-transaction.contract.json")
            })?
            .first_month
            .clone();
    }
    contract.plan.recent_history_months = real_transactions.recent_history_months;
    contract.plan.check()?;
    month_index(&contract.history_from_month)
        .with_context(|| format!("history_from_month {:?}", contract.history_from_month))?;
    for (name, kind) in &contract.kinds {
        month_index(&kind.first_month)
            .with_context(|| format!("{name}: first_month {:?}", kind.first_month))?;
        ensure!(
            kind.operation.starts_with("get") && !kind.service.is_empty(),
            "{name}: an operation is get<Service>"
        );
    }
    ensure!(
        contract
            .plan
            .priority
            .iter()
            .all(|name| contract.kinds.contains_key(name)),
        "priority names a kind the contract does not have"
    );
    ensure!(
        (1..=1000).contains(&contract.page_size),
        "page_size must be 1 to 1000"
    );
    Ok(contract)
}

// --- the 시군구 ---------------------------------------------------------------------------------------

/// The `LAWD_CD` a month is asked for: the active 시군구-level codes of the 법정동 table (5 digits, its
/// last five zero and the 시군구 part not), except a 시 whose 구 are listed (`41110` 수원시 when `41111`
/// 장안구 is), which is asked by its 구. A 구 is told by its name, the 시's full name and one more word:
/// not by a shared code prefix, since `43745` 증평군 shares `4374` with `43740` 영동군 and is no 구 of it
/// (영동군 was asked by no month until 2026-12-15, W129).
pub(crate) fn districts(rows: &[CodeRow]) -> Vec<String> {
    let sigungu: BTreeMap<&str, &str> = rows
        .iter()
        .filter(|row| {
            row.status == EXISTS
                && row.region_cd.len() == 10
                && &row.region_cd[5..] == "00000"
                && &row.region_cd[2..5] != "000"
        })
        .map(|row| (&row.region_cd[..5], row.full_name.trim()))
        .collect();
    sigungu
        .iter()
        .filter(|(code, name)| {
            !sigungu.iter().any(|(other, other_name)| {
                other != *code
                    && other_name
                        .strip_prefix(**name)
                        .is_some_and(|rest| rest.starts_with(' '))
            })
        })
        .map(|(code, _)| (*code).to_owned())
        .collect()
}

/// The digest of the 시군구 a month is asked for, recorded on its mark: a month read whole for
/// another list is owed again (`plan_months`).
pub(crate) fn districts_digest(districts: &[String]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(districts.join(",").as_bytes()))
}

/// The newest code.go.kr 법정동 table in Bronze, through the lane's read-only key.
async fn district_table(contract: &SourceContract) -> anyhow::Result<(String, String)> {
    let reader = R2ObjectStorage::from_config(R2ObjectStorageConfig::lakehouse_reader_from_env()?);
    let listed = reader
        .inventory_audit(R2InventoryRequest::new(
            Some(&contract.districts.source_prefix),
            None,
        )?)
        .await?;
    let newest = listed
        .objects()
        .iter()
        .max_by(|left, right| {
            (left.last_modified.as_deref(), &left.key)
                .cmp(&(right.last_modified.as_deref(), &right.key))
        })
        .with_context(|| format!("no 법정동 table under {}", contract.districts.source_prefix))?;
    let bytes = reader.get_object_bytes(&newest.key).await?;
    let text =
        String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("{} is not UTF-8", newest.key))?;
    Ok((newest.key.clone(), text))
}

// --- state ------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Budget {
    pub(crate) kst_date: Option<NaiveDate>,
    /// Calls sent this KST day, per kind (one API each), every retry counted.
    pub(crate) calls: BTreeMap<String, u32>,
    /// Kinds whose API is parked today, its provider quota spent: its quota answer (code 22, or a 429 saying
    /// so). Any other HTTP 429 is waited out (`call_gateway`). The field was `quota_refused`, which also held such 429s under the
    /// day's rule (2026-12-03); a state that still has it loads without them.
    #[serde(default)]
    pub(crate) quota_answered: BTreeSet<String>,
}

// No `Eq`: the learned limits (`paces`) are floats.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct State {
    #[serde(default)]
    pub(crate) budget: Budget,
    /// Each API's limit, learned for the next run. The field was `pace`,
    /// the key's one rate; a state that still has it loads without it.
    #[serde(default)]
    pub(crate) paces: BTreeMap<String, LearnedRate>,
    /// `"<kind>/<YYYYMM>"` → its mark.
    #[serde(default)]
    pub(crate) months: BTreeMap<String, MonthMark>,
    /// `"<kind>/<YYYYMM>"` → the calls it took when last read whole.
    #[serde(default)]
    pub(crate) calls_per_month: BTreeMap<String, u32>,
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

    /// Starts a new KST day's counts when the day changed.
    pub(crate) fn roll_budget(&mut self, now: DateTime<Utc>) {
        let today = kst_date(now);
        if self.budget.kst_date != Some(today) {
            self.budget = Budget {
                kst_date: Some(today),
                ..Budget::default()
            };
        }
    }

    /// Whether a month of `kind` may start today: its API has not given the day's quota answer.
    ///
    /// The gateway's `X-RateLimit-Remaining` is not read as what is left of the day: data.go.kr sends it
    /// without a window and some APIs count seconds there.
    pub(crate) fn fits(&self, kind: &str) -> bool {
        !self.budget.quota_answered.contains(kind)
    }
}

// --- asking ------------------------------------------------------------------------------------------

struct Fetcher {
    http: reqwest::Client,
    base_uri: String,
    service_key: String,
    /// One rate per kind's API.
    rates: ApiRates,
}

/// One whole month of one kind: its response lines, the rows the 시군구 counted, and the calls it took.
#[derive(Debug, Default)]
pub(crate) struct AskedMonth {
    pub(crate) lines: Vec<String>,
    pub(crate) rows: u64,
    pub(crate) calls: u32,
}

/// What asking one month came to.
#[derive(Debug)]
pub(crate) enum MonthAnswer {
    Whole(AskedMonth),
    /// The budget, the provider's quota or an unreachable API
    /// stopped it; nothing of it is kept, and a later run asks it again.
    Stopped,
}

impl Fetcher {
    fn rate_evidence(&self) -> Vec<RateEvidence> {
        self.rates.evidence()
    }

    /// The gateway lost `operation`'s answers too many times in a row: the run stops asking it.
    fn unreachable(&self, operation: &str) -> bool {
        self.rates.unreachable(operation)
    }

    /// One call of `name`'s API; counts its attempts and a spent quota in `state`.
    async fn send(
        &mut self,
        contract: &SourceContract,
        state: &mut State,
        name: &str,
        params: &[(&str, String)],
        now: DateTime<Utc>,
    ) -> anyhow::Result<(String, Answer, u32)> {
        let kind = &contract.kinds[name];
        let mut query = vec![
            ("serviceKey", self.service_key.clone()),
            ("_type", contract.result_type.clone()),
        ];
        query.extend(params.iter().map(|(name, value)| (*name, value.clone())));
        let url = format!("{}/{}/{}", self.base_uri, kind.service, kind.operation);
        let rate = self.rates.rate(&kind.operation);
        let call = call_gateway(&self.http, rate, &kind.operation, &url, &query).await;
        *state.budget.calls.entry(name.to_owned()).or_insert(0) += call.attempts;
        let (status, body) = call.answer?;
        let line = serde_json::to_string(&json!({
            "operation": kind.operation,
            "request": params.iter().map(|(name, value)| ((*name).to_owned(), JsonValue::from(value.clone()))).collect::<serde_json::Map<_, _>>(),
            "requested_at_utc": now.to_rfc3339(),
            "http_status": status,
            "body": body,
        }))?;
        let answer = read_answer(&contract.result_codes, status, &body)
            .with_context(|| format!("{} {params:?}", kind.operation))?;
        Ok((line, answer, call.attempts))
    }
}

/// Asks every 시군구 and page of one month of `name`.
async fn ask_month(
    fetcher: &mut Fetcher,
    contract: &SourceContract,
    state: &mut State,
    name: &str,
    month: Month,
    districts: &[String],
    now: DateTime<Utc>,
) -> anyhow::Result<MonthAnswer> {
    let deal_ymd = yyyymm(month);
    let operation = &contract.kinds[name].operation;
    let mut asked = AskedMonth::default();
    for lawd in districts {
        let mut seen = 0_u64;
        let mut counted = None;
        for page in 1_u64.. {
            if state.budget.quota_answered.contains(name) || fetcher.unreachable(operation) {
                return Ok(MonthAnswer::Stopped);
            }
            let params = [
                ("LAWD_CD", lawd.clone()),
                ("DEAL_YMD", deal_ymd.clone()),
                ("pageNo", page.to_string()),
                ("numOfRows", contract.page_size.to_string()),
            ];
            let sent = fetcher.send(contract, state, name, &params, now).await;
            if fetcher.unreachable(operation) {
                return Ok(MonthAnswer::Stopped);
            }
            let (line, answer, attempts) = sent?;
            asked.calls += attempts;
            asked.lines.push(line);
            match answer {
                Answer::NoData => {
                    ensure!(
                        page == 1,
                        "{name} {deal_ymd} {lawd}: page {page} says no data after {seen} of {} rows",
                        counted.unwrap_or_default()
                    );
                    break;
                }
                Answer::QuotaRefused => {
                    state.budget.quota_answered.insert(name.to_owned());
                    return Ok(MonthAnswer::Stopped);
                }
                Answer::Rows { items, total } => {
                    // A row that came or went meanwhile moved another over a page's edge: read twice or not at all.
                    ensure!(
                        *counted.get_or_insert(total) == total,
                        "{name} {deal_ymd} {lawd}: the provider counted {} rows, then {total} at page {page}",
                        counted.unwrap_or_default()
                    );
                    seen += u64::try_from(items.len())?;
                    if items.is_empty() || seen >= total {
                        ensure!(
                            seen == total,
                            "{name} {deal_ymd} {lawd}: {seen} rows on the pages, the provider counted {total}"
                        );
                        asked.rows += total;
                        break;
                    }
                }
            }
        }
    }
    Ok(MonthAnswer::Whole(asked))
}

// --- landing -----------------------------------------------------------------------------------------

/// One landed (or, in a dry run, planned) month, as the manifest names it.
#[derive(Clone, Debug, Serialize)]
struct ManifestObject {
    dataset_slug: String,
    deal_ymd: String,
    object_key: String,
    checksum_sha256: String,
    size_bytes: u64,
    lines: usize,
    rows: u64,
    calls: u32,
    written: bool,
}

/// The provider file id of one month: the kind and the month. The key adds the object's checksum.
pub(crate) fn file_id(name: &str, month: Month) -> String {
    format!("{}-{}", name.replace('_', "-"), yyyymm(month))
}

async fn persist<Uow, Storage>(
    contract: &SourceContract,
    output_dir: &Path,
    name: &str,
    month: Month,
    asked: &AskedMonth,
    at: DateTime<Utc>,
    live: Option<(&Uow, &Storage)>,
) -> anyhow::Result<ManifestObject>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let kind = &contract.kinds[name];
    let id = file_id(name, month);
    let deal_ymd = yyyymm(month);
    let params_month = deal_ymd.clone();
    let mut objects = JsonLinesWriter::new(
        LineObjects {
            source: SourceCatalogEntry {
                id: SourceCatalogId::new(Uuid::new_v4()),
                slug: source_slug(PROVIDER, name)?,
                name: name.to_owned(),
                provider: PROVIDER.to_owned(),
                dataset_name: name.to_owned(),
                base_url: Some(contract.base_url.clone()),
                auth_kind: SourceAuthKind::ServiceKey,
                payload_format: SourcePayloadFormat::Json,
                license_name: None,
                license_url: None,
                terms_url: None,
                collection_frequency: Some("daily (root ADR-0348 §4 tiers)".to_owned()),
                is_active: true,
                created_at: at,
                updated_at: at,
                version: 1,
            },
            operation: &kind.operation,
            collected_at: at,
            file_id: Box::new(move |_| id.clone()),
            content_qualified: true,
            params: Box::new(move || json!({"deal_ymd": params_month})),
        },
        Target::of(live, output_dir),
    )?;
    objects.push_group(&asked.lines).await?;
    let landed = objects.finish().await?;
    let [object] = landed.as_slice() else {
        bail!(
            "{name} {deal_ymd} landed as {} objects: one month is one object",
            landed.len()
        );
    };
    Ok(ManifestObject {
        dataset_slug: name.to_owned(),
        deal_ymd,
        object_key: object.object_key.clone(),
        checksum_sha256: object.checksum_sha256.clone(),
        size_bytes: object.size_bytes,
        lines: object.lines,
        rows: asked.rows,
        calls: asked.calls,
        written: object.written,
    })
}

// --- the run -----------------------------------------------------------------------------------------

struct Config {
    base_uri: String,
    service_key: String,
    live_write: bool,
    output_dir: PathBuf,
    state_dir: PathBuf,
    /// A local copy of the 법정동 table (a dry run's); none, the newest in Bronze.
    districts_file: Option<PathBuf>,
}

impl Config {
    fn from_env(contract: &SourceContract) -> anyhow::Result<Self> {
        let service_key = settings::required(SERVICE_KEY_ENV)?;
        ensure!(
            !service_key.trim().is_empty(),
            "{SERVICE_KEY_ENV} must not be empty"
        );
        Ok(Self {
            base_uri: settings::one(&format!("{PREFIX}_BASE_URI"))?
                .unwrap_or_else(|| contract.base_url.clone())
                .trim_end_matches('/')
                .to_owned(),
            service_key: service_key.trim().to_owned(),
            live_write: matches!(
                settings::one(&format!("{PREFIX}_LIVE_WRITE"))?
                    .map(|value| value.trim().to_ascii_lowercase())
                    .as_deref(),
                Some("1" | "true" | "yes")
            ),
            output_dir: PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?),
            state_dir: PathBuf::from(settings::required(&format!("{PREFIX}_STATE_DIR"))?),
            districts_file: settings::one(&format!("{PREFIX}_DISTRICTS_FILE"))?
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from),
        })
    }
}

/// `collect-data-go-kr-rtms`: one run of the lane.
///
/// # Errors
/// A bad contract or setting, an unreadable 법정동 table, a refused or inconsistent answer, or a failed
/// landing. Months landed before the failure stay landed and marked.
pub async fn run() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let config = Config::from_env(&contract)?;
    let now = Utc::now();
    std::fs::create_dir_all(&config.output_dir)
        .with_context(|| format!("failed to create {}", config.output_dir.display()))?;
    std::fs::create_dir_all(&config.state_dir)
        .with_context(|| format!("failed to create {}", config.state_dir.display()))?;
    let state_path = config.state_dir.join("state.json");
    let mut state = State::load(&state_path)?;
    state.roll_budget(now);

    let (table_key, table) = match &config.districts_file {
        Some(path) => (
            path.display().to_string(),
            std::fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?,
        ),
        None => district_table(&contract).await?,
    };
    let districts = districts(&FullTableContract::compiled()?.parse(&table)?);
    drop(table);
    ensure!(
        !districts.is_empty(),
        "the 법정동 table {table_key} names no 시군구"
    );

    let asked_for = districts_digest(&districts);
    let first_months = contract.first_months()?;
    let work = plan_months(
        &contract.plan,
        first_months
            .iter()
            .map(|(name, first)| (name.as_str(), first.as_str())),
        &state.months,
        &asked_for,
        now,
    )?;
    let mut fetcher = Fetcher {
        http: reqwest::Client::builder()
            .user_agent(contract.user_agent.clone())
            .timeout(Duration::from_secs(contract.request_timeout_seconds))
            .build()
            .context("failed to build the data.go.kr HTTP client")?,
        base_uri: config.base_uri.clone(),
        service_key: config.service_key.clone(),
        rates: ApiRates::resume(state.paces.clone()),
    };
    let live = if config.live_write {
        live_write_target_preflight().context("RTMS collection live-write preflight failed")?;
        let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await
            .context("failed to connect to the database for RTMS collection")?;
        Some((
            PgBronzeIngestUnitOfWork::new(pool),
            live_write_bronze_object_storage_from_env()
                .await
                .context("failed to configure object storage for RTMS collection")?,
        ))
    } else {
        None
    };

    let mut objects = Vec::new();
    let mut deferred = BTreeMap::<String, u32>::new();
    let mut stopped = BTreeSet::<String>::new();
    for item in &work {
        if stopped.contains(&item.dataset) || !state.fits(&item.dataset) {
            *deferred.entry(item.dataset.clone()).or_insert(0) += 1;
            continue;
        }
        let asked = match ask_month(
            &mut fetcher,
            &contract,
            &mut state,
            &item.dataset,
            item.month,
            &districts,
            now,
        )
        .await?
        {
            MonthAnswer::Whole(asked) => asked,
            MonthAnswer::Stopped => {
                stopped.insert(item.dataset.clone());
                *deferred.entry(item.dataset.clone()).or_insert(0) += 1;
                continue;
            }
        };
        let object = match &live {
            Some((uow, storage)) => {
                persist(
                    &contract,
                    &config.output_dir,
                    &item.dataset,
                    item.month,
                    &asked,
                    now,
                    Some((uow, storage.as_ref())),
                )
                .await?
            }
            None => {
                persist::<PgBronzeIngestUnitOfWork, dyn ObjectStorageService>(
                    &contract,
                    &config.output_dir,
                    &item.dataset,
                    item.month,
                    &asked,
                    now,
                    None,
                )
                .await?
            }
        };
        let key = month_key(&item.dataset, item.month);
        state.months.insert(
            key.clone(),
            MonthMark {
                completed_utc: Some(now),
                checksum_sha256: Some(object.checksum_sha256.clone()),
                provider_count: Some(object.rows),
                verified: true,
                districts_sha256: Some(asked_for.clone()),
            },
        );
        state.calls_per_month.insert(key, asked.calls);
        state.paces = fetcher.rates.learned();
        if config.live_write {
            // Saved after every month: a later failure keeps what landed.
            state.save(&state_path)?;
        }
        objects.push(object);
    }
    state.paces = fetcher.rates.learned();
    if config.live_write {
        state.save(&state_path)?;
    }
    let summary = json!({
        "districts": districts.len(),
        "district_table": table_key,
        "owed": work.len(),
        "landed": objects.len(),
        "rows": objects.iter().map(|object| object.rows).sum::<u64>(),
        "calls": state.budget.calls,
        "deferred": deferred,
        "quota_answered": state.budget.quota_answered,
        "parked_until": parked_until(&state.budget.quota_answered, now),
        "rates": fetcher.rate_evidence(),
    });
    write_json_file(
        &config.output_dir.join("manifest.json"),
        &json!({
            "schema_version": MANIFEST_SCHEMA,
            "collected_at_utc": now.to_rfc3339(),
            "live_write": config.live_write,
            "summary": summary,
            "objects": objects,
        }),
    )?;
    println!("data-go-kr-rtms-summary-json {summary}");
    let written = objects.iter().any(|object| object.written);
    if all_parked(
        work.iter().map(|item| item.dataset.as_str()),
        &state.budget.quota_answered,
        !objects.is_empty(),
    ) {
        return Err(
            foundation_publisher_core::provider_outcome::Stopped(format!(
                "every RTMS kind this run owed is parked until {} (quota spent); nothing landed",
                quota_reset(now).to_rfc3339()
            ))
            .into(),
        );
    }
    foundation_publisher_core::pipes::outcome_warned(
        if written { "changed" } else { "unchanged" },
        Some(&summary),
        run_warning(&state.budget.quota_answered, now, &fetcher.rate_evidence()).as_deref(),
    );
    Ok(())
}

#[cfg(test)]
#[path = "data_go_kr_rtms_collect/tests.rs"]
mod tests;
