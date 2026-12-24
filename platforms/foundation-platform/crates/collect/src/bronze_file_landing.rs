//! The one landing of a whole file in Bronze: the source row, the run row, the write-once object, its
//! ledger row, the checksum check and the end of the run.
//!
//! A collector says only what is its own ([`Landing`]) and how its file is planned; the bytes are
//! the plan's, as the provider sent them. A key Bronze already holds is never written again: the
//! same bytes are the same object ([`Landed::new`] is false) and other bytes are refused
//! ([`BronzeCommitter::commit`]).
//!
//! A file small enough to hold in memory lands by [`land_file`]; one that is streamed, from the
//! provider or from the disk, by [`land_stream`].

use std::path::Path;

use anyhow::{anyhow, bail, ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use collection_application::ports::{BronzeIngestUnitOfWork, CompleteIngestionRunCommand};
use collection_application::{
    BronzeCommitter, BronzePayload, PlannedBronzeObject, PlannedStreamingBronzeObject,
    PublicDataBulkFilePlan, PublicDataBulkFileStorageLocationPlan, StreamingBronzeRecord,
};
use collection_domain::{
    build_bronze_content_object_key, BronzeObject, IngestionRun, IngestionRunStatus,
    IngestionTrigger, SourceCatalogEntry,
};
use foundation_outbox::{ObjectStorageService, ObjectStorageStreamingService};
use foundation_shared_kernel::ids::{BronzeObjectId, IngestionRunId};
use foundation_shared_kernel::ObjectKey;
use serde_json::Value as JsonValue;
use uuid::Uuid;

use crate::bronze_object_storage::BronzeObjectStorageWriter;
use crate::bulk_streaming_bronze::{BronzeStreamingObjectStorageWriter, HashedLocalFile};

const BRONZE_COMMITTER: BronzeCommitter = BronzeCommitter::new();
const BRONZE_CACHE_CONTROL: &str = "no-store, max-age=0";
const MAX_FAILURE_MESSAGE_BYTES: usize = 1_000;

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
    /// The ledger's row of the object, this run's or the one Bronze held.
    pub bronze_object_id: BronzeObjectId,
    pub object_key: String,
    pub checksum_sha256: String,
    pub size_bytes: u64,
    /// Recorded by this run: false when Bronze already held the same bytes at the key.
    pub new: bool,
    /// The ingestion run of this landing.
    pub run_id: IngestionRunId,
}

/// Lands one file in an ingestion run of its own. The plan is made for the run's id. A refused
/// landing ends the run as failed, with the reason.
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
    let (source, run) = open_run(
        uow,
        landing.source,
        landing.trigger,
        IngestionRunId::new(Uuid::new_v4()),
        landing.run_params,
        at,
    )
    .await?;
    let records = landing.records;
    let committed = async {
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
            logical_record_count: records,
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
        anyhow::Ok((key, checksum_sha256, size_bytes))
    }
    .await;
    let (key, checksum_sha256, size_bytes) =
        end_run(uow, &source.slug, run.id, records.unwrap_or(1), committed).await?;
    let row = row_at(uow, &source, &key).await?;
    Ok(Landed {
        bronze_object_id: row.id,
        object_key: key,
        checksum_sha256,
        size_bytes,
        new: row.ingestion_run_id == run.id,
        run_id: run.id,
    })
}

/// What one collector says about the file it streams.
pub struct StreamLanding<'a, Storage: ?Sized> {
    /// The source the file belongs to; upserted.
    pub source: &'a SourceCatalogEntry,
    /// What started the run.
    pub trigger: IngestionTrigger,
    /// The run the location was planned for; created here.
    pub run_id: IngestionRunId,
    /// The run's request parameters.
    pub run_params: JsonValue,
    /// The planned location; the object lands under the payload's key.
    pub location: PublicDataBulkFileStorageLocationPlan,
    pub payload: StreamPayload<'a, Storage>,
    /// The object's request parameters.
    pub request_params: JsonValue,
    pub provider_file: ProviderFile,
    /// The provider's own update date of the file, when it states one.
    pub provider_updated_at: Option<NaiveDate>,
    /// When the run started: the object's `collected_at`.
    pub at: DateTime<Utc>,
}

/// The bytes of a streamed file and the key they land under.
pub struct StreamPayload<'a, Storage: ?Sized> {
    pub object_key: ObjectKey,
    pub content_type: String,
    pub size_bytes: u64,
    /// The checksum the key names, when it names one: Bronze must hold it after the landing.
    pub checksum_sha256: Option<String>,
    pub writer: BronzeStreamingObjectStorageWriter<'a, Storage>,
}

/// The payload of a hashed local file under the key its SHA-256 names, read back first. Absent, the
/// file is uploaded; held with the same bytes, nothing is written and the committer reconciles the
/// ledger row (a rerun of the same file); held with other bytes, the file is refused, since a key
/// that names one checksum cannot hold another.
///
/// # Errors
/// Fails when the key cannot be read back or holds other bytes.
pub async fn content_named_payload<'a, Storage>(
    storage: &'a Storage,
    location: &PublicDataBulkFileStorageLocationPlan,
    content_type: &str,
    file: HashedLocalFile,
) -> anyhow::Result<StreamPayload<'a, Storage>>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let object_key = build_bronze_content_object_key(&location.object_key, &file.checksum_sha256)
        .context("failed to name the content-addressed Bronze key")?;
    let key = object_key.as_str();
    let held = storage
        .read_object_sha256_and_size_by_rehash(key)
        .await
        .with_context(|| format!("failed to read back {key}"))?;
    let size_bytes = file.size_bytes;
    let checksum_sha256 = file.checksum_sha256.clone();
    let writer = match held {
        None => {
            BronzeStreamingObjectStorageWriter::hashed_file(storage, content_type.to_owned(), file)
        }
        Some(held) if held.checksum_sha256 == checksum_sha256 && held.size_bytes == size_bytes => {
            BronzeStreamingObjectStorageWriter::already_present(storage, content_type.to_owned())
        }
        Some(held) => bail!(
            "{key} holds sha256 {} ({} bytes), not the {size_bytes} bytes it names",
            held.checksum_sha256,
            held.size_bytes
        ),
    };
    Ok(StreamPayload {
        object_key,
        content_type: content_type.to_owned(),
        size_bytes,
        checksum_sha256: Some(checksum_sha256),
        writer,
    })
}

/// Lands one streamed file in the ingestion run it was planned for. A refused landing ends the run
/// as failed, with the reason.
///
/// # Errors
/// Fails when the ledger or the store refuses, or Bronze holds different bytes at the key.
pub async fn land_stream<Uow, Storage>(
    uow: &Uow,
    landing: StreamLanding<'_, Storage>,
) -> anyhow::Result<Landed>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let StreamLanding {
        location, payload, ..
    } = landing;
    let (source, run) = open_run(
        uow,
        landing.source,
        landing.trigger,
        landing.run_id,
        landing.run_params,
        landing.at,
    )
    .await?;
    let key = payload.object_key.as_str().to_owned();
    let planned = PlannedStreamingBronzeObject {
        cache_control: BRONZE_CACHE_CONTROL.to_owned(),
        expected_size_bytes: payload.size_bytes,
        record: StreamingBronzeRecord {
            object_key: payload.object_key,
            content_type: payload.content_type,
            source_catalog_id: source.id,
            ingestion_run_id: run.id,
            source_partition_key: location.source_partition_key,
            dedupe_key_prefix: format!("{}:{}", source.slug, location.source_identity_key),
            source_identity_key: location.source_identity_key,
            request_params: landing.request_params,
            collected_at: landing.at,
            snapshot_period: location.snapshot_period,
            snapshot_date: location.snapshot_date,
            snapshot_granularity: location.snapshot_granularity,
            snapshot_basis: location.snapshot_basis,
            provider_file_id: Some(landing.provider_file.id),
            provider_file_name: Some(landing.provider_file.name),
            provider_updated_at: landing.provider_updated_at,
        },
    };
    let committed = BRONZE_COMMITTER
        .commit_streaming_bulk(&payload.writer, uow, planned)
        .await
        .with_context(|| format!("failed to commit {key}"))
        .and_then(|outcome| match &payload.checksum_sha256 {
            Some(named) if *named != outcome.checksum_sha256 => Err(anyhow!(
                "Bronze holds sha256 {} at {key}",
                outcome.checksum_sha256
            )),
            _ => Ok(outcome),
        });
    let landed = end_run(uow, &source.slug, run.id, 0, committed).await?;
    let row = row_at(uow, &source, &landed.object_key).await?;
    Ok(Landed {
        bronze_object_id: row.id,
        object_key: landed.object_key,
        checksum_sha256: landed.checksum_sha256,
        size_bytes: landed.size_bytes,
        new: row.ingestion_run_id == run.id,
        run_id: run.id,
    })
}

/// The ledger row of the object at `key`: another run's when Bronze held it before.
async fn row_at<Uow>(
    uow: &Uow,
    source: &SourceCatalogEntry,
    key: &str,
) -> anyhow::Result<BronzeObject>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
{
    uow.find_bronze_object_by_object_key(source.id, key)
        .await
        .with_context(|| format!("failed to read the ledger row of {key}"))?
        .with_context(|| format!("the ledger holds no row for the committed {key}"))
}

/// The error as a run row or an evidence file keeps it: the whole chain, cut to a bounded length.
pub fn failure_message(error: &anyhow::Error) -> String {
    let message = format!("{error:#}");
    if message.len() <= MAX_FAILURE_MESSAGE_BYTES {
        return message;
    }
    let mut end = MAX_FAILURE_MESSAGE_BYTES;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &message[..end])
}

/// Upserts the source and opens the run of one landing.
async fn open_run<Uow>(
    uow: &Uow,
    source: &SourceCatalogEntry,
    trigger: IngestionTrigger,
    id: IngestionRunId,
    request_params: JsonValue,
    at: DateTime<Utc>,
) -> anyhow::Result<(SourceCatalogEntry, IngestionRun)>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
{
    let source = uow
        .upsert_source_catalog_entry(source)
        .await
        .with_context(|| format!("failed to upsert the source {}", source.slug))?;
    let run = uow
        .create_ingestion_run(&IngestionRun {
            id,
            source_catalog_id: source.id,
            trigger,
            status: IngestionRunStatus::Running,
            request_params,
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
    Ok((source, run))
}

/// Ends the run of one landing by what became of it: succeeded with `records` seen and the one
/// object, or failed with the reason. The landing's own error is returned either way, also when the
/// ledger refuses to end the run.
async fn end_run<Uow, T>(
    uow: &Uow,
    slug: &str,
    id: IngestionRunId,
    records: u64,
    landed: anyhow::Result<T>,
) -> anyhow::Result<T>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
{
    let (status, logical_records_seen, objects_written) = match &landed {
        Ok(_) => (IngestionRunStatus::Succeeded, records, 1),
        Err(_) => (IngestionRunStatus::Failed, 0, 0),
    };
    let ended = uow
        .complete_ingestion_run(CompleteIngestionRunCommand {
            id,
            status,
            finished_at: Utc::now(),
            logical_records_seen,
            objects_written,
            error_message: landed.as_ref().err().map(failure_message),
        })
        .await;
    match (landed, ended) {
        (landed, Ok(_)) => landed,
        (Ok(_), Err(error)) => {
            Err(anyhow::Error::from(error).context(format!("failed to complete the {slug} run")))
        }
        (Err(error), Err(unmarked)) => Err(error.context(format!(
            "also failed to mark the {slug} run {id} as failed: {unmarked}"
        ))),
    }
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

#[cfg(test)]
mod tests;
