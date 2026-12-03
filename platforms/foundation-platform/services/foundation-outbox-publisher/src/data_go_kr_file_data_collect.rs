//! data.go.kr file data (파일 데이터), Bronze collection (root ADR-0280 §4, ADR-0401 §1).
//!
//! `data-go-kr-file-data.contract.json` lists the files; a run collects the ones its job names
//! (`..._DATASETS`). For each, the portal names the current file in a metadata answer (`atchFileId`);
//! the file itself is fetched by that id. A run asks each file's metadata once and fetches the file
//! only when its id differs from the last one landed (`<dataset_slug>/accepted.json` in the state
//! directory), so one file is fetched once, and a new edition is a new object. The file lands in
//! Bronze as received, under its own source (`datagokr__<dataset_slug>`), keyed by its bytes (root
//! ADR-0152, ADR-0604: `<dataset-slug>--sha256-<hex>.<ext>`; the portal's file id is the ledger
//! row's provenance), so the same bytes filed again under a new id are one object. The Silver loads
//! open it and check its rows. Nothing here reads the CSV.
//!
//! The three 표준데이터 (`format: standard_pages`) have no portal file id: their rows come through the
//! dataset page's own keyless download (`standard_download`, root ADR-0453). A run asks the current
//! table and its column list, then every page of one pass; the pass is a new edition only when its
//! rows (their SHA-256, sorted) differ from the last pass landed, and it lands as every answer's raw
//! line in one gzip JSON-lines object (the Onbid collector's Bronze shape). When the platform's
//! service key is set, a landed pass is cross-checked against the `OpenAPI`'s total; that check is
//! recorded in the manifest and never fails the file.
//!
//! A file that lists `past_editions` has its earlier editions walked too (root ADR-0604): the dataset
//! page's 주기성 과거 데이터 list (`past_editions.path`, asked with the current edition's keys) names
//! each by its own `publicDataDetailPk`, and the same metadata ask with that key names its file. A run
//! lands at most `max_per_run` of the editions not yet asked, oldest registered first, and records each
//! in `<dataset_slug>/past.json` as it goes; an edition whose file is already landed is recorded
//! without a download. An earlier edition may arrive as another format than the current one (a CSV
//! among zips): it lands as what it is.
//!
//! One file's failure does not stop the others (each commits on its own); the run fails at the end
//! naming every file that failed. A run writes `..._OUTPUT_DIR/manifest.json` and a local copy of
//! each file it fetched; its last stdout line says whether it landed a new file.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use collection_application::ports::{BronzeIngestUnitOfWork, CompleteIngestionRunCommand};
use collection_application::{
    plan_public_data_bulk_file, BronzeCommitter, BronzePayload, PlannedBronzeObject,
    PublicDataBulkFileIdentity, PublicDataBulkFilePlan, PublicDataBulkFilePlanInput,
};
use collection_domain::{
    build_bronze_content_object_key, source_slug, BronzeObject, IngestionRun, IngestionRunStatus,
    IngestionTrigger, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat,
};
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_outbox::ObjectStorageService;
use foundation_publisher_core::ledger_pool;
use foundation_shared_kernel::ids::{BronzeObjectId, IngestionRunId, SourceCatalogId};
use outbound_http_infrastructure::{
    execute_paced, redact_transport_error, slow_down_in_chain, slow_down_of_transport,
    AttemptError, ProviderRate, RateEvidence, ResilienceAudit, ResilienceCtx, SlowDown,
    DATA_GO_KR_FILE,
};
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use crate::bronze_line_objects::{JsonLinesWriter, LineObjects, Target};
use crate::bronze_object_storage::{
    live_write_bronze_object_storage_from_env, live_write_target_preflight,
    BronzeObjectStorageWriter,
};
use crate::data_go_kr_onbid_collect::{call_gateway, read_answer, Answer, ResultCodes};
use crate::public_data_control_support::{optional_env_value, required_env_value, write_json_file};

/// `infra/lakehouse/contracts/data-go-kr-file-data.contract.json`, as compiled in.
pub(crate) const CONTRACT_JSON: &str =
    include_str!("../../../infra/lakehouse/contracts/data-go-kr-file-data.contract.json");
const PROVIDER: &str = "data.go.kr";
const PREFIX: &str = "FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA";
const MANIFEST_SCHEMA: &str = "foundation-platform.data_go_kr_file_data_collect.v1";
const BRONZE_CACHE_CONTROL: &str = "no-store, max-age=0";
const BRONZE_COMMITTER: BronzeCommitter = BronzeCommitter::new();
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
const SERVICE_KEY_ENV: &str = "DATA_GO_KR_SERVICE_KEY";

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Metadata {
    pub(crate) path: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Download {
    pub(crate) path: String,
    pub(crate) query: BTreeMap<String, String>,
}

/// How a file arrives: a zip archive, one CSV as it is, or the pages of a 표준데이터 download pass.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FileFormat {
    Zip,
    Csv,
    StandardPages,
}

/// The dataset page's keyless 표준데이터 download.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct StandardDownload {
    pub(crate) columns_path: String,
    pub(crate) columns_query: BTreeMap<String, String>,
    pub(crate) rows_path: String,
    pub(crate) page_size: u64,
}

/// One `standard_pages` file's dataset and its per-run cap.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct StandardFile {
    pub(crate) public_data_pk: String,
    pub(crate) max_pages: u64,
}

/// The 표준데이터 `OpenAPI` a landed `standard_pages` pass is cross-checked against.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Openapi {
    pub(crate) base_url: String,
    pub(crate) query: BTreeMap<String, String>,
    pub(crate) result_codes: ResultCodes,
}

/// One `standard_pages` file's `OpenAPI` operation.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct OpenapiFile {
    pub(crate) path: String,
}

/// The dataset page's list of a file's earlier editions (root ADR-0604).
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct PastEditionList {
    pub(crate) path: String,
}

/// How many earlier editions of a file one run may land.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct PastEditionsFile {
    pub(crate) max_per_run: usize,
}

/// One file of the contract. The Silver-side fields (header, bounds, keys) are not read here.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ContractFile {
    /// The key it is listed under: the catalog's `dataset_slug`.
    #[serde(skip)]
    pub(crate) dataset_slug: String,
    pub(crate) operation: String,
    pub(crate) name_ko: String,
    pub(crate) published: String,
    /// The portal metadata ask; a `standard_pages` file has none.
    #[serde(default)]
    pub(crate) metadata_query: BTreeMap<String, String>,
    pub(crate) format: FileFormat,
    pub(crate) standard: Option<StandardFile>,
    pub(crate) openapi: Option<OpenapiFile>,
    /// A file too large for the contract-wide timeout states its own.
    pub(crate) request_timeout_seconds: Option<u64>,
    /// Its earlier editions are walked too (root ADR-0604).
    pub(crate) past_editions: Option<PastEditionsFile>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SourceContract {
    pub(crate) base_url: String,
    pub(crate) user_agent: String,
    pub(crate) request_timeout_seconds: u64,
    pub(crate) metadata: Metadata,
    pub(crate) download: Download,
    pub(crate) standard_download: StandardDownload,
    pub(crate) openapi: Openapi,
    pub(crate) past_editions: PastEditionList,
    pub(crate) files: BTreeMap<String, ContractFile>,
}

pub(crate) fn source_contract() -> anyhow::Result<SourceContract> {
    let mut contract: SourceContract = serde_json::from_str(CONTRACT_JSON)
        .context("data-go-kr-file-data.contract.json is not valid")?;
    for (slug, file) in &mut contract.files {
        file.dataset_slug.clone_from(slug);
    }
    Ok(contract)
}

/// The contract's files a job names, in the job's order; an unknown or repeated name refuses.
pub(crate) fn selected<'c>(
    contract: &'c SourceContract,
    names: &str,
) -> anyhow::Result<Vec<&'c ContractFile>> {
    let mut picked: Vec<&ContractFile> = Vec::new();
    for name in names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        let file = contract
            .files
            .get(name)
            .with_context(|| format!("the file-data contract has no file {name:?}"))?;
        ensure!(
            !picked.iter().any(|seen| seen.dataset_slug == name),
            "{PREFIX}_DATASETS names {name:?} twice"
        );
        picked.push(file);
    }
    ensure!(!picked.is_empty(), "{PREFIX}_DATASETS names no file");
    Ok(picked)
}

/// The file the metadata answer names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Announced {
    pub(crate) attach_file_id: String,
    pub(crate) updated_at: Option<String>,
}

/// Reads the metadata answer: `atchFileId` names the current file.
pub(crate) fn read_metadata(body: &str) -> anyhow::Result<Announced> {
    let value: JsonValue =
        serde_json::from_str(body).context("the file metadata answer is not JSON")?;
    let attach_file_id = value["atchFileId"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .context("the file metadata answer names no atchFileId")?;
    ensure!(
        attach_file_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "the file metadata answer names an unexpected atchFileId {attach_file_id:?}"
    );
    Ok(Announced {
        attach_file_id: attach_file_id.to_owned(),
        updated_at: value["dataSetFileDetailInfo"]["updtDt"]
            .as_str()
            .map(str::to_owned),
    })
}

/// The Bronze leaf of a file: its dataset and portal id, lowercased into the key's alphabet.
pub(crate) fn provider_file_id(file: &ContractFile, announced: &Announced) -> String {
    format!(
        "{}-{}",
        file.dataset_slug.replace('_', "-"),
        announced
            .attach_file_id
            .to_ascii_lowercase()
            .replace('_', "-")
    )
}

/// What a portal file arrived as: a zip opens with its magic, and anything else is read as the CSV
/// (an earlier edition may differ from the current one, root ADR-0604).
fn arrived(file: &ContractFile, bytes: &[u8]) -> FileFormat {
    match file.format {
        FileFormat::StandardPages => FileFormat::StandardPages,
        FileFormat::Zip | FileFormat::Csv if bytes.starts_with(ZIP_MAGIC) => FileFormat::Zip,
        FileFormat::Zip | FileFormat::Csv => FileFormat::Csv,
    }
}

fn extension(format: FileFormat) -> &'static str {
    match format {
        FileFormat::Zip => "zip",
        FileFormat::Csv => "csv",
        FileFormat::StandardPages => "gz",
    }
}

fn state_path(state_dir: &Path, file: &ContractFile) -> PathBuf {
    state_dir.join(&file.dataset_slug).join("accepted.json")
}

fn past_path(state_dir: &Path, file: &ContractFile) -> PathBuf {
    state_dir.join(&file.dataset_slug).join("past.json")
}

/// The earlier editions already asked: each one's `publicDataDetailPk` and the file it named.
fn past_asked(state_dir: &Path, file: &ContractFile) -> anyhow::Result<BTreeMap<String, String>> {
    let path = past_path(state_dir, file);
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let value: JsonValue = serde_json::from_slice(
        &std::fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?,
    )
    .with_context(|| format!("{} is not JSON", path.display()))?;
    serde_json::from_value(value["editions"].clone())
        .with_context(|| format!("{} lists no editions", path.display()))
}

fn last_accepted(state_dir: &Path, file: &ContractFile) -> anyhow::Result<Option<String>> {
    let path = state_path(state_dir, file);
    if !path.exists() {
        return Ok(None);
    }
    let value: JsonValue = serde_json::from_slice(
        &std::fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?,
    )
    .with_context(|| format!("{} is not JSON", path.display()))?;
    Ok(value["attach_file_id"].as_str().map(str::to_owned))
}

/// The portal's and the `OpenAPI`'s adaptive rates for one run (root ADR-0629): no fixed spacing.
pub(crate) struct Rates {
    pub(crate) portal: ProviderRate,
    pub(crate) openapi: ProviderRate,
}

impl Default for Rates {
    fn default() -> Self {
        Self {
            portal: ProviderRate::new("data.go.kr file portal"),
            openapi: ProviderRate::new("data.go.kr OpenAPI"),
        }
    }
}

impl Rates {
    fn evidence(&self) -> [RateEvidence; 2] {
        [self.portal.evidence(), self.openapi.evidence()]
    }
}

/// A portal failure's slow-down: a timeout or a lost connection somewhere in its chain.
fn slow_down_of(error: &anyhow::Error) -> Option<SlowDown> {
    slow_down_in_chain(error.chain())
}

struct Config {
    base_uri: String,
    openapi_base_uri: String,
    service_key: Option<String>,
    rates: Rates,
    live_write: bool,
    output_dir: PathBuf,
    state_dir: PathBuf,
    datasets: String,
}

impl Config {
    fn from_env(contract: &SourceContract) -> anyhow::Result<Self> {
        Ok(Self {
            base_uri: optional_env_value(&format!("{PREFIX}_BASE_URI"))?
                .unwrap_or_else(|| contract.base_url.clone())
                .trim_end_matches('/')
                .to_owned(),
            openapi_base_uri: optional_env_value(&format!("{PREFIX}_OPENAPI_BASE_URI"))?
                .unwrap_or_else(|| contract.openapi.base_url.clone())
                .trim_end_matches('/')
                .to_owned(),
            service_key: optional_env_value(SERVICE_KEY_ENV)?.filter(|key| !key.trim().is_empty()),
            rates: Rates::default(),
            live_write: matches!(
                optional_env_value(&format!("{PREFIX}_LIVE_WRITE"))?
                    .map(|value| value.trim().to_ascii_lowercase())
                    .as_deref(),
                Some("1" | "true" | "yes")
            ),
            output_dir: PathBuf::from(required_env_value(&format!("{PREFIX}_OUTPUT_DIR"))?),
            state_dir: PathBuf::from(required_env_value(&format!("{PREFIX}_STATE_DIR"))?),
            datasets: required_env_value(&format!("{PREFIX}_DATASETS"))?,
        })
    }
}

/// Refuses a download that is not the file: a zip must open as one, and a CSV is never markup
/// (the portal answers a login or notice page with HTTP 200).
fn check_download(file: &ContractFile, format: FileFormat, bytes: &[u8]) -> anyhow::Result<()> {
    match format {
        FileFormat::Zip => ensure!(
            bytes.starts_with(ZIP_MAGIC),
            "the {} download is not a zip ({} bytes)",
            file.dataset_slug,
            bytes.len()
        ),
        // Read page by page in `fetch_standard`.
        FileFormat::StandardPages => {}
        FileFormat::Csv => {
            let head = bytes.trim_ascii_start();
            ensure!(
                !head.is_empty() && !head.starts_with(b"<") && !head.starts_with(ZIP_MAGIC),
                "the {} download is not a CSV ({} bytes)",
                file.dataset_slug,
                bytes.len()
            );
        }
    }
    Ok(())
}

/// The edition id of a pass: the start of the SHA-256 of its rows, sorted, so a pass the provider
/// merely reorders is the same edition.
pub(crate) fn pass_id(items: &[JsonValue]) -> String {
    use sha2::{Digest, Sha256};
    let mut rows = items.iter().map(JsonValue::to_string).collect::<Vec<_>>();
    rows.sort_unstable();
    let mut digest = Sha256::new();
    for row in &rows {
        digest.update(row.as_bytes());
        digest.update(b"\n");
    }
    let hex = format!("{:x}", digest.finalize());
    format!("rows_{}", &hex[..16])
}

fn http_client(contract: &SourceContract, timeout_seconds: u64) -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(contract.user_agent.clone())
        .timeout(Duration::from_secs(timeout_seconds))
        .build()
        .context("failed to build the data.go.kr HTTP client")
}

/// The current table the column-list answer names: its service table, the column list the rows are
/// asked by, and the row count.
pub(crate) fn read_columns(body: &str) -> anyhow::Result<(String, Vec<String>, u64)> {
    let value: JsonValue =
        serde_json::from_str(body).context("the 표준데이터 column list is not JSON")?;
    let table = value["tableVO"]["svcTableNm"]
        .as_str()
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .context("the 표준데이터 column list names no service table")?;
    let columns = value["tableVO"]["colNmList"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .map(|column| column.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
        .filter(|columns| !columns.is_empty())
        .context("the 표준데이터 column list has no colNmList of names")?;
    let total = value["totalCount"]
        .as_u64()
        .context("the 표준데이터 column list has no totalCount")?;
    Ok((table.to_owned(), columns, total))
}

/// Asks one download answer and keeps its raw Bronze line: what was asked, when, and the body.
async fn ask_standard(
    http: &reqwest::Client,
    file: &ContractFile,
    url: String,
    kind: &str,
    query: Vec<(String, String)>,
    lines: &mut Vec<String>,
) -> anyhow::Result<String> {
    let response = http
        .get(url)
        .query(&query)
        .send()
        .await
        .with_context(|| format!("the {} {kind} request failed", file.dataset_slug))?;
    let status = response.status().as_u16();
    let body = response.text().await?;
    ensure!(
        (200..300).contains(&status),
        "the {} {kind} request answered HTTP {status}",
        file.dataset_slug
    );
    lines.push(serde_json::to_string(&json!({
        "operation": file.operation,
        "kind": kind,
        "request": query,
        "requested_at_utc": Utc::now().to_rfc3339(),
        "http_status": status,
        "body": body,
    }))?);
    Ok(body)
}

/// Asks the current table of one `standard_pages` file and every page of its rows. `None` when its
/// rows are the last landed pass's; otherwise the pass, its row count and every answer's raw line.
pub(crate) async fn fetch_standard(
    contract: &SourceContract,
    file: &ContractFile,
    base_uri: &str,
    rates: &Rates,
    requests: &mut usize,
    last: Option<&str>,
) -> anyhow::Result<Option<(Announced, usize, Vec<String>)>> {
    let slug = &file.dataset_slug;
    let standard = file
        .standard
        .as_ref()
        .with_context(|| format!("{slug} is standard_pages without a standard entry"))?;
    let download = &contract.standard_download;
    let http = http_client(contract, contract.request_timeout_seconds)?;
    let mut lines = Vec::new();
    let mut query = vec![("pk".to_owned(), standard.public_data_pk.clone())];
    query.extend(download.columns_query.clone());
    *requests += 1;
    let body = rates
        .portal
        .ask(
            ask_standard(
                &http,
                file,
                format!("{base_uri}{}", download.columns_path),
                "columns",
                query,
                &mut lines,
            ),
            slow_down_of,
        )
        .await?;
    let (table, columns, total) = read_columns(&body).with_context(|| slug.clone())?;
    let pages = total.div_ceil(download.page_size);
    ensure!(
        pages <= standard.max_pages,
        "{slug} reports {total} rows, {pages} pages, more than its {} (the per-run cap)",
        standard.max_pages
    );
    let mut items = Vec::new();
    for page in 1..=pages {
        let mut query = vec![
            ("publicDataPk".to_owned(), standard.public_data_pk.clone()),
            ("totalCount".to_owned(), total.to_string()),
            ("svcTableNm".to_owned(), table.clone()),
            ("perPage".to_owned(), download.page_size.to_string()),
            ("page".to_owned(), page.to_string()),
        ];
        query.extend(
            columns
                .iter()
                .map(|column| ("colNmList".to_owned(), column.clone())),
        );
        *requests += 1;
        let body = rates
            .portal
            .ask(
                ask_standard(
                    &http,
                    file,
                    format!("{base_uri}{}", download.rows_path),
                    "rows",
                    query,
                    &mut lines,
                ),
                slow_down_of,
            )
            .await?;
        let rows: Vec<JsonValue> = serde_json::from_str(&body)
            .with_context(|| format!("{slug} page {page} is not a JSON array"))?;
        ensure!(
            rows.iter().all(JsonValue::is_object),
            "{slug} page {page} holds a row that is not an object"
        );
        items.extend(rows);
    }
    ensure!(
        items.len() as u64 == total,
        "{slug} answered {} rows of the {total} its column list reports",
        items.len()
    );
    ensure!(!items.is_empty(), "{slug} answered no rows");
    let id = pass_id(&items);
    if last == Some(id.as_str()) {
        return Ok(None);
    }
    Ok(Some((
        Announced {
            attach_file_id: id,
            updated_at: None,
        },
        items.len(),
        lines,
    )))
}

/// The `OpenAPI` cross-check of a landed pass of `rows` rows: one row asked, and whether the total
/// the gateway reports is the pass's. Never an error: no key, or a key the gateway refuses, is
/// recorded as such (root ADR-0453).
pub(crate) async fn openapi_check(
    contract: &SourceContract,
    file: &ContractFile,
    base_uri: &str,
    service_key: Option<&str>,
    rates: &Rates,
    requests: &mut usize,
    rows: usize,
) -> JsonValue {
    let (Some(key), Some(api)) = (service_key, file.openapi.as_ref()) else {
        return json!({"status": "skipped", "reason": "no service key"});
    };
    let asked = async {
        let http = http_client(contract, contract.request_timeout_seconds)?;
        let mut params = contract.openapi.query.clone();
        params.insert("pageNo".to_owned(), "1".to_owned());
        params.insert("numOfRows".to_owned(), "1".to_owned());
        let mut query = vec![("serviceKey", key.to_owned())];
        query.extend(
            params
                .iter()
                .map(|(name, value)| (name.as_str(), value.clone())),
        );
        let call = call_gateway(
            &http,
            &rates.openapi,
            "the OpenAPI",
            &format!("{base_uri}{}", api.path),
            &query,
        )
        .await;
        *requests += usize::try_from(call.attempts).unwrap_or(usize::MAX);
        // A 429 that outlived the backoff stops this cross-check for the run (root ADR-0629, addendum
        // 2026-12-03 c): it is skipped with that reason, the files are not, and the next run asks again.
        if call.parked {
            anyhow::bail!(
                "the OpenAPI answered HTTP 429 through the backoff; asked again next run"
            );
        }
        let (status, body) = call.answer?;
        read_answer(&contract.openapi.result_codes, status, &body)
    };
    match asked.await {
        Ok(Answer::Rows { total, .. }) => {
            let matches = total == rows as u64;
            if !matches {
                tracing::warn!(dataset = %file.dataset_slug, openapi_total = total, rows, "the OpenAPI total is not the landed pass's");
            }
            json!({"status": if matches { "matches" } else { "differs" }, "openapi_total": total, "rows": rows})
        }
        Ok(Answer::NoData) => json!({"status": "differs", "openapi_total": 0, "rows": rows}),
        Ok(Answer::QuotaRefused) => {
            json!({"status": "skipped", "reason": "the daily quota is spent"})
        }
        Err(error) => json!({"status": "skipped", "reason": format!("{error:#}")}),
    }
}

fn file_client(contract: &SourceContract, file: &ContractFile) -> anyhow::Result<reqwest::Client> {
    http_client(
        contract,
        file.request_timeout_seconds
            .unwrap_or(contract.request_timeout_seconds),
    )
}

/// Asks the metadata of one edition: `query` is the file's own ask, or an earlier edition's.
async fn announce(
    contract: &SourceContract,
    http: &reqwest::Client,
    base_uri: &str,
    query: &BTreeMap<String, String>,
    rates: &Rates,
    requests: &mut usize,
) -> anyhow::Result<Announced> {
    *requests += 1;
    let response = rates
        .portal
        .ask(
            http.get(format!("{base_uri}{}", contract.metadata.path))
                .query(query)
                .send(),
            slow_down_of_transport,
        )
        .await
        .context("the file metadata request failed")?;
    ensure!(
        response.status().is_success(),
        "the file metadata answered HTTP {}",
        response.status()
    );
    read_metadata(&response.text().await?)
}

/// The provider name the download's retries are recorded under.
const FILE_PROVIDER: &str = "data.go.kr file";

/// The download's retry policy; the unit tests wait milliseconds, not the portal's half minute.
#[cfg(not(test))]
const FILE_POLICY: outbound_http_infrastructure::ResiliencePolicy = DATA_GO_KR_FILE;
#[cfg(test)]
const FILE_POLICY: outbound_http_infrastructure::ResiliencePolicy =
    outbound_http_infrastructure::ResiliencePolicy {
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(2),
        ..DATA_GO_KR_FILE
    };

/// Downloads the file a metadata answer named. One attempt is the request, its status and its whole
/// body (`execute_paced` at the portal's adaptive rate, policy `DATA_GO_KR_FILE`): a body the portal
/// cuts mid-transfer, a 5xx or a 429 is asked again after a backoff (a 429, 503, 504, timeout or cut
/// connection also slows the portal down, root ADR-0629); any other status is not. 2026-11-26 13:07Z one cut body
/// of the pension workplace's sixteenth earlier edition failed the whole run.
async fn download(
    contract: &SourceContract,
    http: &reqwest::Client,
    base_uri: &str,
    announced: &Announced,
    rates: &Rates,
    requests: &mut usize,
) -> anyhow::Result<Vec<u8>> {
    let mut query = contract.download.query.clone();
    query.insert("atchFileId".to_owned(), announced.attach_file_id.clone());
    let url = format!("{base_uri}{}", contract.download.path);
    let attempts = std::sync::atomic::AtomicUsize::new(0);
    let audit = ResilienceAudit::new(FILE_PROVIDER);
    let ctx = ResilienceCtx {
        breaker: None,
        policy: &FILE_POLICY,
        audit: &audit,
    };
    let bytes = execute_paced(&ctx, &rates.portal, || async {
        attempts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        download_once(http, &url, &query).await
    })
    .await;
    *requests += attempts.load(std::sync::atomic::Ordering::Relaxed);
    Ok(bytes?)
}

/// One attempt of [`download`].
async fn download_once(
    http: &reqwest::Client,
    url: &str,
    query: &BTreeMap<String, String>,
) -> Result<Vec<u8>, AttemptError> {
    let response = http.get(url).query(query).send().await.map_err(|error| {
        AttemptError::transport(
            format!(
                "the file download failed: {}",
                redact_transport_error(&error)
            ),
            &error,
        )
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(AttemptError::status(
            format!("the file download answered HTTP {status}"),
            status,
            response.headers(),
        ));
    }
    response.bytes().await.map(Vec::from).map_err(|error| {
        AttemptError::transport(
            format!("the file body was cut: {}", redact_transport_error(&error)),
            &error,
        )
    })
}

/// Asks one file's metadata, and the file when it is new. `None` when the last landed file is
/// current. `requests` counts this run's requests.
pub(crate) async fn fetch(
    contract: &SourceContract,
    file: &ContractFile,
    base_uri: &str,
    rates: &Rates,
    requests: &mut usize,
    last: Option<&str>,
) -> anyhow::Result<Option<(Announced, Vec<u8>)>> {
    let http = file_client(contract, file)?;
    let announced = announce(
        contract,
        &http,
        base_uri,
        &file.metadata_query,
        rates,
        requests,
    )
    .await?;
    if last == Some(announced.attach_file_id.as_str()) {
        return Ok(None);
    }
    let bytes = download(contract, &http, base_uri, &announced, rates, requests).await?;
    check_download(file, file.format, &bytes)?;
    Ok(Some((announced, bytes)))
}

/// One earlier edition the dataset page lists: its own metadata key and the day it was registered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PastEdition {
    pub(crate) detail_pk: String,
    pub(crate) registered: String,
}

fn selector(text: &str) -> anyhow::Result<Selector> {
    Selector::parse(text).map_err(|error| anyhow::anyhow!("selector {text:?}: {error:?}"))
}

/// Reads the dataset page's list of earlier editions, oldest registered first. A list with no
/// edition, or an edition without its key or day, refuses: the page is not the list.
pub(crate) fn read_past_editions(body: &str) -> anyhow::Result<Vec<PastEdition>> {
    let page = Html::parse_document(body);
    let (row, link, cell) = (
        selector("tr")?,
        selector("a.openFileDetailPopup")?,
        selector("td")?,
    );
    let mut editions = Vec::new();
    for tr in page.select(&row) {
        let Some(anchor) = tr.select(&link).next() else {
            continue;
        };
        let detail_pk = anchor
            .value()
            .attr("data-public-pk")
            .unwrap_or_default()
            .trim()
            .to_owned();
        ensure!(
            detail_pk.starts_with("uddi:")
                && detail_pk
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_')),
            "the past-edition list names an unexpected key {detail_pk:?}"
        );
        let registered = tr
            .select(&cell)
            .nth(1)
            .map(|td| td.text().collect::<String>().trim().to_owned())
            .unwrap_or_default();
        ensure!(
            chrono::NaiveDate::parse_from_str(&registered, "%Y-%m-%d").is_ok(),
            "the past edition {detail_pk} names no registration day ({registered:?})"
        );
        editions.push(PastEdition {
            detail_pk,
            registered,
        });
    }
    ensure!(
        !editions.is_empty(),
        "the past-edition list names no edition"
    );
    editions.sort_by(|a, b| {
        a.registered
            .cmp(&b.registered)
            .then_with(|| a.detail_pk.cmp(&b.detail_pk))
    });
    editions.dedup_by(|a, b| a.detail_pk == b.detail_pk);
    Ok(editions)
}

/// Asks the dataset page for a file's earlier editions, with the current edition's keys.
async fn list_past(
    contract: &SourceContract,
    http: &reqwest::Client,
    base_uri: &str,
    file: &ContractFile,
    rates: &Rates,
    requests: &mut usize,
) -> anyhow::Result<Vec<PastEdition>> {
    let form = ["publicDataPk", "publicDataDetailPk"]
        .into_iter()
        .map(|key| {
            file.metadata_query
                .get(key)
                .map(|value| (key, value.as_str()))
                .with_context(|| {
                    format!("{} has no {key} to list its editions by", file.dataset_slug)
                })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    *requests += 1;
    let response = rates
        .portal
        .ask(
            http.post(format!("{base_uri}{}", contract.past_editions.path))
                .form(&form)
                .send(),
            slow_down_of_transport,
        )
        .await
        .context("the past-edition list request failed")?;
    ensure!(
        response.status().is_success(),
        "the past-edition list answered HTTP {}",
        response.status()
    );
    read_past_editions(&response.text().await?)
}

/// The earlier editions a run asks: those not yet asked, oldest first, at most `max_per_run`.
pub(crate) fn owed_past<'l>(
    listed: &'l [PastEdition],
    asked: &BTreeMap<String, String>,
    max_per_run: usize,
) -> Vec<&'l PastEdition> {
    listed
        .iter()
        .filter(|edition| !asked.contains_key(&edition.detail_pk))
        .take(max_per_run)
        .collect()
}

/// Asks one earlier edition's metadata, and its file unless that file is one already landed
/// (`landed`): the bytes are `None` then.
pub(crate) async fn fetch_past(
    contract: &SourceContract,
    file: &ContractFile,
    edition: &PastEdition,
    base_uri: &str,
    rates: &Rates,
    requests: &mut usize,
    landed: &BTreeSet<String>,
) -> anyhow::Result<(Announced, Option<Vec<u8>>)> {
    let http = file_client(contract, file)?;
    let mut query = file.metadata_query.clone();
    query.insert("publicDataDetailPk".to_owned(), edition.detail_pk.clone());
    let announced = announce(contract, &http, base_uri, &query, rates, requests).await?;
    if landed.contains(&announced.attach_file_id) {
        return Ok((announced, None));
    }
    let bytes = download(contract, &http, base_uri, &announced, rates, requests).await?;
    check_download(file, arrived(file, &bytes), &bytes)
        .with_context(|| format!("the past edition {}", edition.detail_pk))?;
    Ok((announced, Some(bytes)))
}

/// Plans one file's Bronze object. The key names the dataset and the bytes (root ADR-0152:
/// `<dataset>--sha256-<hex>.<ext>`), not the portal's file id, so a file the portal files again under
/// a new id is the same object; the id stays in the ledger row (`provider_file_id`) as provenance.
pub(crate) fn plan(
    file: &ContractFile,
    bytes: Vec<u8>,
    run_id: IngestionRunId,
    at: DateTime<Utc>,
) -> anyhow::Result<PublicDataBulkFilePlan> {
    let leaf = file.dataset_slug.replace('_', "-");
    let format = arrived(file, &bytes);
    let mut plan = plan_public_data_bulk_file(PublicDataBulkFilePlanInput {
        source_slug: &source_slug(PROVIDER, &file.dataset_slug)?,
        ingest_date: at.date_naive(),
        ingestion_run_id: run_id,
        identity: PublicDataBulkFileIdentity {
            operation: file.operation.clone(),
            provider_file_period: None,
            provider_snapshot_date: Some(at.date_naive()),
            provider_file_name: format!("{leaf}.{}", extension(format)),
            provider_file_id: leaf,
            provider_updated_at: None,
        },
        raw_payload: bytes,
        content_type: content_type(format).to_owned(),
    })
    .with_context(|| format!("failed to plan the Bronze object for {}", file.dataset_slug))?;
    plan.object_key = build_bronze_content_object_key(&plan.object_key, &plan.checksum_sha256)
        .with_context(|| format!("failed to content-qualify {}", plan.object_key.as_str()))?;
    Ok(plan)
}

fn content_type(format: FileFormat) -> &'static str {
    match format {
        FileFormat::Zip => "application/zip",
        FileFormat::Csv => "text/csv",
        FileFormat::StandardPages => "application/gzip",
    }
}

fn write_local_copy(output_dir: &Path, plan: &PublicDataBulkFilePlan) -> anyhow::Result<String> {
    let name = plan
        .object_key
        .as_str()
        .rsplit('/')
        .next()
        .context("a Bronze object key has a leaf")?;
    let relative = format!("objects/{name}");
    let path = output_dir.join(&relative);
    std::fs::create_dir_all(output_dir.join("objects"))?;
    std::fs::write(&path, &plan.raw_payload)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(relative)
}

/// Commits one file: source row, run row, write-once object, ledger row. Returns the object key,
/// checksum and the local copy's path relative to `output_dir`.
#[allow(clippy::too_many_arguments)] // the registered-factory commit's seven, plus which file
pub(crate) async fn persist<Uow, Storage>(
    contract: &SourceContract,
    file: &ContractFile,
    output_dir: &Path,
    announced: &Announced,
    bytes: Vec<u8>,
    at: DateTime<Utc>,
    uow: &Uow,
    storage: &Storage,
) -> anyhow::Result<(String, String, String)>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let writer = BronzeObjectStorageWriter::new(storage);
    let source = uow
        .upsert_source_catalog_entry(&source_catalog_entry(contract, file, at)?)
        .await
        .with_context(|| format!("failed to upsert the {} source", file.dataset_slug))?;
    let run = uow
        .create_ingestion_run(&ingestion_run(source.id, file, at))
        .await
        .with_context(|| format!("failed to create the {} run", file.dataset_slug))?;
    let mut plan = plan(file, bytes, run.id, at)?;
    // The local copy first, so the payload moves into the commit instead of being copied (the
    // 상가(상권) zip is about 350 MB).
    let local = write_local_copy(output_dir, &plan)?;
    let record = bronze_object_record(&source, &run, at, &plan, file, announced);
    let outcome = BRONZE_COMMITTER
        .commit(
            &writer,
            uow,
            PlannedBronzeObject {
                object_key: plan.object_key.as_str().to_owned(),
                payload: BronzePayload::InMemory(std::mem::take(&mut plan.raw_payload)),
                content_type: plan.content_type.clone(),
                cache_control: BRONZE_CACHE_CONTROL.to_owned(),
                checksum_sha256: plan.checksum_sha256.clone(),
                record,
            },
        )
        .await
        .with_context(|| format!("failed to commit {}", plan.object_key.as_str()))?;
    ensure!(
        outcome.checksum_sha256 == plan.checksum_sha256,
        "Bronze holds different bytes at {}",
        plan.object_key.as_str()
    );
    uow.complete_ingestion_run(CompleteIngestionRunCommand {
        id: run.id,
        status: IngestionRunStatus::Succeeded,
        finished_at: Utc::now(),
        logical_records_seen: 1,
        objects_written: 1,
        error_message: None,
    })
    .await
    .with_context(|| format!("failed to complete the {} run", file.dataset_slug))?;
    Ok((
        plan.object_key.as_str().to_owned(),
        plan.checksum_sha256.clone(),
        local,
    ))
}

fn bronze_object_record(
    source: &SourceCatalogEntry,
    run: &IngestionRun,
    at: DateTime<Utc>,
    plan: &PublicDataBulkFilePlan,
    file: &ContractFile,
    announced: &Announced,
) -> BronzeObject {
    let file_id = provider_file_id(file, announced);
    BronzeObject {
        id: BronzeObjectId::new(Uuid::new_v4()),
        source_catalog_id: source.id,
        ingestion_run_id: run.id,
        source_record_id: None,
        source_partition_key: Some(plan.source_partition_key.clone()),
        source_identity_key: plan.source_identity_key.clone(),
        dedupe_key: plan.dedupe_key.clone(),
        request_params: plan.request_params.clone(),
        object_key: plan.object_key.clone(),
        checksum_sha256: plan.checksum_sha256.clone(),
        content_type: plan.content_type.clone(),
        size_bytes: plan.size_bytes,
        logical_record_count: None,
        collected_at: at,
        snapshot_period: plan.snapshot_period.clone(),
        snapshot_date: plan.snapshot_date,
        snapshot_granularity: plan.snapshot_granularity,
        snapshot_basis: plan.snapshot_basis,
        // The portal's file id, and the extension of what arrived (the key's).
        provider_file_name: plan
            .object_key
            .as_str()
            .rsplit_once('.')
            .map(|(_, extension)| format!("{file_id}.{extension}")),
        provider_file_id: Some(file_id),
        provider_updated_at: None,
        effective_date: None,
        created_at: at,
    }
}

fn source_catalog_entry(
    contract: &SourceContract,
    file: &ContractFile,
    now: DateTime<Utc>,
) -> anyhow::Result<SourceCatalogEntry> {
    Ok(SourceCatalogEntry {
        id: SourceCatalogId::new(Uuid::new_v4()),
        slug: source_slug(PROVIDER, &file.dataset_slug)?,
        name: file.name_ko.clone(),
        provider: PROVIDER.to_owned(),
        dataset_name: file.dataset_slug.clone(),
        base_url: Some(contract.base_url.clone()),
        auth_kind: SourceAuthKind::NoAuth,
        payload_format: match file.format {
            FileFormat::Zip => SourcePayloadFormat::Zip,
            FileFormat::Csv => SourcePayloadFormat::Csv,
            FileFormat::StandardPages => SourcePayloadFormat::Json,
        },
        license_name: None,
        license_url: None,
        terms_url: None,
        collection_frequency: Some(format!("checked daily, published {}", file.published)),
        is_active: true,
        created_at: now,
        updated_at: now,
        version: 1,
    })
}

fn ingestion_run(
    source_catalog_id: SourceCatalogId,
    file: &ContractFile,
    now: DateTime<Utc>,
) -> IngestionRun {
    IngestionRun {
        id: IngestionRunId::new(Uuid::new_v4()),
        source_catalog_id,
        trigger: IngestionTrigger::Scheduled,
        status: IngestionRunStatus::Running,
        request_params: json!({"operation": file.operation, "objects": 1}),
        started_at: now,
        finished_at: None,
        logical_records_seen: 0,
        objects_written: 0,
        error_message: None,
        created_at: now,
        updated_at: now,
        version: 1,
    }
}

struct Live {
    uow: PgBronzeIngestUnitOfWork,
    storage: Box<dyn ObjectStorageService>,
}

/// Lands one file when it is new; `None` when the landed one is current.
async fn collect_one(
    contract: &SourceContract,
    file: &ContractFile,
    config: &Config,
    live: Option<&Live>,
    requests: &mut usize,
    now: DateTime<Utc>,
) -> anyhow::Result<Option<JsonValue>> {
    let last = last_accepted(&config.state_dir, file)?;
    let (mut entry, announced, openapi) = if file.format == FileFormat::StandardPages {
        let Some((announced, rows, lines)) = fetch_standard(
            contract,
            file,
            &config.base_uri,
            &config.rates,
            requests,
            last.as_deref(),
        )
        .await?
        else {
            return Ok(None);
        };
        let check = openapi_check(
            contract,
            file,
            &config.openapi_base_uri,
            config.service_key.as_deref(),
            &config.rates,
            requests,
            rows,
        )
        .await;
        let entry = land_pass(contract, file, config, live, &announced, &lines, now).await?;
        (entry, announced, Some(check))
    } else {
        let Some((announced, bytes)) = fetch(
            contract,
            file,
            &config.base_uri,
            &config.rates,
            requests,
            last.as_deref(),
        )
        .await?
        else {
            return Ok(None);
        };
        let entry = land(contract, file, config, live, &announced, bytes, now).await?;
        (entry, announced, None)
    };
    if live.is_some() {
        let state = state_path(&config.state_dir, file);
        std::fs::create_dir_all(state.parent().context("a state file has a directory")?)?;
        write_json_file(
            &state,
            &json!({"attach_file_id": announced.attach_file_id, "accepted_at_utc": now.to_rfc3339()}),
        )?;
    }
    entry["openapi_check"] = json!(openapi);
    Ok(Some(entry))
}

/// Lands the earlier editions of a file not yet asked, at most `max_per_run`, oldest first; each
/// one asked is recorded as it goes, so a run that stops keeps what it asked (root ADR-0604). An
/// edition that fails (after its download's own retries) is not recorded and does not stop the
/// editions after it: the run ends failed and names how many, and the next run asks only those again.
#[allow(clippy::too_many_arguments)] // `collect_one`'s six, plus the cap and the manifest it adds to
async fn collect_past(
    contract: &SourceContract,
    file: &ContractFile,
    past: &PastEditionsFile,
    config: &Config,
    live: Option<&Live>,
    requests: &mut usize,
    now: DateTime<Utc>,
    landed: &mut Vec<JsonValue>,
) -> anyhow::Result<()> {
    let http = file_client(contract, file)?;
    let listed = list_past(
        contract,
        &http,
        &config.base_uri,
        file,
        &config.rates,
        requests,
    )
    .await?;
    let mut asked = past_asked(&config.state_dir, file)?;
    let current = last_accepted(&config.state_dir, file)?;
    let mut failed = Vec::new();
    for edition in owed_past(&listed, &asked, past.max_per_run) {
        // Last month's current file comes back in the list under a key of its own: known by its file
        // id, it is not fetched again; under a new id it is, and its bytes name the same object.
        let known = asked
            .values()
            .cloned()
            .chain(current.clone())
            .collect::<BTreeSet<_>>();
        let fetched = fetch_past(
            contract,
            file,
            edition,
            &config.base_uri,
            &config.rates,
            requests,
            &known,
        )
        .await;
        let announced = match fetched {
            Ok((announced, None)) => announced,
            Ok((announced, Some(bytes))) => {
                match land(contract, file, config, live, &announced, bytes, now).await {
                    Ok(mut entry) => {
                        entry["past_edition"] = json!({"detail_pk": edition.detail_pk, "registered": edition.registered});
                        landed.push(entry);
                        announced
                    }
                    Err(error) => {
                        failed.push(past_failure(file, edition, &error));
                        continue;
                    }
                }
            }
            Err(error) => {
                failed.push(past_failure(file, edition, &error));
                continue;
            }
        };
        if live.is_some() {
            asked.insert(edition.detail_pk.clone(), announced.attach_file_id);
            let state = past_path(&config.state_dir, file);
            std::fs::create_dir_all(state.parent().context("a state file has a directory")?)?;
            write_json_file(&state, &json!({"editions": asked}))?;
        }
    }
    if !failed.is_empty() {
        bail!(
            "{} of its earlier editions failed and are asked again next run: {}",
            failed.len(),
            failed.join("; ")
        );
    }
    Ok(())
}

/// One earlier edition that failed, logged as it fails and named in the run's error.
fn past_failure(file: &ContractFile, edition: &PastEdition, error: &anyhow::Error) -> String {
    tracing::error!(dataset = %file.dataset_slug, detail_pk = %edition.detail_pk, error = %format!("{error:#}"),
        "data.go.kr file collection: an earlier edition failed; the next run asks it again");
    format!("{}: {error:#}", edition.detail_pk)
}

/// The objects of one `standard_pages` pass, written through the one Bronze line writer (root
/// ADR-0616 §3-1) under the file's content-qualified key: the same rows again are the same object.
pub(crate) fn pass_objects<'a, Uow, Storage>(
    contract: &SourceContract,
    file: &'a ContractFile,
    announced: &Announced,
    now: DateTime<Utc>,
    output_dir: &'a Path,
    live: Option<(&'a Uow, &'a Storage)>,
) -> anyhow::Result<JsonLinesWriter<'a, Uow, Storage>>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let leaf = file.dataset_slug.replace('_', "-");
    let pass = provider_file_id(file, announced);
    JsonLinesWriter::new(
        LineObjects {
            source: source_catalog_entry(contract, file, now)?,
            operation: &file.operation,
            collected_at: now,
            file_id: Box::new(move |_| leaf.clone()),
            content_qualified: true,
            params: Box::new(move || json!({ "pass": pass })),
        },
        Target::of(live, output_dir),
    )
}

/// Lands one `standard_pages` pass: its answers' lines as one object (a pass is one group, never
/// split), committed when the run writes, else written only.
async fn land_pass(
    contract: &SourceContract,
    file: &ContractFile,
    config: &Config,
    live: Option<&Live>,
    announced: &Announced,
    lines: &[String],
    now: DateTime<Utc>,
) -> anyhow::Result<JsonValue> {
    let mut objects = pass_objects(
        contract,
        file,
        announced,
        now,
        &config.output_dir,
        live.map(|live| (&live.uow, live.storage.as_ref())),
    )?;
    objects.push_group(lines).await?;
    let landed = objects.finish().await?;
    let [object] = landed.as_slice() else {
        bail!(
            "{} landed as {} objects: one pass is one object",
            file.dataset_slug,
            landed.len()
        );
    };
    tracing::info!(
        live_write = config.live_write,
        dataset = %file.dataset_slug,
        attach_file_id = %announced.attach_file_id,
        "data.go.kr file collection landed a new edition"
    );
    Ok(json!({
        "dataset_slug": file.dataset_slug,
        "attach_file_id": announced.attach_file_id,
        "provider_updated_at": announced.updated_at,
        "size_bytes": object.size_bytes,
        "object": {
            "object_key": object.object_key,
            "checksum_sha256": object.checksum_sha256,
            "local_path": object.local_path,
            "written": object.written,
        },
    }))
}

/// Lands one fetched file: committed to Bronze when the run writes, else planned and copied only.
async fn land(
    contract: &SourceContract,
    file: &ContractFile,
    config: &Config,
    live: Option<&Live>,
    announced: &Announced,
    bytes: Vec<u8>,
    now: DateTime<Utc>,
) -> anyhow::Result<JsonValue> {
    let size = bytes.len();
    let object = if let Some(live) = live {
        let (key, checksum, local) = persist(
            contract,
            file,
            &config.output_dir,
            announced,
            bytes,
            now,
            &live.uow,
            live.storage.as_ref(),
        )
        .await?;
        json!({"object_key": key, "checksum_sha256": checksum, "local_path": local, "written": true})
    } else {
        let plan = plan(file, bytes, IngestionRunId::new(Uuid::new_v4()), now)?;
        let local = write_local_copy(&config.output_dir, &plan)?;
        json!({"object_key": plan.object_key.as_str(), "checksum_sha256": plan.checksum_sha256, "local_path": local, "written": false})
    };
    tracing::info!(
        live_write = config.live_write,
        dataset = %file.dataset_slug,
        attach_file_id = %announced.attach_file_id,
        "data.go.kr file collection landed a new edition"
    );
    Ok(json!({
        "dataset_slug": file.dataset_slug,
        "attach_file_id": announced.attach_file_id,
        "provider_updated_at": announced.updated_at,
        "size_bytes": size,
        "object": object,
    }))
}

/// Checks the named files for a new edition and lands each in Bronze.
///
/// # Errors
/// Returns an error when the configuration is invalid, when any file's portal answer is something
/// other than the metadata or the file, a Bronze commit fails, or the manifest or state cannot be
/// written. The other files are still collected first.
pub async fn run() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let config = Config::from_env(&contract)?;
    let files = selected(&contract, &config.datasets)?;
    let now = Utc::now();
    std::fs::create_dir_all(&config.output_dir)
        .with_context(|| format!("failed to create {}", config.output_dir.display()))?;
    std::fs::create_dir_all(&config.state_dir)
        .with_context(|| format!("failed to create {}", config.state_dir.display()))?;
    let live = if config.live_write {
        live_write_target_preflight()
            .context("data.go.kr file collection live-write preflight failed")?;
        let pool = ledger_pool::connect(&required_env_value("DATABASE_URL")?)
            .await
            .context("failed to connect to the database for data.go.kr file collection")?;
        Some(Live {
            uow: PgBronzeIngestUnitOfWork::new(pool),
            storage: live_write_bronze_object_storage_from_env()
                .await
                .context("failed to configure object storage for data.go.kr file collection")?,
        })
    } else {
        None
    };
    let mut requests = 0;
    let mut landed = Vec::new();
    let mut failed = Vec::new();
    for file in files {
        let collected =
            match collect_one(&contract, file, &config, live.as_ref(), &mut requests, now).await {
                Ok(entry) => {
                    landed.extend(entry);
                    match &file.past_editions {
                        Some(past) => {
                            collect_past(
                                &contract,
                                file,
                                past,
                                &config,
                                live.as_ref(),
                                &mut requests,
                                now,
                                &mut landed,
                            )
                            .await
                        }
                        None => Ok(()),
                    }
                }
                Err(error) => Err(error),
            };
        if let Err(error) = collected {
            tracing::error!(dataset = %file.dataset_slug, error = %format!("{error:#}"), "data.go.kr file collection failed");
            failed.push(format!("{}: {error:#}", file.dataset_slug));
        }
    }
    write_json_file(
        &config.output_dir.join("manifest.json"),
        &json!({"schema_version": MANIFEST_SCHEMA, "collected_at_utc": now.to_rfc3339(), "files": landed, "failed": failed, "rates": config.rates.evidence()}),
    )?;
    if !failed.is_empty() {
        bail!(
            "data.go.kr file collection failed for {}",
            failed.join("; ")
        );
    }
    foundation_publisher_core::pipes::outcome(
        if landed.is_empty() {
            "unchanged"
        } else {
            "changed"
        },
        None,
    );
    Ok(())
}

#[cfg(test)]
mod tests;
