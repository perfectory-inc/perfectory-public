#[cfg(test)]
mod tests;

use std::{fs, io::Read as _, path::PathBuf};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use collection_application::{
    plan_public_data_bulk_file_storage_location,
    ports::{BronzeIngestUnitOfWork, CompleteIngestionRunCommand},
    public_data_bulk_file_request_params, BronzeCommitter, PlannedStreamingBronzeObject,
    PublicDataBulkFileIdentity, PublicDataBulkFileStorageLocationInput,
    StreamingBronzeCommitOutcome, StreamingBronzeRecord,
};
use collection_domain::{
    IngestionRun, IngestionRunStatus, IngestionTrigger, SourceAuthKind, SourceCatalogEntry,
    SourcePayloadFormat,
};
use foundation_outbox::{
    object_storage::{ByteStream, ObjectWriteMode, StreamingPutObjectRequest},
    ObjectStorageStreamingService,
};
use foundation_publisher_core::ledger_pool::LedgerDatabase;
use foundation_shared_kernel::settings::{self, non_blank, switch};
use futures_util::StreamExt as _;
use outbound_http_infrastructure::{ProviderRate, SlowDown};
use reqwest::header::{
    ACCEPT_RANGES, CONTENT_RANGE, CONTENT_TYPE, COOKIE, RANGE, REFERER, USER_AGENT,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _};
use uuid::Uuid;

use crate::bronze_object_storage::{
    live_write_bronze_streaming_object_storage_from_env, live_write_target_preflight,
};
use crate::bulk_streaming_bronze::{BronzeStreamingObjectStorageWriter, HashedLocalFile};

const REPORT_SCHEMA_VERSION: &str = "foundation-platform.provider_acquisition_import_validation.v1";
const REPLAY_REPORT_SCHEMA_VERSION: &str =
    "foundation-platform.provider_acquisition_landing_replay.v1";
const REPLAY_REQUEST_SCHEMA_VERSION: &str =
    "foundation-platform.provider_acquisition_replay_request.v1";
const DEFAULT_OUTPUT_PATH: &str = "target/audit/provider-acquisition-import-validation.json";
const LANDING_CACHE_CONTROL: &str = "no-store, max-age=0";
const BRONZE_CACHE_CONTROL: &str = "no-store, max-age=0";
const MIN_DECLARED_SIZE_FOR_RATIO_CHECK_BYTES: u64 = 1_048_576;
const MIN_REPLAY_TO_DECLARED_SIZE_RATIO_DENOMINATOR: u64 = 2;
const BRONZE_COMMITTER: BronzeCommitter = BronzeCommitter::new();
const COMMIT_BRONZE_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_COMMIT_BRONZE";
const SOURCE_SLUG_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_SOURCE_SLUG";
const SOURCE_NAME_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_SOURCE_NAME";
const PROVIDER_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_PROVIDER";
const DATASET_NAME_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_DATASET_NAME";
const BASE_URI_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_BASE_URI";
const TERMS_URL_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_TERMS_URL";
const OPERATION_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_OPERATION";
const PROVIDER_FILE_ID_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_PROVIDER_FILE_ID";
const PROVIDER_FILE_NAME_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_PROVIDER_FILE_NAME";
const PROVIDER_FILE_PERIOD_ENV: &str =
    "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_PROVIDER_FILE_PERIOD";
const PROVIDER_SNAPSHOT_DATE_ENV: &str =
    "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_PROVIDER_SNAPSHOT_DATE";
const PROVIDER_UPDATED_AT_ENV: &str =
    "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_PROVIDER_UPDATED_AT";
const RETIRED_LOCAL_ARTIFACT_PATH_ENV: &str =
    "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_LOCAL_ARTIFACT_PATH";
const DIRECT_TO_BRONZE_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_DIRECT_TO_BRONZE";
const BRONZE_KEY_ENV: &str = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_BRONZE_KEY";

/// The landing or replay a provider acquisition import reads (root ADR-0410 R1).
///
/// Its Bronze commit, the replay's database and its staging directory are [`BronzeCommitSettings`],
/// [`ReplaySettings`] and [`StagingDirSetting`].
#[derive(clap::Args, Clone, Debug)]
pub struct ImportSettings {
    #[arg(long = "provider-acquisition-import-output-path", env = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_IMPORT_OUTPUT_PATH", value_parser = non_blank, default_value = DEFAULT_OUTPUT_PATH)]
    output_path: String,
    #[arg(long = "provider-acquisition-local-artifact-path", env = RETIRED_LOCAL_ARTIFACT_PATH_ENV, value_parser = non_blank, hide = true)]
    retired_local_artifact_path: Option<String>,
    #[arg(long = "provider-acquisition-replay-request-path", env = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_REPLAY_REQUEST_PATH", value_parser = non_blank)]
    replay_request_path: Option<String>,
    #[arg(long = "provider-acquisition-landing-object-key", env = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_LANDING_OBJECT_KEY", value_parser = non_blank)]
    landing_object_key: Option<String>,
    #[arg(long = "provider-acquisition-landing-payload-path", env = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_LANDING_PAYLOAD_PATH", value_parser = non_blank)]
    landing_payload_path: Option<String>,
}

/// The Bronze commit of an import, when `FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_COMMIT_BRONZE` is on.
#[derive(clap::Args, Clone, Debug)]
pub struct BronzeCommitSettings {
    #[arg(long = "provider-acquisition-commit-bronze", env = COMMIT_BRONZE_ENV, value_parser = switch, action = clap::ArgAction::Set, default_value = "false")]
    commit_bronze: bool,
    #[arg(long = "provider-acquisition-source-slug", env = SOURCE_SLUG_ENV, value_parser = non_blank)]
    source_slug: Option<String>,
    #[arg(long = "provider-acquisition-source-name", env = SOURCE_NAME_ENV, value_parser = non_blank)]
    source_name: Option<String>,
    #[arg(long = "provider-acquisition-provider", env = PROVIDER_ENV, value_parser = non_blank)]
    provider: Option<String>,
    #[arg(long = "provider-acquisition-dataset-name", env = DATASET_NAME_ENV, value_parser = non_blank)]
    dataset_name: Option<String>,
    #[arg(long = "provider-acquisition-base-uri", env = BASE_URI_ENV, value_parser = non_blank)]
    base_uri: Option<String>,
    #[arg(long = "provider-acquisition-terms-url", env = TERMS_URL_ENV, value_parser = non_blank)]
    terms_url: Option<String>,
    #[arg(long = "provider-acquisition-operation", env = OPERATION_ENV, value_parser = non_blank)]
    operation: Option<String>,
    #[arg(long = "provider-acquisition-provider-file-id", env = PROVIDER_FILE_ID_ENV, value_parser = non_blank)]
    provider_file_id: Option<String>,
    #[arg(long = "provider-acquisition-provider-file-name", env = PROVIDER_FILE_NAME_ENV, value_parser = non_blank)]
    provider_file_name: Option<String>,
    #[arg(long = "provider-acquisition-provider-file-period", env = PROVIDER_FILE_PERIOD_ENV, value_parser = non_blank)]
    provider_file_period: Option<String>,
    #[arg(long = "provider-acquisition-provider-snapshot-date", env = PROVIDER_SNAPSHOT_DATE_ENV, value_parser = non_blank)]
    provider_snapshot_date: Option<String>,
    #[arg(long = "provider-acquisition-provider-updated-at", env = PROVIDER_UPDATED_AT_ENV, value_parser = non_blank)]
    provider_updated_at: Option<String>,
    #[arg(long = "provider-acquisition-bronze-key", env = BRONZE_KEY_ENV, value_parser = non_blank)]
    bronze_key: Option<String>,
}

impl BronzeCommitSettings {
    /// Each given value under its environment name, for [`ProviderAcquisitionBronzeCommitConfig::from_lookup`].
    fn given(self) -> std::collections::BTreeMap<&'static str, String> {
        [
            (SOURCE_SLUG_ENV, self.source_slug),
            (SOURCE_NAME_ENV, self.source_name),
            (PROVIDER_ENV, self.provider),
            (DATASET_NAME_ENV, self.dataset_name),
            (BASE_URI_ENV, self.base_uri),
            (TERMS_URL_ENV, self.terms_url),
            (OPERATION_ENV, self.operation),
            (PROVIDER_FILE_ID_ENV, self.provider_file_id),
            (PROVIDER_FILE_NAME_ENV, self.provider_file_name),
            (PROVIDER_FILE_PERIOD_ENV, self.provider_file_period),
            (PROVIDER_SNAPSHOT_DATE_ENV, self.provider_snapshot_date),
            (PROVIDER_UPDATED_AT_ENV, self.provider_updated_at),
            (BRONZE_KEY_ENV, self.bronze_key),
        ]
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
    }
}

/// How a replay import lands: straight into Bronze, and the ledger it commits to.
#[derive(clap::Args, Clone, Debug)]
pub struct ReplaySettings {
    #[arg(long = "provider-acquisition-direct-to-bronze", env = DIRECT_TO_BRONZE_ENV, value_parser = switch, action = clap::ArgAction::Set, default_value = "false")]
    direct_to_bronze: bool,
    #[command(flatten)]
    database: LedgerDatabase,
}

/// Where a replay stages the provider's bytes while it hashes them.
#[derive(clap::Args, Clone, Debug)]
pub struct StagingDirSetting {
    #[arg(long = "provider-acquisition-staging-dir", env = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_STAGING_DIR", value_parser = non_blank, default_value = "target/provider-acquisition-staging")]
    staging_dir: String,
}

pub struct LandingPayload {
    pub object_key: String,
    pub bytes: Vec<u8>,
}

#[derive(Serialize)]
struct LandingValidationReport {
    schema_version: &'static str,
    object_key: String,
    size_bytes: usize,
    checksum_sha256: String,
    validation_status: &'static str,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct ProviderAcquisitionReplayRequest {
    pub schema_version: String,
    pub landing_object_key: String,
    pub replay_url: String,
    pub method: String,
    pub request_content_type: String,
    pub post_data: String,
    #[serde(default)]
    pub provider_declared_size_bytes: Option<u64>,
    #[serde(default)]
    pub expected_size_bytes: Option<u64>,
    pub cookie_header: Option<String>,
    pub user_agent: Option<String>,
    pub referer_url: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderAcquisitionBronzeCommitConfig {
    pub source_slug: String,
    pub source_name: String,
    pub provider: String,
    pub dataset_name: String,
    pub base_uri: Option<String>,
    pub terms_url: Option<String>,
    pub operation: String,
    pub provider_file_id: String,
    pub provider_file_name: String,
    pub provider_file_period: Option<String>,
    pub provider_snapshot_date: Option<NaiveDate>,
    pub provider_updated_at: Option<NaiveDate>,
    /// `FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_BRONZE_KEY=content_addressed`: the key names the
    /// staged bytes' SHA-256 (root ADR-0152, ADR-0170), as the daily sweep's VWorld lane keys what it
    /// lands (ADR-0168). VWorld reuses a file number across releases, so a provider-file key could
    /// not take the next release of the same file. Unset or `provider_file_id`: the plain key.
    pub content_addressed: bool,
}

impl ProviderAcquisitionBronzeCommitConfig {
    fn from_env() -> Result<Option<Self>> {
        let given: BronzeCommitSettings = settings::load()?;
        let enabled = given.commit_bronze;
        let values = given.given();
        Self::from_lookup(enabled, &|name| Ok(values.get(name).cloned()))
    }

    pub fn from_lookup<F>(enabled: bool, lookup: &F) -> Result<Option<Self>>
    where
        F: Fn(&str) -> Result<Option<String>>,
    {
        if !enabled {
            return Ok(None);
        }

        Ok(Some(Self {
            source_slug: required_lookup(lookup, SOURCE_SLUG_ENV)?,
            source_name: required_lookup(lookup, SOURCE_NAME_ENV)?,
            provider: required_lookup(lookup, PROVIDER_ENV)?,
            dataset_name: required_lookup(lookup, DATASET_NAME_ENV)?,
            base_uri: optional_lookup(lookup, BASE_URI_ENV)?,
            terms_url: optional_lookup(lookup, TERMS_URL_ENV)?,
            operation: required_lookup(lookup, OPERATION_ENV)?,
            provider_file_id: required_lookup(lookup, PROVIDER_FILE_ID_ENV)?,
            provider_file_name: required_lookup(lookup, PROVIDER_FILE_NAME_ENV)?,
            provider_file_period: optional_lookup(lookup, PROVIDER_FILE_PERIOD_ENV)?,
            provider_snapshot_date: optional_date_lookup(lookup, PROVIDER_SNAPSHOT_DATE_ENV)?,
            provider_updated_at: optional_date_lookup(lookup, PROVIDER_UPDATED_AT_ENV)?,
            content_addressed: parse_bronze_key(optional_lookup(lookup, BRONZE_KEY_ENV)?)?,
        }))
    }

    fn identity(&self) -> PublicDataBulkFileIdentity {
        PublicDataBulkFileIdentity {
            operation: self.operation.clone(),
            provider_file_period: self.provider_file_period.clone(),
            provider_snapshot_date: self.provider_snapshot_date,
            provider_file_id: self.provider_file_id.clone(),
            provider_file_name: self.provider_file_name.clone(),
            provider_updated_at: self.provider_updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LandingReplayReport {
    schema_version: &'static str,
    pub object_key: String,
    pub size_bytes: u64,
    pub checksum_sha256: String,
    pub provider_declared_size_bytes: Option<u64>,
    replay_status: u16,
    replay_content_type: String,
    pub validation_status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bronze_object_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bronze_checksum_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bronze_size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bronze_object_id: Option<String>,
}

enum ProviderAcquisitionImportConfig {
    PayloadValidation {
        object_key: String,
        payload_path: PathBuf,
        output_path: PathBuf,
    },
    ReplayToLanding {
        replay_request_path: PathBuf,
        output_path: PathBuf,
    },
}

impl ProviderAcquisitionImportConfig {
    fn from_env() -> Result<Self> {
        let given: ImportSettings = settings::load()?;
        let output_path = PathBuf::from(given.output_path);
        if given.retired_local_artifact_path.is_some() {
            return Err(anyhow!(
                "{RETIRED_LOCAL_ARTIFACT_PATH_ENV} is retired; use FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_REPLAY_REQUEST_PATH"
            ));
        }
        if let Some(replay_request_path) = given.replay_request_path {
            return Ok(Self::ReplayToLanding {
                replay_request_path: PathBuf::from(replay_request_path),
                output_path,
            });
        }

        let object_key = given
            .landing_object_key
            .context("FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_LANDING_OBJECT_KEY is required")?;
        let payload_path = PathBuf::from(given.landing_payload_path.context(
            "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_LANDING_PAYLOAD_PATH is required",
        )?);

        Ok(Self::PayloadValidation {
            object_key,
            payload_path,
            output_path,
        })
    }
}

pub fn validate_landing_payload(payload: &LandingPayload) -> Result<()> {
    if !payload.object_key.starts_with("landing/") {
        return Err(anyhow!("landing object key must start with landing/"));
    }
    if payload.bytes.is_empty() {
        return Err(anyhow!("landing payload is empty"));
    }

    let leading = String::from_utf8_lossy(&payload.bytes[..payload.bytes.len().min(64)]);
    let leading = leading.trim_start().to_ascii_lowercase();
    if leading.starts_with("<html") || leading.starts_with("<!doctype") {
        return Err(anyhow!(
            "landing payload looks like provider HTML, not raw data"
        ));
    }

    if payload.object_key.to_ascii_lowercase().ends_with(".zip")
        && !payload.bytes.starts_with(&[0x50, 0x4b])
    {
        return Err(anyhow!("zip landing payload must start with PK signature"));
    }

    Ok(())
}

pub async fn run() -> Result<()> {
    let config = ProviderAcquisitionImportConfig::from_env()?;
    match config {
        ProviderAcquisitionImportConfig::PayloadValidation {
            object_key,
            payload_path,
            output_path,
        } => run_payload_validation(object_key, payload_path, output_path),
        ProviderAcquisitionImportConfig::ReplayToLanding {
            replay_request_path,
            output_path,
        } => run_replay_to_landing(replay_request_path, output_path).await,
    }
}

fn run_payload_validation(
    object_key: String,
    payload_path: PathBuf,
    output_path: PathBuf,
) -> Result<()> {
    let bytes = fs::read(&payload_path).with_context(|| {
        format!(
            "failed to read provider acquisition landing payload {}",
            payload_path.display()
        )
    })?;
    let payload = LandingPayload { object_key, bytes };
    validate_landing_payload(&payload)?;

    let report = LandingValidationReport {
        schema_version: REPORT_SCHEMA_VERSION,
        object_key: payload.object_key,
        size_bytes: payload.bytes.len(),
        checksum_sha256: sha256_hex(&payload.bytes),
        validation_status: "validated",
    };
    write_report(&output_path, &report)?;

    tracing::info!(
        output_path = %output_path.display(),
        size_bytes = report.size_bytes,
        checksum_sha256 = %report.checksum_sha256,
        "provider acquisition landing payload validated"
    );

    Ok(())
}

async fn run_replay_to_landing(replay_request_path: PathBuf, output_path: PathBuf) -> Result<()> {
    let request: ProviderAcquisitionReplayRequest =
        serde_json::from_slice(&fs::read(&replay_request_path).with_context(|| {
            format!(
                "failed to read provider acquisition replay request {}",
                replay_request_path.display()
            )
        })?)
        .with_context(|| {
            format!(
                "failed to parse provider acquisition replay request {}",
                replay_request_path.display()
            )
        })?;
    live_write_target_preflight()?;
    let bronze_config = ProviderAcquisitionBronzeCommitConfig::from_env()?;
    let replay: ReplaySettings = settings::load()?;
    let bronze_uow = if bronze_config.is_some() {
        let database_url = replay.database.url().context(
            "DATABASE_URL is required when FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_COMMIT_BRONZE=1",
        )?;
        // The RAON lane's import, one step at a time (root ADR-0630 §5: a lane's run holds the connections it uses).
        let pool = foundation_publisher_core::ledger_pool::connect(database_url)
            .await
            .context("failed to connect to DATABASE_URL for provider acquisition Bronze commit")?;
        Some(collection_infrastructure::PgBronzeIngestUnitOfWork::new(
            pool,
        ))
    } else {
        None
    };
    let storage = live_write_bronze_streaming_object_storage_from_env()
        .await
        .context("failed to create provider acquisition landing object storage")?;
    if replay.direct_to_bronze {
        let config = bronze_config.as_ref().context(
            "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_COMMIT_BRONZE=1 is required for direct-to-Bronze replay import",
        )?;
        let uow = bronze_uow
            .as_ref()
            .context("DATABASE_URL is required for direct-to-Bronze replay import")?;
        let report = stream_replay_request_directly_to_bronze(
            storage.as_ref(),
            uow,
            config,
            &request,
            &reqwest::Client::new(),
        )
        .await?;
        write_report(&output_path, &report)?;
        tracing::info!(
            output_path = %output_path.display(),
            size_bytes = report.size_bytes,
            checksum_sha256 = %report.checksum_sha256,
            "provider acquisition replay committed directly to Bronze"
        );
        return Ok(());
    }
    let mut staged_report =
        fetch_stage_and_put_replay_to_landing(storage.as_ref(), &request, &reqwest::Client::new())
            .await?;
    let bronze_result =
        if let (Some(config), Some(uow)) = (bronze_config.as_ref(), bronze_uow.as_ref()) {
            let staged = staged_report
                .staged
                .as_ref()
                .context("provider acquisition Bronze commit requires the staged replay file")?;
            Some(
                commit_staged_replay_to_bronze(
                    storage.as_ref(),
                    uow,
                    config,
                    staged,
                    &staged_report.replay_content_type,
                    Utc::now(),
                )
                .await,
            )
        } else {
            None
        };
    cleanup_staged_replay(staged_report.staged.as_ref()).await;
    if let Some(result) = bronze_result {
        let outcome = result?;
        staged_report.public.bronze_object_key = Some(outcome.object_key);
        staged_report.public.bronze_checksum_sha256 = Some(outcome.checksum_sha256);
        staged_report.public.bronze_size_bytes = Some(outcome.size_bytes);
        staged_report.public.bronze_object_id = Some(outcome.bronze_object_id.to_string());
        staged_report.public.validation_status = "landed_and_committed";
    }
    let report = staged_report.public;
    write_report(&output_path, &report)?;

    tracing::info!(
        output_path = %output_path.display(),
        size_bytes = report.size_bytes,
        checksum_sha256 = %report.checksum_sha256,
        "provider acquisition replay streamed to landing storage"
    );

    Ok(())
}

#[cfg(test)]
pub async fn stream_replay_request_to_landing<Storage>(
    storage: &Storage,
    request: &ProviderAcquisitionReplayRequest,
    client: &reqwest::Client,
) -> Result<LandingReplayReport>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let staged_report = fetch_stage_and_put_replay_to_landing(storage, request, client).await?;
    cleanup_staged_replay(staged_report.staged.as_ref()).await;
    Ok(staged_report.public)
}

pub async fn stream_replay_request_directly_to_bronze<Storage, Uow>(
    storage: &Storage,
    uow: &Uow,
    config: &ProviderAcquisitionBronzeCommitConfig,
    request: &ProviderAcquisitionReplayRequest,
    client: &reqwest::Client,
) -> Result<LandingReplayReport>
where
    Storage: ObjectStorageStreamingService + ?Sized,
    Uow: BronzeIngestUnitOfWork + ?Sized,
{
    let mut staged_report = fetch_and_stage_replay_response(request, client).await?;
    let staged = staged_report
        .staged
        .as_ref()
        .context("provider acquisition direct Bronze commit requires the staged replay file")?;
    let bronze_result = commit_staged_replay_to_bronze(
        storage,
        uow,
        config,
        staged,
        &staged_report.replay_content_type,
        Utc::now(),
    )
    .await;
    cleanup_staged_replay(staged_report.staged.as_ref()).await;
    let outcome = bronze_result?;
    staged_report.public.object_key = outcome.object_key.clone();
    staged_report.public.bronze_object_key = Some(outcome.object_key);
    staged_report.public.bronze_checksum_sha256 = Some(outcome.checksum_sha256);
    staged_report.public.bronze_size_bytes = Some(outcome.size_bytes);
    staged_report.public.bronze_object_id = Some(outcome.bronze_object_id.to_string());
    staged_report.public.validation_status = "committed_without_landing";
    Ok(staged_report.public)
}

async fn fetch_stage_and_put_replay_to_landing<Storage>(
    storage: &Storage,
    request: &ProviderAcquisitionReplayRequest,
    client: &reqwest::Client,
) -> Result<StagedLandingReplayReport>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let staged_report = fetch_and_stage_replay_response(request, client).await?;
    let staged = staged_report
        .staged
        .as_ref()
        .context("provider acquisition landing write requires the staged replay file")?;
    let byte_stream = ByteStream::read_from()
        .path(staged.path.clone())
        .build()
        .await
        .with_context(|| {
            format!(
                "failed to open provider acquisition staging file {}",
                staged.path.display()
            )
        })?;

    storage
        .put_streaming_object(StreamingPutObjectRequest {
            key: request.landing_object_key.clone(),
            content_type: staged_report.replay_content_type.clone(),
            cache_control: LANDING_CACHE_CONTROL.to_owned(),
            size_bytes: staged.size_bytes,
            body: byte_stream,
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: None,
        })
        .await
        .with_context(|| {
            format!(
                "failed to stream provider acquisition replay to {}",
                request.landing_object_key
            )
        })?;

    Ok(staged_report)
}

/// How many times one replay is asked for before it fails: the first request and up to three
/// more after the provider closed the body early (root ADR-0562). 2026-11-12 08:24..08:32Z four of
/// eight RAON files, 경기·경북 용도지역지구 among them, ended `end of file before message length
/// reached` after 2 s to 6 min, while the same session's other four landed in 1.5 to 2.5 min.
///
/// An attempt that resumed the staged body and added bytes to it does not count: a provider that
/// serves ranges and closes long bodies every few minutes is followed to the end, as aria2 and rclone
/// reset their retry count on progress. 2026-11-18 05:07..05:24Z the 국토계획/관리지역 file
/// ended early four times in 17 minutes and the sweep failed it again, the third run in a row.
/// [`REPLAY_MAX_REQUESTS`] bounds the requests whatever the progress.
const REPLAY_ATTEMPTS: u32 = 4;
/// Every request one replay may make, resumed ones included.
const REPLAY_MAX_REQUESTS: u32 = 32;
/// How many staged bytes a resumed request asks for again: the provider's range must give the same bytes there, or it
/// is not the staged body and the replay starts again from the first byte. Without the check two RAON files resumed
/// into ZIPs whose entries did not read (2026-11-29 `Invalid local file header`, 2026-12-02 `Invalid Central Directory
/// header`, each after 3-5 resumed requests), and the run failed them after the whole download (W123h).
const RESUME_OVERLAP_BYTES: u64 = 64 * 1024;

async fn fetch_and_stage_replay_response(
    request: &ProviderAcquisitionReplayRequest,
    client: &reqwest::Client,
) -> Result<StagedLandingReplayReport> {
    validate_replay_request(request)?;
    // A body that ended early without progress is a lost connection: it slows the next request down
    // through the shared adaptive rate (root ADR-0629), never a fixed pause.
    let rate = ProviderRate::new("provider acquisition replay");
    let mut stage: Option<ReplayStage> = None;
    // Attempts that ended early without adding to a resumed body, and every request made.
    let mut attempt = 1_u32;
    let mut requests = 1_u32;
    let (replay_status, replay_content_type) = loop {
        let resume_from = stage
            .as_ref()
            .filter(|stage| stage.accepts_ranges && stage.size_bytes > 0)
            .map(|stage| stage.size_bytes);
        // The staged file a resumed request appends to; a body asked again from the first byte is
        // a new file.
        let resumed = resume_from
            .and(stage.as_ref())
            .map(|stage| (stage.path.clone(), stage.size_bytes));
        rate.acquire().await;
        match fetch_replay_into_stage(request, client, &mut stage, resume_from).await {
            Ok(done) => {
                rate.answered();
                break done;
            }
            Err(ReplayFetchError::Interrupted(error))
                if attempt < REPLAY_ATTEMPTS && requests < REPLAY_MAX_REQUESTS =>
            {
                let progressed = resumed.is_some_and(|(path, before)| {
                    stage
                        .as_ref()
                        .is_some_and(|stage| stage.path == path && stage.size_bytes > before)
                });
                tracing::warn!(
                    object_key = %request.landing_object_key,
                    attempt,
                    requests,
                    resumed_from = resume_from.unwrap_or(0),
                    progressed,
                    received_bytes = stage.as_ref().map_or(0, |stage| stage.size_bytes),
                    accepts_ranges = stage.as_ref().is_some_and(|stage| stage.accepts_ranges),
                    error = %format!("{error:#}"),
                    "provider acquisition replay body ended early; asking again"
                );
                if !progressed {
                    rate.throttled(SlowDown::ConnectionLost, None);
                    attempt += 1;
                }
                requests += 1;
            }
            Err(failure) => {
                if let Some(stage) = stage.take() {
                    stage.discard().await;
                }
                return Err(match failure {
                    ReplayFetchError::Interrupted(error) => error.context(format!(
                        "provider acquisition replay for {} ended early on all {attempt} attempts \
                         ({requests} requests)",
                        request.landing_object_key
                    )),
                    ReplayFetchError::Fatal(error) => error,
                });
            }
        }
    };
    let stage = stage.ok_or_else(|| {
        anyhow!(
            "provider acquisition replay for {} returned an empty body",
            request.landing_object_key
        )
    })?;
    let staged = stage.finish(request).await?;
    if let Err(error) = validate_staged_replay_payload(request, &replay_content_type, &staged).await
    {
        cleanup_staged_replay(Some(&staged)).await;
        return Err(error);
    }
    if let Err(error) = validate_staged_replay_size(request, &staged) {
        cleanup_staged_replay(Some(&staged)).await;
        return Err(error);
    }

    Ok(StagedLandingReplayReport {
        public: LandingReplayReport {
            schema_version: REPLAY_REPORT_SCHEMA_VERSION,
            object_key: request.landing_object_key.clone(),
            size_bytes: staged.size_bytes,
            checksum_sha256: staged.checksum_sha256.clone(),
            provider_declared_size_bytes: request.provider_size_hint(),
            replay_status,
            replay_content_type: replay_content_type.clone(),
            validation_status: "landed",
            bronze_object_key: None,
            bronze_checksum_sha256: None,
            bronze_size_bytes: None,
            bronze_object_id: None,
        },
        replay_content_type,
        staged: Some(staged),
    })
}

enum ReplayFetchError {
    /// The provider closed the connection or the body before its declared length: ask again.
    Interrupted(anyhow::Error),
    /// A refusal, an HTML page or a local write failure: asking again would not change it.
    Fatal(anyhow::Error),
}

/// One request of a replay into `stage`: from the first byte, or from `resume_from` with an HTTP
/// range when the provider said it serves them. A 206 whose range starts there is appended; any
/// other success starts the staged file over, so the bytes are always one body in order (curl
/// `--continue-at -`, aria2 and rclone resume the same way). Returns the status and content type
/// of the response that finished the body.
async fn fetch_replay_into_stage(
    request: &ProviderAcquisitionReplayRequest,
    client: &reqwest::Client,
    stage: &mut Option<ReplayStage>,
    resume_from: Option<u64>,
) -> std::result::Result<(u16, String), ReplayFetchError> {
    use ReplayFetchError::{Fatal, Interrupted};

    let mut replay = if request.method.eq_ignore_ascii_case("GET") {
        client.get(&request.replay_url)
    } else {
        client
            .post(&request.replay_url)
            .header(CONTENT_TYPE, request.request_content_type.clone())
            .body(request.post_data.clone())
    };
    if let Some(cookie_header) = request.cookie_header.as_deref() {
        replay = replay.header(COOKIE, cookie_header);
    }
    if let Some(user_agent) = request.user_agent.as_deref() {
        replay = replay.header(USER_AGENT, user_agent);
    }
    if let Some(referer_url) = request.referer_url.as_deref() {
        replay = replay.header(REFERER, referer_url);
    }
    // A resumed request starts a little before the staged end, to check the range continues this body.
    let overlap = resume_from.map_or(0, |offset| offset.min(RESUME_OVERLAP_BYTES));
    let ask_from = resume_from.map(|offset| offset - overlap);
    if let Some(offset) = ask_from {
        replay = replay.header(RANGE, format!("bytes={offset}-"));
    }

    let response = replay
        .send()
        .await
        .context("provider acquisition replay request failed")
        .map_err(Interrupted)?;
    let status = response.status();
    let replay_status = status.as_u16();
    if !status.is_success() {
        return Err(Fatal(anyhow!(
            "provider acquisition replay returned non-success status {replay_status}"
        )));
    }
    let header = |name| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let replay_content_type =
        header(CONTENT_TYPE).unwrap_or_else(|| "application/octet-stream".to_owned());
    let continues = ask_from.is_some_and(|offset| {
        status == reqwest::StatusCode::PARTIAL_CONTENT
            && header(CONTENT_RANGE)
                .is_some_and(|value| value.starts_with(&format!("bytes {offset}-")))
    });
    let accepts_ranges =
        continues || header(ACCEPT_RANGES).is_some_and(|value| value.eq_ignore_ascii_case("bytes"));
    if !continues {
        if let Some(old) = stage.take() {
            old.discard().await;
        }
    }
    let mut staged_tail = Vec::new();
    if continues {
        if let Some(current) = stage.as_mut() {
            staged_tail = current.tail(overlap).await.map_err(Fatal)?;
        }
    }
    let mut checked = 0_usize;
    let mut body = response.bytes_stream();
    while let Some(chunk) = body.next().await {
        let mut chunk = chunk
            .context("failed to read provider acquisition replay chunk")
            .map_err(Interrupted)?;
        if checked < staged_tail.len() {
            let take = (staged_tail.len() - checked).min(chunk.len());
            if chunk[..take] != staged_tail[checked..checked + take] {
                if let Some(old) = stage.take() {
                    old.discard().await;
                }
                return Err(Interrupted(anyhow!(
                    "the provider's range from byte {} is not the staged body; asking again from the first byte",
                    ask_from.unwrap_or(0)
                )));
            }
            checked += take;
            chunk = chunk.slice(take..);
        }
        if chunk.is_empty() {
            continue;
        }
        let current = match stage {
            Some(current) => current,
            None => {
                validate_first_replay_chunk(request, &replay_content_type, &chunk)
                    .map_err(Fatal)?;
                stage.insert(ReplayStage::create().await.map_err(Fatal)?)
            }
        };
        current.accepts_ranges = accepts_ranges;
        current.append(&chunk).await.map_err(Fatal)?;
    }
    if stage.is_none() {
        return Err(Fatal(anyhow!(
            "provider acquisition replay for {} returned an empty body",
            request.landing_object_key
        )));
    }
    Ok((replay_status, replay_content_type))
}

async fn cleanup_staged_replay(staged: Option<&StagedReplayObject>) {
    if let Some(staged) = staged {
        if let Err(cleanup_error) = tokio::fs::remove_file(&staged.path).await {
            tracing::warn!(
                path = %staged.path.display(),
                error = %cleanup_error,
                "failed to remove provider acquisition staging file"
            );
        }
    }
}

struct StagedLandingReplayReport {
    public: LandingReplayReport,
    replay_content_type: String,
    staged: Option<StagedReplayObject>,
}

pub async fn commit_staged_replay_to_bronze<Storage, Uow>(
    storage: &Storage,
    uow: &Uow,
    config: &ProviderAcquisitionBronzeCommitConfig,
    staged: &StagedReplayObject,
    content_type: &str,
    started_at: DateTime<Utc>,
) -> Result<StreamingBronzeCommitOutcome>
where
    Storage: ObjectStorageStreamingService + ?Sized,
    Uow: BronzeIngestUnitOfWork + ?Sized,
{
    let source = uow
        .upsert_source_catalog_entry(&source_catalog_entry(config, content_type, started_at))
        .await
        .context("failed to upsert provider acquisition source catalog entry")?;
    let run_id = foundation_shared_kernel::ids::IngestionRunId::new(Uuid::new_v4());
    let identity = config.identity();
    let location =
        plan_public_data_bulk_file_storage_location(&PublicDataBulkFileStorageLocationInput {
            source_slug: &config.source_slug,
            ingest_date: started_at.date_naive(),
            ingestion_run_id: run_id,
            identity: identity.clone(),
        })
        .context("failed to plan provider acquisition Bronze object location")?;
    let (object_key, writer) = if config.content_addressed {
        staged_content_addressed_payload(storage, &location.object_key, staged, content_type)
            .await?
    } else {
        (
            location.object_key.clone(),
            BronzeStreamingObjectStorageWriter::hashed_file(
                storage,
                content_type.to_owned(),
                staged.hashed_file(),
            ),
        )
    };
    let run = uow
        .create_ingestion_run(&ingestion_run(
            source.id,
            run_id,
            started_at,
            initial_bronze_request_params(config, &identity, object_key.as_str()),
        ))
        .await
        .context("failed to create provider acquisition ingestion run")?;

    let planned = PlannedStreamingBronzeObject {
        cache_control: BRONZE_CACHE_CONTROL.to_owned(),
        expected_size_bytes: staged.size_bytes,
        record: StreamingBronzeRecord {
            object_key,
            content_type: content_type.to_owned(),
            source_catalog_id: source.id,
            ingestion_run_id: run.id,
            source_partition_key: location.source_partition_key.clone(),
            source_identity_key: location.source_identity_key.clone(),
            dedupe_key_prefix: format!("{}:{}", config.source_slug, location.source_identity_key),
            request_params: public_data_bulk_file_request_params(&identity),
            snapshot_period: location.snapshot_period,
            snapshot_date: location.snapshot_date,
            snapshot_granularity: location.snapshot_granularity,
            snapshot_basis: location.snapshot_basis,
            provider_file_id: Some(identity.provider_file_id),
            provider_file_name: Some(identity.provider_file_name),
            provider_updated_at: identity.provider_updated_at,
            collected_at: started_at,
        },
    };

    let outcome = match BRONZE_COMMITTER
        .commit_streaming_bulk(&writer, uow, planned)
        .await
        .context("failed to commit provider acquisition replay to Bronze")
    {
        Ok(outcome) => outcome,
        Err(error) => return Err(mark_run_failed_after_error(uow, run.id, 0, error).await),
    };

    uow.complete_ingestion_run(CompleteIngestionRunCommand {
        id: run.id,
        status: IngestionRunStatus::Succeeded,
        finished_at: Utc::now(),
        logical_records_seen: 0,
        objects_written: 1,
        error_message: None,
    })
    .await
    .context("failed to complete provider acquisition ingestion run")?;

    Ok(outcome)
}

/// The content-addressed key of the staged bytes and the write port for it (root ADR-0152,
/// ADR-0170), as the VWorld ingest's spool does (ADR-0168): absent, the staged file is uploaded;
/// present with the same checksum and size, nothing is written and the committer reconciles the
/// ledger (a rerun of the same release); present with other bytes, the file is refused, since a key
/// that names one checksum cannot hold another.
async fn staged_content_addressed_payload<'a, Storage>(
    storage: &'a Storage,
    base_key: &foundation_shared_kernel::ObjectKey,
    staged: &StagedReplayObject,
    content_type: &str,
) -> Result<(
    foundation_shared_kernel::ObjectKey,
    BronzeStreamingObjectStorageWriter<'a, Storage>,
)>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let object_key =
        collection_domain::build_bronze_content_object_key(base_key, &staged.checksum_sha256)
            .context("failed to name the content-addressed Bronze key")?;
    let held = storage
        .read_object_sha256_and_size_by_rehash(object_key.as_str())
        .await
        .with_context(|| format!("failed to read back {}", object_key.as_str()))?;
    let writer = match held {
        None => BronzeStreamingObjectStorageWriter::hashed_file(
            storage,
            content_type.to_owned(),
            staged.hashed_file(),
        ),
        Some(held)
            if held.checksum_sha256 == staged.checksum_sha256
                && held.size_bytes == staged.size_bytes =>
        {
            BronzeStreamingObjectStorageWriter::already_present(storage, content_type.to_owned())
        }
        Some(held) => {
            return Err(anyhow!(
                "{} holds sha256 {} ({} bytes), not the {} staged bytes it names",
                object_key.as_str(),
                held.checksum_sha256,
                held.size_bytes,
                staged.size_bytes
            ))
        }
    };
    Ok((object_key, writer))
}

fn source_catalog_entry(
    config: &ProviderAcquisitionBronzeCommitConfig,
    content_type: &str,
    now: DateTime<Utc>,
) -> SourceCatalogEntry {
    SourceCatalogEntry {
        id: foundation_shared_kernel::ids::SourceCatalogId::new(Uuid::new_v4()),
        slug: config.source_slug.clone(),
        name: config.source_name.clone(),
        provider: config.provider.clone(),
        dataset_name: config.dataset_name.clone(),
        base_url: config.base_uri.clone(),
        auth_kind: SourceAuthKind::Manual,
        payload_format: payload_format_from_replay(content_type, &config.provider_file_name),
        license_name: None,
        license_url: None,
        terms_url: config.terms_url.clone(),
        collection_frequency: None,
        is_active: true,
        created_at: now,
        updated_at: now,
        version: 1,
    }
}

const fn ingestion_run(
    source_catalog_id: foundation_shared_kernel::ids::SourceCatalogId,
    run_id: foundation_shared_kernel::ids::IngestionRunId,
    now: DateTime<Utc>,
    request_params: JsonValue,
) -> IngestionRun {
    IngestionRun {
        id: run_id,
        source_catalog_id,
        trigger: IngestionTrigger::Manual,
        status: IngestionRunStatus::Running,
        request_params,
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

fn initial_bronze_request_params(
    config: &ProviderAcquisitionBronzeCommitConfig,
    identity: &PublicDataBulkFileIdentity,
    object_key: &str,
) -> JsonValue {
    json!({
        "sourceAcquisitionLane": "provider_acquisition_replay",
        "operation": identity.operation,
        "providerFileId": identity.provider_file_id,
        "providerFileName": identity.provider_file_name,
        "sourceSlug": config.source_slug,
        "objectKey": object_key,
    })
}

async fn mark_run_failed_after_error<Uow>(
    uow: &Uow,
    run_id: foundation_shared_kernel::ids::IngestionRunId,
    objects_written: u64,
    error: anyhow::Error,
) -> anyhow::Error
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
{
    let failure_message = truncate_failure_message(&format!("{error:#}"));
    let failure_result = uow
        .complete_ingestion_run(CompleteIngestionRunCommand {
            id: run_id,
            status: IngestionRunStatus::Failed,
            finished_at: Utc::now(),
            logical_records_seen: 0,
            objects_written,
            error_message: Some(failure_message),
        })
        .await;
    match failure_result {
        Ok(_) => error,
        Err(failure_error) => error.context(format!(
            "also failed to mark provider acquisition ingestion run {run_id} as failed: {failure_error}"
        )),
    }
}

fn truncate_failure_message(message: &str) -> String {
    const LIMIT: usize = 1_000;
    if message.len() <= LIMIT {
        return message.to_owned();
    }
    format!("{}...", &message[..LIMIT])
}

fn payload_format_from_replay(content_type: &str, provider_file_name: &str) -> SourcePayloadFormat {
    let normalized = content_type.to_ascii_lowercase();
    let normalized_name = provider_file_name.to_ascii_lowercase();
    if normalized.contains("zip") || normalized_name.ends_with(".zip") {
        SourcePayloadFormat::Zip
    } else if normalized.contains("json") {
        SourcePayloadFormat::Json
    } else if normalized.contains("xml") {
        SourcePayloadFormat::Xml
    } else if normalized.contains("csv") {
        SourcePayloadFormat::Csv
    } else {
        SourcePayloadFormat::Binary
    }
}

fn required_lookup<F>(lookup: &F, name: &'static str) -> Result<String>
where
    F: Fn(&str) -> Result<Option<String>>,
{
    optional_lookup(lookup, name)?.with_context(|| format!("{name} is required"))
}

fn optional_lookup<F>(lookup: &F, name: &'static str) -> Result<Option<String>>
where
    F: Fn(&str) -> Result<Option<String>>,
{
    lookup(name).with_context(|| format!("failed to read {name}"))
}

fn optional_date_lookup<F>(lookup: &F, name: &'static str) -> Result<Option<NaiveDate>>
where
    F: Fn(&str) -> Result<Option<String>>,
{
    optional_lookup(lookup, name)?
        .map(|value| {
            NaiveDate::parse_from_str(&value, "%Y-%m-%d")
                .with_context(|| format!("{name} must use YYYY-MM-DD"))
        })
        .transpose()
}

/// Whether `FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_BRONZE_KEY` asks for a content-addressed key.
fn parse_bronze_key(raw: Option<String>) -> Result<bool> {
    match raw.as_deref().map(str::trim) {
        None | Some("" | "provider_file_id") => Ok(false),
        Some("content_addressed") => Ok(true),
        Some(other) => Err(anyhow!(
            "{BRONZE_KEY_ENV} must be provider_file_id or content_addressed, not {other:?}"
        )),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
            use std::fmt::Write as _;

            let _ = write!(&mut hex, "{byte:02x}");
            hex
        })
}

fn validate_replay_request(request: &ProviderAcquisitionReplayRequest) -> Result<()> {
    if request.schema_version != REPLAY_REQUEST_SCHEMA_VERSION {
        return Err(anyhow!(
            "provider acquisition replay request schema_version must be {REPLAY_REQUEST_SCHEMA_VERSION}"
        ));
    }
    if !request.landing_object_key.starts_with("landing/") {
        return Err(anyhow!("landing object key must start with landing/"));
    }
    let method = request.method.to_ascii_uppercase();
    if method != "POST" && method != "GET" {
        return Err(anyhow!(
            "provider acquisition replay method must be GET or POST"
        ));
    }
    if request.replay_url.trim().is_empty() {
        return Err(anyhow!("provider acquisition replay_url must not be empty"));
    }
    if method == "POST" {
        if !request
            .request_content_type
            .to_ascii_lowercase()
            .contains("application/x-www-form-urlencoded")
        {
            return Err(anyhow!(
                "provider acquisition replay request_content_type must be application/x-www-form-urlencoded for POST"
            ));
        }
        if request.post_data.trim().is_empty() {
            return Err(anyhow!(
                "provider acquisition replay post_data must not be empty for POST"
            ));
        }
    }
    if request
        .provider_size_hint()
        .is_some_and(|size_bytes| size_bytes == 0)
    {
        return Err(anyhow!(
            "provider acquisition replay provider_declared_size_bytes must be positive when present"
        ));
    }
    Ok(())
}

fn validate_first_replay_chunk(
    request: &ProviderAcquisitionReplayRequest,
    content_type: &str,
    first_chunk: &[u8],
) -> Result<()> {
    if is_html_payload(content_type, first_chunk) {
        return Err(anyhow!(
            "provider acquisition replay for {} returned provider HTML, not raw data",
            request.landing_object_key
        ));
    }
    if request
        .landing_object_key
        .to_ascii_lowercase()
        .ends_with(".zip")
        && !first_chunk.starts_with(&[0x50, 0x4b])
    {
        return Err(anyhow!(
            "zip landing replay for {} must start with PK signature",
            request.landing_object_key
        ));
    }
    Ok(())
}

fn validate_staged_replay_size(
    request: &ProviderAcquisitionReplayRequest,
    staged: &StagedReplayObject,
) -> Result<()> {
    let Some(provider_declared_size) = request.provider_size_hint() else {
        return Ok(());
    };
    if provider_declared_size < MIN_DECLARED_SIZE_FOR_RATIO_CHECK_BYTES {
        return Ok(());
    }
    if staged
        .size_bytes
        .saturating_mul(MIN_REPLAY_TO_DECLARED_SIZE_RATIO_DENOMINATOR)
        < provider_declared_size
    {
        return Err(anyhow!(
            "provider acquisition replay for {} is much smaller than provider-declared size: \
             actual_size_bytes={} provider_declared_size_bytes={}",
            request.landing_object_key,
            staged.size_bytes,
            provider_declared_size
        ));
    }
    Ok(())
}

async fn validate_staged_replay_payload(
    request: &ProviderAcquisitionReplayRequest,
    content_type: &str,
    staged: &StagedReplayObject,
) -> Result<()> {
    if !is_zip_replay(&request.landing_object_key, content_type) {
        return Ok(());
    }

    let object_key = request.landing_object_key.clone();
    let path = staged.path.clone();
    tokio::task::spawn_blocking(move || {
        validate_zip_entries_do_not_start_with_html(&object_key, path)
    })
    .await
    .context("failed to join provider acquisition ZIP validation task")?
}

fn is_zip_replay(object_key: &str, content_type: &str) -> bool {
    object_key.to_ascii_lowercase().ends_with(".zip")
        || content_type.to_ascii_lowercase().contains("zip")
}

fn validate_zip_entries_do_not_start_with_html(object_key: &str, path: PathBuf) -> Result<()> {
    let file = fs::File::open(&path).with_context(|| {
        format!(
            "failed to open provider acquisition ZIP staging file {}",
            path.display()
        )
    })?;
    let mut archive = zip::ZipArchive::new(file).with_context(|| {
        format!("provider acquisition replay for {object_key} was not a readable ZIP")
    })?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).with_context(|| {
            format!("failed to inspect provider acquisition ZIP entry {index} for {object_key}")
        })?;
        if entry.is_dir() {
            continue;
        }
        let entry_name = entry
            .name()
            .with_context(|| {
                format!(
                    "failed to decode provider acquisition ZIP entry {index} name for {object_key}"
                )
            })?
            .into_owned();
        let mut prefix = [0_u8; 512];
        let read = entry.read(&mut prefix).with_context(|| {
            format!("failed to read provider acquisition ZIP entry {entry_name} for {object_key}")
        })?;
        if starts_with_html_marker(&prefix[..read]) {
            return Err(anyhow!(
                "provider acquisition replay for {object_key} contains provider HTML inside ZIP entry {entry_name}"
            ));
        }
    }
    Ok(())
}

fn starts_with_html_marker(bytes: &[u8]) -> bool {
    let trimmed = bytes
        .iter()
        .copied()
        .skip_while(|byte| byte.is_ascii_whitespace())
        .take(16)
        .collect::<Vec<_>>();
    let prefix = String::from_utf8_lossy(&trimmed).to_ascii_lowercase();
    prefix.starts_with("<html") || prefix.starts_with("<!doctype")
}

impl ProviderAcquisitionReplayRequest {
    fn provider_size_hint(&self) -> Option<u64> {
        self.provider_declared_size_bytes
            .or(self.expected_size_bytes)
    }
}

pub struct StagedReplayObject {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub checksum_sha256: String,
}

impl StagedReplayObject {
    /// The staged file as a Bronze upload the client can retry (it stays on disk until the commit).
    fn hashed_file(&self) -> HashedLocalFile {
        HashedLocalFile {
            path: self.path.clone(),
            checksum_sha256: self.checksum_sha256.clone(),
            size_bytes: self.size_bytes,
            owner: None,
        }
    }
}

/// The staged file a replay's body is written into as it arrives, with its running digest.
struct ReplayStage {
    path: PathBuf,
    file: tokio::fs::File,
    hasher: Sha256,
    size_bytes: u64,
    accepts_ranges: bool,
}

impl ReplayStage {
    async fn create() -> Result<Self> {
        let staging_dir = PathBuf::from(settings::load::<StagingDirSetting>()?.staging_dir);
        tokio::fs::create_dir_all(&staging_dir)
            .await
            .with_context(|| {
                format!(
                    "failed to create provider acquisition staging directory {}",
                    staging_dir.display()
                )
            })?;
        let path = staging_dir.join(format!("{}.bin", Uuid::new_v4()));
        let file = tokio::fs::File::create(&path).await.with_context(|| {
            format!(
                "failed to create provider acquisition staging file {}",
                path.display()
            )
        })?;
        Ok(Self {
            path,
            file,
            hasher: Sha256::new(),
            size_bytes: 0,
            accepts_ranges: false,
        })
    }

    async fn append(&mut self, chunk: &[u8]) -> Result<()> {
        write_replay_chunk(
            &mut self.file,
            &mut self.hasher,
            &mut self.size_bytes,
            chunk,
        )
        .await
    }

    /// The last `len` bytes staged, as the file holds them.
    async fn tail(&mut self, len: u64) -> Result<Vec<u8>> {
        self.file
            .flush()
            .await
            .context("failed to flush provider acquisition staging file")?;
        let mut file = tokio::fs::File::open(&self.path)
            .await
            .with_context(|| format!("failed to reopen {}", self.path.display()))?;
        file.seek(std::io::SeekFrom::Start(self.size_bytes - len))
            .await
            .context("failed to seek the staged replay's tail")?;
        let mut tail = vec![0; usize::try_from(len)?];
        file.read_exact(&mut tail)
            .await
            .context("failed to read the staged replay's tail")?;
        Ok(tail)
    }

    async fn discard(self) {
        let Self { path, file, .. } = self;
        drop(file);
        if let Err(error) = tokio::fs::remove_file(&path).await {
            tracing::warn!(
                path = %path.display(),
                error = %error,
                "failed to remove provider acquisition staging file"
            );
        }
    }

    async fn finish(
        mut self,
        request: &ProviderAcquisitionReplayRequest,
    ) -> Result<StagedReplayObject> {
        self.file
            .flush()
            .await
            .context("failed to flush provider acquisition staging file")?;
        if self.size_bytes == 0 {
            self.discard().await;
            return Err(anyhow!(
                "provider acquisition replay for {} returned an empty body",
                request.landing_object_key
            ));
        }
        let Self {
            path,
            file,
            hasher,
            size_bytes,
            ..
        } = self;
        drop(file);
        Ok(StagedReplayObject {
            path,
            size_bytes,
            checksum_sha256: bytes_to_hex(&hasher.finalize()),
        })
    }
}

async fn write_replay_chunk(
    file: &mut tokio::fs::File,
    hasher: &mut Sha256,
    size_bytes: &mut u64,
    chunk: &[u8],
) -> Result<()> {
    file.write_all(chunk)
        .await
        .context("failed to write provider acquisition replay staging chunk")?;
    hasher.update(chunk);
    *size_bytes = size_bytes
        .checked_add(u64::try_from(chunk.len()).context("provider chunk length overflowed u64")?)
        .ok_or_else(|| anyhow!("provider acquisition replay stream length overflowed u64"))?;
    Ok(())
}

fn is_html_payload(content_type: &str, first_chunk: &[u8]) -> bool {
    let normalized_content_type = content_type.to_ascii_lowercase();
    normalized_content_type.contains("text/html")
        || normalized_content_type.contains("application/xhtml")
        || first_chunk
            .iter()
            .copied()
            .find(|byte| !byte.is_ascii_whitespace())
            == Some(b'<')
}

fn write_report<T>(path: &PathBuf, report: &T) -> Result<()>
where
    T: Serialize,
{
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create provider acquisition import report directory {}",
                parent.display()
            )
        })?;
    }
    fs::write(path, serde_json::to_vec_pretty(report)?).with_context(|| {
        format!(
            "failed to write provider acquisition import report {}",
            path.display()
        )
    })
}
