//! The one landing of a whole file in Bronze: the source row, the run row, the write-once object, its
//! ledger row, the checksum check and the end of the run.
//!
//! A collector says only what is its own ([`Landing`]) and how its file is planned; the bytes are
//! the plan's, as the provider sent them. A key Bronze already holds is never written again: the
//! same bytes are the same object ([`Landed::new`] is false) and other bytes are refused
//! ([`BronzeCommitter::commit`]).

use std::path::Path;

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use collection_application::ports::{BronzeIngestUnitOfWork, CompleteIngestionRunCommand};
use collection_application::{
    BronzeCommitter, BronzePayload, PlannedBronzeObject, PublicDataBulkFilePlan,
};
use collection_domain::{
    BronzeObject, IngestionRun, IngestionRunStatus, IngestionTrigger, SourceCatalogEntry,
};
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::ids::{BronzeObjectId, IngestionRunId};
use serde_json::Value as JsonValue;
use uuid::Uuid;

use crate::bronze_object_storage::BronzeObjectStorageWriter;

const BRONZE_COMMITTER: BronzeCommitter = BronzeCommitter::new();
const BRONZE_CACHE_CONTROL: &str = "no-store, max-age=0";

/// What one collector says about the file it lands.
pub struct Landing<'a> {
    /// The source the file belongs to; upserted.
    pub source: &'a SourceCatalogEntry,
    /// What started the run.
    pub trigger: IngestionTrigger,
    /// The run's request parameters.
    pub run_params: JsonValue,
    /// How many records the file holds, when the collector counted them. The run of an uncounted
    /// file saw one record, the file.
    pub records: Option<u64>,
    /// The file as the provider names it, when it does.
    pub provider_file: Option<ProviderFile>,
    /// When the run started: the object's `collected_at`.
    pub at: DateTime<Utc>,
}

/// The provider's own names of a file.
pub struct ProviderFile {
    pub id: String,
    pub name: String,
}

/// One landed file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Landed {
    pub object_key: String,
    pub checksum_sha256: String,
    pub size_bytes: u64,
    /// Recorded by this run: false when Bronze already held the same bytes at the key.
    pub new: bool,
}

/// Lands one file in an ingestion run of its own. The plan is made for the run's id.
///
/// # Errors
/// Fails when the ledger or the store refuses, or Bronze holds different bytes at the key.
pub async fn land_file<Uow, Storage>(
    uow: &Uow,
    storage: &Storage,
    landing: Landing<'_>,
    plan: impl FnOnce(IngestionRunId) -> anyhow::Result<PublicDataBulkFilePlan>,
) -> anyhow::Result<Landed>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let at = landing.at;
    let writer = BronzeObjectStorageWriter::new(storage);
    let source = uow
        .upsert_source_catalog_entry(landing.source)
        .await
        .with_context(|| format!("failed to upsert the source {}", landing.source.slug))?;
    let run = uow
        .create_ingestion_run(&IngestionRun {
            id: IngestionRunId::new(Uuid::new_v4()),
            source_catalog_id: source.id,
            trigger: landing.trigger,
            status: IngestionRunStatus::Running,
            request_params: landing.run_params,
            started_at: at,
            finished_at: None,
            logical_records_seen: 0,
            objects_written: 0,
            error_message: None,
            created_at: at,
            updated_at: at,
            version: 1,
        })
        .await
        .with_context(|| format!("failed to create the {} run", source.slug))?;
    let plan = plan(run.id)?;
    let key = plan.object_key.as_str().to_owned();
    let checksum_sha256 = plan.checksum_sha256.clone();
    let size_bytes = plan.size_bytes;
    let (provider_file_id, provider_file_name) = landing
        .provider_file
        .map_or((None, None), |file| (Some(file.id), Some(file.name)));
    let record = BronzeObject {
        id: BronzeObjectId::new(Uuid::new_v4()),
        source_catalog_id: source.id,
        ingestion_run_id: run.id,
        source_record_id: None,
        source_partition_key: Some(plan.source_partition_key),
        source_identity_key: plan.source_identity_key,
        dedupe_key: plan.dedupe_key,
        request_params: plan.request_params,
        object_key: plan.object_key,
        checksum_sha256: plan.checksum_sha256,
        content_type: plan.content_type.clone(),
        size_bytes,
        logical_record_count: landing.records,
        collected_at: at,
        snapshot_period: plan.snapshot_period,
        snapshot_date: plan.snapshot_date,
        snapshot_granularity: plan.snapshot_granularity,
        snapshot_basis: plan.snapshot_basis,
        provider_file_id,
        provider_file_name,
        provider_updated_at: None,
        effective_date: None,
        created_at: at,
    };
    let outcome = BRONZE_COMMITTER
        .commit(
            &writer,
            uow,
            PlannedBronzeObject {
                object_key: key.clone(),
                payload: BronzePayload::InMemory(plan.raw_payload),
                content_type: plan.content_type,
                cache_control: BRONZE_CACHE_CONTROL.to_owned(),
                checksum_sha256: checksum_sha256.clone(),
                record,
            },
        )
        .await
        .with_context(|| format!("failed to commit {key}"))?;
    ensure!(
        outcome.checksum_sha256 == checksum_sha256,
        "Bronze holds different bytes at {key}"
    );
    uow.complete_ingestion_run(CompleteIngestionRunCommand {
        id: run.id,
        status: IngestionRunStatus::Succeeded,
        finished_at: Utc::now(),
        logical_records_seen: landing.records.unwrap_or(1),
        objects_written: 1,
        error_message: None,
    })
    .await
    .with_context(|| format!("failed to complete the {} run", source.slug))?;
    let row = uow
        .find_bronze_object_by_object_key(source.id, &key)
        .await
        .with_context(|| format!("failed to read the ledger row of {key}"))?
        .with_context(|| format!("the ledger holds no row for the committed {key}"))?;
    Ok(Landed {
        object_key: key,
        checksum_sha256,
        size_bytes,
        new: row.ingestion_run_id == run.id,
    })
}

/// Writes `plan`'s bytes under `objects/` of `output_dir`; returns the path relative to it.
///
/// # Errors
/// Fails when the file cannot be written.
pub fn write_local_copy(
    output_dir: &Path,
    plan: &PublicDataBulkFilePlan,
) -> anyhow::Result<String> {
    let name = plan
        .object_key
        .as_str()
        .rsplit('/')
        .next()
        .context("a Bronze object key has a leaf")?;
    let relative = format!("objects/{name}");
    let path = output_dir.join(&relative);
    std::fs::create_dir_all(output_dir.join("objects"))
        .with_context(|| format!("failed to create {}", output_dir.join("objects").display()))?;
    std::fs::write(&path, &plan.raw_payload)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(relative)
}
