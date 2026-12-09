//! data.go.kr OpenAPIs read whole, each answer kept raw in Bronze (root ADR-0646, W137b): the companies
//! listed on KRX (금융위원회 15094775) and the urban inundation depth statistics of the flood risk maps
//! (한강홍수통제소 15141716). Every source is collected and its licence recorded in the endpoint catalog,
//! never a reason to leave it out (the owner, 2026-12-09).
//!
//! Each API of the contract is cut into units, one of two kinds:
//! - `day`: one 기준일 a unit (`unit.param` = `YYYYMMDD`), from `unit.history_from` to yesterday (KST), newest
//!   first, weekends left out when `unit.weekdays_only`. A day that answered rows is never asked again; a day
//!   that answered none is asked again until it is older than `unit.settle_days` (the provider publishes a day
//!   after it, and a holiday stays empty).
//! - `whole`: the API's whole answer, asked again `unit.refresh_days` after it was last read whole.
//!
//! A unit lands as one Bronze object only when every page answered and the rows on the pages equal the
//! provider's count, as a RTMS month does (`data_go_kr_rtms_collect`); a unit with no rows lands nothing and is
//! only marked. Calls go through the one data.go.kr call (`data_go_kr_onbid_collect::call_gateway`, root
//! ADR-0629): each API asks at its own adaptive rate, and its quota answer parks it for the KST day. Every
//! response is kept raw as a Bronze line (operation, request, time, HTTP status, body); the object's key carries
//! its checksum.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Datelike, NaiveDate, Utc, Weekday};
use collection_application::ports::BronzeIngestUnitOfWork;
use collection_domain::{source_slug, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat};
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_outbox::ObjectStorageService;
use foundation_publisher_core::ledger_pool;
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
use crate::data_go_kr_rtms_collect::Budget;
use crate::public_data_control_support::write_json_file;
use foundation_shared_kernel::settings;
use outbound_http_infrastructure::{ApiRates, LearnedRate};

/// `infra/lakehouse/contracts/data-go-kr-open-api-snapshot.contract.json`, as compiled in.
const CONTRACT_JSON: &str =
    include_str!("../../../infra/lakehouse/contracts/data-go-kr-open-api-snapshot.contract.json");
const PROVIDER: &str = "data.go.kr";
const PREFIX: &str = "FOUNDATION_PLATFORM_DATA_GO_KR_OPEN_API_SNAPSHOT";
const SERVICE_KEY_ENV: &str = "DATA_GO_KR_SERVICE_KEY";
const MANIFEST_SCHEMA: &str = "foundation-platform.data_go_kr_open_api_snapshot_collect.v1";
const STATE_SCHEMA: &str = "foundation-platform.data_go_kr_open_api_snapshot_state.v1";

// --- the contract -----------------------------------------------------------------------------------

/// The parameter that asks an API for JSON: its name and value differ between providers.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Format {
    pub(crate) param: String,
    pub(crate) value: String,
}

/// How an API is cut into units, one Bronze object each.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Unit {
    /// One 기준일 a unit, asked with `param` = `YYYYMMDD`, from `history_from` to yesterday (KST).
    Day {
        param: String,
        history_from: NaiveDate,
        weekdays_only: bool,
        /// How many days after it a day that answered no rows is final.
        settle_days: i64,
    },
    /// The whole answer, asked again `refresh_days` after it was last read whole.
    Whole { refresh_days: i64 },
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Api {
    pub(crate) service: String,
    pub(crate) operation: String,
    pub(crate) format: Format,
    pub(crate) page_size: u64,
    pub(crate) result_codes: ResultCodes,
    pub(crate) unit: Unit,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SourceContract {
    pub(crate) base_url: String,
    pub(crate) user_agent: String,
    pub(crate) request_timeout_seconds: u64,
    /// Each API by its dataset slug.
    pub(crate) apis: BTreeMap<String, Api>,
}

/// The compiled-in contract, checked.
///
/// # Errors
/// When the contract does not parse, names no API, or an API has no slug, service, operation, page size or
/// unit that can be asked.
pub(crate) fn source_contract() -> anyhow::Result<SourceContract> {
    let contract: SourceContract = serde_json::from_str(CONTRACT_JSON)
        .context("data-go-kr-open-api-snapshot.contract.json is not valid")?;
    ensure!(!contract.apis.is_empty(), "the contract names no API");
    for (name, api) in &contract.apis {
        source_slug(PROVIDER, name).with_context(|| format!("{name} is no dataset slug"))?;
        ensure!(
            !api.service.is_empty() && !api.operation.is_empty(),
            "{name}: an API names its service and its operation"
        );
        ensure!(
            (1..=1000).contains(&api.page_size),
            "{name}: page_size must be 1 to 1000"
        );
        match &api.unit {
            Unit::Day {
                param, settle_days, ..
            } => ensure!(
                !param.is_empty() && *settle_days >= 1,
                "{name}: a day unit names its parameter and settles a day or more after it"
            ),
            Unit::Whole { refresh_days } => {
                ensure!(*refresh_days >= 1, "{name}: refresh_days must be 1 or more")
            }
        }
    }
    Ok(contract)
}

// --- the units ---------------------------------------------------------------------------------------

/// One unit of one API: a 기준일, or its whole answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Owed {
    pub(crate) api: String,
    pub(crate) day: Option<NaiveDate>,
}

impl Owed {
    /// Its key in the state.
    pub(crate) fn key(&self) -> String {
        match self.day {
            Some(day) => format!("{}/{}", self.api, day.format("%Y%m%d")),
            None => self.api.clone(),
        }
    }

    /// The provider file id of its object; the key adds the object's checksum.
    pub(crate) fn file_id(&self) -> String {
        let api = self.api.replace('_', "-");
        match self.day {
            Some(day) => format!("{api}-{}", day.format("%Y%m%d")),
            None => format!("{api}-whole"),
        }
    }

    /// The parameters that select the unit (none for a whole answer).
    pub(crate) fn params(&self, api: &Api) -> Vec<(String, String)> {
        match (&api.unit, self.day) {
            (Unit::Day { param, .. }, Some(day)) => {
                vec![(param.clone(), day.format("%Y%m%d").to_string())]
            }
            _ => Vec::new(),
        }
    }
}

/// What the state keeps of a unit read whole.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Mark {
    pub(crate) completed_utc: DateTime<Utc>,
    pub(crate) rows: u64,
    /// Never asked again: a day that answered rows, or one past its settle days when it answered none.
    pub(crate) settled: bool,
    /// The landed object's checksum; none when the unit had no rows and nothing landed.
    pub(crate) checksum_sha256: Option<String>,
}

/// Whether a unit that answered `rows` when asked on the KST date `asked` is never asked again.
pub(crate) fn settled(unit: &Unit, day: Option<NaiveDate>, rows: u64, asked: NaiveDate) -> bool {
    match (unit, day) {
        (Unit::Day { settle_days, .. }, Some(day)) => {
            rows > 0 || (asked - day).num_days() > *settle_days
        }
        _ => true,
    }
}

/// The units a run owes, in the order it asks them: every whole answer due, then each API's days, newest
/// first.
pub(crate) fn owed(
    contract: &SourceContract,
    units: &BTreeMap<String, Mark>,
    now: DateTime<Utc>,
) -> Vec<Owed> {
    let today = kst_date(now);
    let mut whole = Vec::new();
    let mut days = Vec::new();
    for (name, api) in &contract.apis {
        match &api.unit {
            Unit::Whole { refresh_days } => {
                let due = units.get(name).is_none_or(|mark| {
                    now - mark.completed_utc >= chrono::Duration::days(*refresh_days)
                });
                if due {
                    whole.push(Owed {
                        api: name.clone(),
                        day: None,
                    });
                }
            }
            Unit::Day {
                history_from,
                weekdays_only,
                ..
            } => {
                let mut day = today.pred_opt();
                while let Some(current) = day.filter(|current| current >= history_from) {
                    let weekend = matches!(current.weekday(), Weekday::Sat | Weekday::Sun);
                    let unit = Owed {
                        api: name.clone(),
                        day: Some(current),
                    };
                    let done = units.get(&unit.key()).is_some_and(|mark| mark.settled);
                    if !done && !(weekend && *weekdays_only) {
                        days.push(unit);
                    }
                    day = current.pred_opt();
                }
            }
        }
    }
    whole.extend(days);
    whole
}

// --- state ------------------------------------------------------------------------------------------

// No `Eq`: the learned limits (`paces`) are floats.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct State {
    #[serde(default)]
    pub(crate) budget: Budget,
    /// Each API's limit, learned for the next run (root ADR-0629, addendum 2026-12-05 g).
    #[serde(default)]
    pub(crate) paces: BTreeMap<String, LearnedRate>,
    /// [`Owed::key`] → its mark.
    #[serde(default)]
    pub(crate) units: BTreeMap<String, Mark>,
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

    /// Whether a unit of `api` may start today: its API has not given the day's quota answer.
    pub(crate) fn fits(&self, api: &str) -> bool {
        !self.budget.quota_answered.contains(api)
    }
}

// --- asking ------------------------------------------------------------------------------------------

struct Fetcher {
    http: reqwest::Client,
    base_uri: String,
    service_key: String,
    /// One rate per API (root ADR-0629, addendum 2026-12-05 g).
    rates: ApiRates,
}

/// One whole unit: its response lines, the rows the provider counted, and the calls it took.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    pub(crate) lines: Vec<String>,
    pub(crate) rows: u64,
    pub(crate) calls: u32,
}

/// What asking one unit came to.
#[derive(Debug)]
pub(crate) enum UnitAnswer {
    Whole(Asked),
    /// The provider's quota or an unreachable API stopped it; nothing of it is kept, and a later run asks it
    /// again.
    Stopped,
}

impl Fetcher {
    /// One call of `name`'s API; counts its attempts and a spent quota in `state`.
    async fn send(
        &mut self,
        api: &Api,
        state: &mut State,
        name: &str,
        params: &[(String, String)],
        now: DateTime<Utc>,
    ) -> anyhow::Result<(String, Answer, u32)> {
        let mut query = vec![
            ("serviceKey", self.service_key.clone()),
            (api.format.param.as_str(), api.format.value.clone()),
        ];
        query.extend(
            params
                .iter()
                .map(|(name, value)| (name.as_str(), value.clone())),
        );
        let url = format!("{}/{}/{}", self.base_uri, api.service, api.operation);
        let rate = self.rates.rate(&api.operation);
        let call = call_gateway(&self.http, rate, &api.operation, &url, &query).await;
        *state.budget.calls.entry(name.to_owned()).or_insert(0) += call.attempts;
        let (status, body) = call.answer?;
        let line = serde_json::to_string(&json!({
            "operation": api.operation,
            "request": params.iter().map(|(name, value)| (name.clone(), JsonValue::from(value.clone()))).collect::<serde_json::Map<_, _>>(),
            "requested_at_utc": now.to_rfc3339(),
            "http_status": status,
            "body": body,
        }))?;
        let answer = read_answer(&api.result_codes, status, &body)
            .with_context(|| format!("{} {params:?}", api.operation))?;
        Ok((line, answer, call.attempts))
    }
}

/// Asks every page of one unit.
async fn ask_unit(
    fetcher: &mut Fetcher,
    contract: &SourceContract,
    state: &mut State,
    unit: &Owed,
    now: DateTime<Utc>,
) -> anyhow::Result<UnitAnswer> {
    let api = &contract.apis[&unit.api];
    let mut asked = Asked::default();
    let mut seen = 0_u64;
    for page in 1_u64.. {
        if state.budget.quota_answered.contains(&unit.api)
            || fetcher.rates.unreachable(&api.operation)
        {
            return Ok(UnitAnswer::Stopped);
        }
        let mut params = unit.params(api);
        params.push(("pageNo".to_owned(), page.to_string()));
        params.push(("numOfRows".to_owned(), api.page_size.to_string()));
        let sent = fetcher.send(api, state, &unit.api, &params, now).await;
        if fetcher.rates.unreachable(&api.operation) {
            return Ok(UnitAnswer::Stopped);
        }
        let (line, answer, attempts) = sent?;
        asked.calls += attempts;
        asked.lines.push(line);
        match answer {
            Answer::NoData => break,
            Answer::QuotaRefused => {
                state.budget.quota_answered.insert(unit.api.clone());
                return Ok(UnitAnswer::Stopped);
            }
            Answer::Rows { items, total } => {
                seen += u64::try_from(items.len())?;
                if items.is_empty() || seen >= total {
                    ensure!(
                        seen == total,
                        "{}: {seen} rows on the pages, the provider counted {total}",
                        unit.key()
                    );
                    asked.rows = total;
                    break;
                }
            }
        }
    }
    Ok(UnitAnswer::Whole(asked))
}

// --- landing -----------------------------------------------------------------------------------------

/// One landed (or, in a dry run, planned) unit, as the manifest names it.
#[derive(Clone, Debug, Serialize)]
struct ManifestObject {
    dataset_slug: String,
    unit: String,
    object_key: String,
    checksum_sha256: String,
    size_bytes: u64,
    lines: usize,
    rows: u64,
    calls: u32,
    written: bool,
}

async fn persist<Uow, Storage>(
    contract: &SourceContract,
    output_dir: &Path,
    unit: &Owed,
    asked: &Asked,
    at: DateTime<Utc>,
    live: Option<(&Uow, &Storage)>,
) -> anyhow::Result<ManifestObject>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let api = &contract.apis[&unit.api];
    let id = unit.file_id();
    let label = unit.day.map_or_else(
        || "whole".to_owned(),
        |day| day.format("%Y%m%d").to_string(),
    );
    let params_label = label.clone();
    let mut objects = JsonLinesWriter::new(
        LineObjects {
            source: SourceCatalogEntry {
                id: SourceCatalogId::new(Uuid::new_v4()),
                slug: source_slug(PROVIDER, &unit.api)?,
                name: unit.api.clone(),
                provider: PROVIDER.to_owned(),
                dataset_name: unit.api.clone(),
                base_url: Some(contract.base_url.clone()),
                auth_kind: SourceAuthKind::ServiceKey,
                payload_format: SourcePayloadFormat::Json,
                license_name: None,
                license_url: None,
                terms_url: None,
                collection_frequency: Some("daily (root ADR-0646)".to_owned()),
                is_active: true,
                created_at: at,
                updated_at: at,
                version: 1,
            },
            operation: &api.operation,
            collected_at: at,
            file_id: Box::new(move |_| id.clone()),
            content_qualified: true,
            params: Box::new(move || json!({"unit": params_label})),
        },
        Target::of(live, output_dir),
    )?;
    objects.push_group(&asked.lines).await?;
    let landed = objects.finish().await?;
    let [object] = landed.as_slice() else {
        bail!(
            "{} landed as {} objects: one unit is one object",
            unit.key(),
            landed.len()
        );
    };
    Ok(ManifestObject {
        dataset_slug: unit.api.clone(),
        unit: label,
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
        })
    }
}

/// `collect-data-go-kr-open-api-snapshots`: one run of the lane.
///
/// # Errors
/// A bad contract or setting, a refused or inconsistent answer, or a failed landing. Units landed before the
/// failure stay landed and marked.
pub async fn run() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let config = Config::from_env(&contract)?;
    let now = Utc::now();
    for dir in [&config.output_dir, &config.state_dir] {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
    }
    let state_path = config.state_dir.join("state.json");
    let mut state = State::load(&state_path)?;
    state.roll_budget(now);

    let work = owed(&contract, &state.units, now);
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
        live_write_target_preflight()
            .context("data.go.kr OpenAPI snapshot live-write preflight failed")?;
        let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await
            .context("failed to connect to the database for the data.go.kr OpenAPI snapshots")?;
        Some((
            PgBronzeIngestUnitOfWork::new(pool),
            live_write_bronze_object_storage_from_env().await.context(
                "failed to configure object storage for the data.go.kr OpenAPI snapshots",
            )?,
        ))
    } else {
        None
    };

    let mut objects = Vec::new();
    let mut asked_units = 0_usize;
    let mut deferred = BTreeMap::<String, u32>::new();
    let mut stopped = BTreeSet::<String>::new();
    for unit in &work {
        if stopped.contains(&unit.api) || !state.fits(&unit.api) {
            *deferred.entry(unit.api.clone()).or_insert(0) += 1;
            continue;
        }
        let asked = match ask_unit(&mut fetcher, &contract, &mut state, unit, now).await? {
            UnitAnswer::Whole(asked) => asked,
            UnitAnswer::Stopped => {
                stopped.insert(unit.api.clone());
                *deferred.entry(unit.api.clone()).or_insert(0) += 1;
                continue;
            }
        };
        let object = if asked.rows == 0 {
            None
        } else {
            Some(match &live {
                Some((uow, storage)) => {
                    persist(
                        &contract,
                        &config.output_dir,
                        unit,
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
                        unit,
                        &asked,
                        now,
                        None,
                    )
                    .await?
                }
            })
        };
        let api = &contract.apis[&unit.api];
        state.units.insert(
            unit.key(),
            Mark {
                completed_utc: now,
                rows: asked.rows,
                settled: settled(&api.unit, unit.day, asked.rows, kst_date(now)),
                checksum_sha256: object.as_ref().map(|object| object.checksum_sha256.clone()),
            },
        );
        asked_units += 1;
        state.paces = fetcher.rates.learned();
        if config.live_write {
            // Saved after every unit: a later failure keeps what landed.
            state.save(&state_path)?;
        }
        objects.extend(object);
    }
    state.paces = fetcher.rates.learned();
    if config.live_write {
        state.save(&state_path)?;
    }
    let summary = json!({
        "owed": work.len(),
        "asked": asked_units,
        "landed": objects.len(),
        "rows": objects.iter().map(|object| object.rows).sum::<u64>(),
        "calls": state.budget.calls,
        "deferred": deferred,
        "quota_answered": state.budget.quota_answered,
        "parked_until": parked_until(&state.budget.quota_answered, now),
        "rates": fetcher.rates.evidence(),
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
    println!("data-go-kr-open-api-snapshot-summary-json {summary}");
    let written = objects.iter().any(|object| object.written);
    if all_parked(
        work.iter().map(|unit| unit.api.as_str()),
        &state.budget.quota_answered,
        asked_units > 0,
    ) {
        return Err(foundation_publisher_core::provider_outcome::Stopped(format!(
            "every data.go.kr OpenAPI this run owed is parked until {} (quota spent); nothing was asked whole (root ADR-0629)",
            quota_reset(now).to_rfc3339()
        ))
        .into());
    }
    foundation_publisher_core::pipes::outcome_warned(
        if written { "changed" } else { "unchanged" },
        Some(&summary),
        run_warning(&state.budget.quota_answered, now, &fetcher.rates.evidence()).as_deref(),
    );
    Ok(())
}

#[cfg(test)]
#[path = "data_go_kr_open_api_snapshot_collect/tests.rs"]
mod tests;
