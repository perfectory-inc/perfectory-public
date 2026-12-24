//! Temporary: the old 법정동 table's collector beside the engine's.

use std::{collections::BTreeMap, time::Duration};

use anyhow::{ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use collection_application::ports::BronzeIngestUnitOfWork;
use collection_application::{
    plan_public_data_bulk_file, PublicDataBulkFileIdentity, PublicDataBulkFilePlan,
    PublicDataBulkFilePlanInput,
};
use collection_domain::{
    build_bronze_content_object_key, source_slug, IngestionTrigger, SourceAuthKind,
    SourceCatalogEntry, SourcePayloadFormat,
};
use foundation_outbox::{FileObjectStorage, ObjectStorageService};
use foundation_shared_kernel::ids::{IngestionRunId, SourceCatalogId};
use outbound_http_infrastructure::{slow_down_of_transport, ProviderRate};
use reqwest::header::{CONTENT_TYPE, COOKIE, REFERER, SET_COOKIE};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;
use wiremock::{matchers::method, Mock, MockServer, Request, ResponseTemplate};

use crate::{
    bronze::Bronze,
    bronze_file_landing::{land_file, Landing, ProviderFile},
    http::Http,
    old_hub::landed,
    recording_ledger::RecordingLedger,
    seen::Seen,
    sources,
};

const OLD_CONTRACT: &str = include_str!("old_dong/old-contract.json");
const PROVIDER: &str = "code.go.kr";
const DATASET_SLUG: &str = "legal_dong_code";
const OPERATION: &str = "regCodeL";
const DATASET_NAME: &str = "행정표준코드 법정동 전체 표";
const TABLE_FILE_ID: &str = "regcode";
const PROBE_FILE_ID: &str = "regcode-probe";

fn source_contract() -> anyhow::Result<SourceContract> {
    serde_json::from_str(OLD_CONTRACT).context("the old contract")
}

struct CollectConfig {
    base_uri: String,
    rate: ProviderRate,
}

#[derive(Deserialize)]
struct SourceContract {
    base_url: String,
    request_timeout_seconds: u64,
    user_agent: String,
    full_table: FormEndpoint,
}

#[derive(Deserialize)]
struct FormEndpoint {
    #[serde(default)]
    warmup_path: Option<String>,
    path: String,
    form: BTreeMap<String, String>,
    #[serde(default)]
    changed_since_probe: Option<ChangedSinceProbe>,
}

/// `full_table.changed_since_probe`: the 변경기간 fields the probe adds to the table form, and the
/// window the daily run asks about ([`daily`]).
#[derive(Deserialize)]
struct ChangedSinceProbe {
    start_field: String,
    end_field: String,
    window_end: String,
}

/// The table response, before it is committed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Fetched {
    pub(crate) provider_file_id: String,
    pub(crate) provider_file_name: String,
    pub(crate) content_type: String,
    pub(crate) bytes: Vec<u8>,
}

/// The form a run posts: the full table's, or (`changed_since`) the same form narrowed to the
/// codes created or abolished from that day on through the contract's 변경기간 fields.
fn request_form(
    table: &FormEndpoint,
    changed_since: Option<NaiveDate>,
) -> anyhow::Result<Vec<(String, String)>> {
    let mut form = table.form.clone();
    if let Some(since) = changed_since {
        let probe = table
            .changed_since_probe
            .as_ref()
            .context("the contract's full_table has no changed_since_probe")?;
        form.insert(
            probe.start_field.clone(),
            since.format("%Y-%m-%d").to_string(),
        );
        form.insert(probe.end_field.clone(), probe.window_end.clone());
    }
    Ok(form.into_iter().collect())
}

/// One visit to the site: the form page for its session cookie, then the table forms posted with it,
/// each at the site's adaptive rate.
struct Session<'a> {
    contract: &'a SourceContract,
    config: &'a CollectConfig,
    http: reqwest::Client,
    cookie: String,
    requests: usize,
}

impl<'a> Session<'a> {
    /// GETs the form page for its session cookie.
    async fn open(contract: &'a SourceContract, config: &'a CollectConfig) -> anyhow::Result<Self> {
        let table = &contract.full_table;
        let warmup = table.warmup_path.as_deref().unwrap_or(&table.path);
        let http = reqwest::Client::builder()
            .user_agent(contract.user_agent.clone())
            .timeout(Duration::from_secs(contract.request_timeout_seconds))
            .build()
            .context("failed to build the code.go.kr HTTP client")?;
        let response = config
            .rate
            .ask(
                http.get(format!("{}{warmup}", config.base_uri)).send(),
                slow_down_of_transport,
            )
            .await
            .with_context(|| format!("failed to open {warmup}"))?;
        ensure!(
            response.status().is_success(),
            "code.go.kr {warmup} returned HTTP {}",
            response.status()
        );
        let cookie = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(|value| value.split(';').next())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        Ok(Self {
            contract,
            config,
            http,
            cookie,
            requests: 1,
        })
    }

    /// POSTs the table form: the full table, or (`changed_since`) the probe for that window.
    async fn post(&mut self, changed_since: Option<NaiveDate>) -> anyhow::Result<Fetched> {
        let table = &self.contract.full_table;
        let warmup = table.warmup_path.as_deref().unwrap_or(&table.path);
        let form = request_form(table, changed_since)?;
        self.requests += 1;
        let mut request = self
            .http
            .post(format!("{}{}", self.config.base_uri, table.path))
            .header(REFERER, format!("{}{warmup}", self.config.base_uri))
            .form(&form);
        if !self.cookie.is_empty() {
            request = request.header(COOKIE, self.cookie.clone());
        }
        let response = self
            .config
            .rate
            .ask(request.send(), slow_down_of_transport)
            .await
            .with_context(|| format!("failed to POST {}", table.path))?;
        ensure!(
            response.status().is_success(),
            "code.go.kr {} returned HTTP {}",
            table.path,
            response.status()
        );
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let bytes = response
            .bytes()
            .await
            .with_context(|| format!("failed to read the body of {}", table.path))?
            .to_vec();
        ensure!(
            !bytes.is_empty(),
            "code.go.kr {} answered with an empty body",
            table.path
        );
        let id = if changed_since.is_some() {
            PROBE_FILE_ID
        } else {
            TABLE_FILE_ID
        };
        Ok(Fetched {
            provider_file_name: format!("{id}.html"),
            provider_file_id: id.to_owned(),
            content_type,
            bytes,
        })
    }
}

fn plan(
    item: &Fetched,
    run_id: IngestionRunId,
    at: DateTime<Utc>,
) -> anyhow::Result<PublicDataBulkFilePlan> {
    let mut plan = plan_public_data_bulk_file(PublicDataBulkFilePlanInput {
        source_slug: &source_slug(PROVIDER, DATASET_SLUG)?,
        ingest_date: at.date_naive(),
        ingestion_run_id: run_id,
        identity: PublicDataBulkFileIdentity {
            operation: OPERATION.to_owned(),
            provider_file_period: None,
            provider_snapshot_date: Some(at.date_naive()),
            provider_file_id: item.provider_file_id.clone(),
            provider_file_name: item.provider_file_name.clone(),
            provider_updated_at: None,
        },
        raw_payload: item.bytes.clone(),
        content_type: item.content_type.clone(),
    })
    .with_context(|| {
        format!(
            "failed to plan the Bronze object for {}",
            item.provider_file_id
        )
    })?;
    plan.object_key = build_bronze_content_object_key(&plan.object_key, &plan.checksum_sha256)
        .with_context(|| format!("failed to content-qualify {}", plan.object_key.as_str()))?;
    Ok(plan)
}

async fn persist<Uow, Storage>(
    config: &CollectConfig,
    item: &Fetched,
    at: DateTime<Utc>,
    uow: &Uow,
    storage: &Storage,
) -> anyhow::Result<String>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let landing = Landing {
        source: &source_catalog_entry(at)?,
        trigger: IngestionTrigger::Scheduled,
        run_params: json!({
            "operation": OPERATION,
            "objects": 1,
            "rate": config.rate.evidence(),
        }),
        records: None,
        provider_file: Some(ProviderFile {
            id: item.provider_file_id.clone(),
            name: item.provider_file_name.clone(),
        }),
        at,
    };
    let landed = land_file(uow, storage, landing, |run| plan(item, run, at)).await?;
    Ok(landed.object_key)
}

fn source_catalog_entry(now: DateTime<Utc>) -> anyhow::Result<SourceCatalogEntry> {
    Ok(SourceCatalogEntry {
        id: SourceCatalogId::new(Uuid::new_v4()),
        slug: source_slug(PROVIDER, DATASET_SLUG)?,
        name: DATASET_NAME.to_owned(),
        provider: PROVIDER.to_owned(),
        dataset_name: DATASET_SLUG.to_owned(),
        base_url: Some(source_contract()?.base_url),
        auth_kind: SourceAuthKind::NoAuth,
        payload_format: SourcePayloadFormat::Html,
        license_name: None,
        license_url: None,
        terms_url: None,
        collection_frequency: Some("daily".to_owned()),
        is_active: true,
        created_at: now,
        updated_at: now,
        version: 1,
    })
}

/// What a request says: its method, its path, the headers that matter and its body.
fn said(request: &Request) -> String {
    let header = |name: &str| {
        request
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("-")
            .to_owned()
    };
    format!(
        "{} {} {} {} {} {}",
        request.method,
        request.url.path(),
        header("user-agent"),
        header("cookie"),
        header("referer"),
        String::from_utf8_lossy(&request.body)
    )
}

#[tokio::test]
async fn the_engine_lands_what_the_old_legal_dong_collector_landed() -> anyhow::Result<()> {
    let contract: JsonValue = serde_json::from_str(OLD_CONTRACT)?;
    let head: String = contract["full_table"]["headers"]
        .as_array()
        .context("headers")?
        .iter()
        .map(|name| format!("<td>{}</td>", name.as_str().unwrap_or_default()))
        .collect();
    let page = format!(
        "<table><thead><tr>{head}</tr></thead>\n<tr><td>9900000001</td><td>합성도 가상</td><td>현존</td>\
         <td>9900000000</td><td>01</td><td>20990101</td><td></td><td></td><td>가상</td><td></td><td></td>\n</table>"
    );
    let site = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200).insert_header("set-cookie", "JSESSIONID=synthetic; Path=/"),
        )
        .mount(&site)
        .await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(page.clone(), "text/html;charset=UTF-8"),
        )
        .mount(&site)
        .await;
    let at = DateTime::parse_from_rfc3339("2099-06-04T03:04:05Z")?.to_utc();
    let (old_root, new_root) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let (old_ledger, new_ledger) = (RecordingLedger::default(), RecordingLedger::default());

    let old_contract = source_contract()?;
    let config = CollectConfig {
        base_uri: site.uri(),
        rate: ProviderRate::new("code.go.kr"),
    };
    let mut session = Session::open(&old_contract, &config).await?;
    session.post(NaiveDate::from_ymd_opt(2099, 5, 4)).await?;
    let fetched = session.post(None).await?;
    let store = FileObjectStorage::new(old_root.path())?;
    persist(&config, &fetched, at, &old_ledger, &store).await?;

    let (mut spec, _) = sources::named("code-go-kr")?;
    // The rows keep the source's own address; only the requests go to the test's site.
    let http = Http::new(&spec, &site.uri())?;
    let dataset = spec.datasets.remove(DATASET_SLUG).context("the dataset")?;
    let store = FileObjectStorage::new(new_root.path())?;
    let mut out = Bronze::new(
        &spec,
        &dataset,
        Seen::nothing("codegokr__legal_dong_code"),
        &new_ledger,
        &store,
        at,
    );
    let failed =
        crate::run::collect(&sources::code_go_kr::of_dataset(&dataset)?, &http, &mut out).await;
    assert!(failed.is_empty(), "{failed:?}");

    let requests = site.received_requests().await.context("requests")?;
    let said: Vec<String> = requests.iter().map(said).collect();
    assert_eq!(said.len(), 6);
    assert_eq!(said[..3], said[3..]);
    let old: Vec<String> = landed(&old_ledger, old_root.path())?
        .into_iter()
        .map(|row| {
            row.replace(
                r#""collection_frequency":"daily""#,
                r#""collection_frequency":"checked daily, published irregularly""#,
            )
        })
        .collect();
    assert_eq!(old.len(), 5);
    assert_eq!(old, landed(&new_ledger, new_root.path())?);
    Ok(())
}
