//! Unit tests for the Bronze commit boundary (`super::bronze_committer`).

use std::sync::{Mutex, MutexGuard, PoisonError};

use chrono::{NaiveDate, Utc};
use collection_domain::{
    BronzeObject, CollectionError, IngestionRun, SnapshotBasis, SnapshotGranularity,
    SourceCatalogEntry,
};
use foundation_shared_kernel::ids::{BronzeObjectId, IngestionRunId, SourceCatalogId};
use foundation_shared_kernel::ObjectKey;
use uuid::Uuid;

use std::collections::BTreeMap;

use super::{
    BronzeCommitError, BronzeCommitter, BronzePayload, BronzeRawObjectWriter, BronzeStorageError,
    BronzeWriteMode, BronzeWriteOutcome, BronzeWriteRequest, PlannedBronzeObject,
};
use crate::ports::{BronzeIngestUnitOfWork, CompleteIngestionRunCommand};

type TestResult = anyhow::Result<()>;

/// Locks a test mutex, recovering from poison so a panicking test cannot cascade into spurious
/// failures elsewhere (and so the denied `expect_used`/`unwrap_used` lints stay satisfied).
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn sample_object_key() -> anyhow::Result<ObjectKey> {
    Ok(collection_domain::build_bronze_object_key(
        collection_domain::BronzeObjectKeyParts {
            source_slug: "industrylandorkr__industrial_complex",
            partition_path: "sigungu=11680/bjdong=10300",
            leaf_name: "page-000001",
            extension: "json",
        },
    )?)
}

fn sample_planned(payload: Vec<u8>, checksum: &str) -> anyhow::Result<PlannedBronzeObject> {
    let object_key = sample_object_key()?;
    let now = Utc::now();
    let record = BronzeObject {
        id: BronzeObjectId::new(Uuid::new_v4()),
        source_catalog_id: SourceCatalogId::new(Uuid::new_v4()),
        ingestion_run_id: IngestionRunId::new(Uuid::new_v4()),
        source_record_id: None,
        source_partition_key: Some(
            "operation=getBrTitleInfo/sigungu=11680/bjdong=10300/page=000001".to_owned(),
        ),
        source_identity_key: "sigungu=11680/bjdong=10300/page=000001/page_size=100".to_owned(),
        dedupe_key: format!("datagokr__building_register_main:p:sha256={checksum}"),
        request_params: serde_json::json!({ "operation": "getBrTitleInfo" }),
        object_key: object_key.clone(),
        checksum_sha256: checksum.to_owned(),
        content_type: "application/json".to_owned(),
        size_bytes: payload.len() as u64,
        logical_record_count: Some(1),
        collected_at: now,
        snapshot_period: None,
        snapshot_date: NaiveDate::from_ymd_opt(2026, 5, 14)
            .ok_or_else(|| anyhow::anyhow!("invalid snapshot date"))?,
        snapshot_granularity: SnapshotGranularity::Day,
        snapshot_basis: SnapshotBasis::CollectedAtFallback,
        provider_file_id: None,
        provider_file_name: None,
        provider_updated_at: None,
        effective_date: None,
        created_at: now,
    };
    Ok(PlannedBronzeObject {
        object_key: object_key.as_str().to_owned(),
        payload: BronzePayload::InMemory(payload),
        content_type: "application/json".to_owned(),
        cache_control: "no-store, max-age=0".to_owned(),
        checksum_sha256: checksum.to_owned(),
        record,
    })
}

/// Pre-seeded state for a key the fake storage already holds, used to simulate the
/// `CreateOnly`-collision branches of the recovery protocol.
#[derive(Clone, Debug)]
struct ExistingObject {
    /// Stored `x-amz-meta-sha256`, or `None` for an object written without checksum metadata.
    sha256: Option<String>,
}

/// Fake storage that records writes and can be pre-seeded with already-present keys.
///
/// Simulates the three storage states the recovery tree branches on:
/// - key ABSENT: `write_object` records the write and returns [`BronzeWriteOutcome::Written`];
/// - key EXISTS (same/diff sha, or no sha): `write_object` returns
///   [`BronzeWriteOutcome::AlreadyExists`] without writing, and `read_object_sha256` returns the
///   seeded checksum.
#[derive(Default)]
struct RecordingWriter {
    writes: Mutex<Vec<BronzeWriteRequest>>,
    existing: Mutex<BTreeMap<String, ExistingObject>>,
    fail_message: Option<String>,
}

impl RecordingWriter {
    fn failing(message: &str) -> Self {
        Self {
            writes: Mutex::new(Vec::new()),
            existing: Mutex::new(BTreeMap::new()),
            fail_message: Some(message.to_owned()),
        }
    }

    /// Pre-seeds an existing object at `key` whose stored checksum is `sha256`
    /// (`None` => the object has no `x-amz-meta-sha256` metadata).
    fn with_existing(key: &str, sha256: Option<&str>) -> Self {
        let writer = Self::default();
        lock(&writer.existing).insert(
            key.to_owned(),
            ExistingObject {
                sha256: sha256.map(ToOwned::to_owned),
            },
        );
        writer
    }

    fn writes(&self) -> Vec<BronzeWriteRequest> {
        lock(&self.writes).clone()
    }
}

#[async_trait::async_trait]
impl BronzeRawObjectWriter for RecordingWriter {
    async fn write_object(
        &self,
        request: BronzeWriteRequest,
    ) -> Result<BronzeWriteOutcome, BronzeStorageError> {
        if let Some(message) = &self.fail_message {
            return Err(BronzeStorageError(message.clone()));
        }
        // CreateOnly collision: a pre-seeded key reports already-exists without writing.
        if matches!(request.write_mode, BronzeWriteMode::CreateOnly)
            && lock(&self.existing).contains_key(&request.key)
        {
            return Ok(BronzeWriteOutcome::AlreadyExists);
        }
        lock(&self.writes).push(request);
        Ok(BronzeWriteOutcome::Written)
    }

    async fn read_object_sha256(&self, key: &str) -> Result<Option<String>, BronzeStorageError> {
        Ok(lock(&self.existing)
            .get(key)
            .and_then(|object| object.sha256.clone()))
    }
}

#[derive(Default)]
struct RecordingUow {
    recorded: Mutex<Vec<BronzeObject>>,
    /// Rows already present in the store, keyed by `object_key`, used to simulate the
    /// "row exists" branches of the recovery tree (`find_bronze_object_by_object_key`).
    existing_rows: Mutex<BTreeMap<String, BronzeObject>>,
    fail_record: bool,
}

impl RecordingUow {
    const fn failing_record() -> Self {
        Self {
            recorded: Mutex::new(Vec::new()),
            existing_rows: Mutex::new(BTreeMap::new()),
            fail_record: true,
        }
    }

    /// Pre-seeds an already-recorded `bronze_object` row at its `object_key`.
    fn with_existing_row(row: BronzeObject) -> Self {
        let uow = Self::default();
        lock(&uow.existing_rows).insert(row.object_key.as_str().to_owned(), row);
        uow
    }

    fn recorded(&self) -> Vec<BronzeObject> {
        lock(&self.recorded).clone()
    }
}

#[async_trait::async_trait]
impl BronzeIngestUnitOfWork for RecordingUow {
    async fn upsert_source_catalog_entry(
        &self,
        entry: &SourceCatalogEntry,
    ) -> Result<SourceCatalogEntry, CollectionError> {
        Ok(entry.clone())
    }

    async fn create_ingestion_run(
        &self,
        run: &IngestionRun,
    ) -> Result<IngestionRun, CollectionError> {
        Ok(run.clone())
    }

    async fn complete_ingestion_run(
        &self,
        _command: CompleteIngestionRunCommand,
    ) -> Result<IngestionRun, CollectionError> {
        Err(CollectionError::Infrastructure(
            "complete_ingestion_run not used in committer test".to_owned(),
        ))
    }

    async fn find_bronze_object_by_object_key(
        &self,
        source_catalog_id: SourceCatalogId,
        object_key: &str,
    ) -> Result<Option<BronzeObject>, CollectionError> {
        Ok(lock(&self.existing_rows)
            .get(object_key)
            .and_then(|row| (row.source_catalog_id == source_catalog_id).then(|| row.clone())))
    }

    async fn record_bronze_object(
        &self,
        object: &BronzeObject,
    ) -> Result<BronzeObject, CollectionError> {
        if self.fail_record {
            return Err(CollectionError::Infrastructure(
                "simulated bronze metadata failure".to_owned(),
            ));
        }
        lock(&self.recorded).push(object.clone());
        Ok(object.clone())
    }
}

#[tokio::test]
async fn commit_writes_object_then_records_metadata() -> TestResult {
    let payload = br#"{"response":{"body":{"items":{"item":[{"mgmBldrgstPk":"x"}]}}}}"#.to_vec();
    let checksum = "a".repeat(64);
    let planned = sample_planned(payload.clone(), &checksum)?;
    let expected_key = planned.object_key.clone();
    let expected_record = planned.record.clone();

    let writer = RecordingWriter::default();
    let uow = RecordingUow::default();
    let committer = BronzeCommitter::new();

    let outcome = committer
        .commit(&writer, &uow, planned)
        .await
        .map_err(|error| anyhow::anyhow!("commit failed: {error}"))?;

    // Storage received the object at the expected key with the expected bytes.
    let recorded_writes = writer.writes();
    assert_eq!(recorded_writes.len(), 1);
    assert_eq!(recorded_writes[0].key, expected_key);
    assert_eq!(recorded_writes[0].body, payload);
    assert_eq!(recorded_writes[0].content_type, "application/json");

    // record_bronze_object was called with the expected row.
    let recorded = uow.recorded();
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0].object_key.as_str(),
        expected_record.object_key.as_str()
    );
    assert_eq!(recorded[0].checksum_sha256, expected_record.checksum_sha256);
    assert_eq!(recorded[0].dedupe_key, expected_record.dedupe_key);

    assert_eq!(outcome.object_key, expected_key);
    assert_eq!(outcome.checksum_sha256, checksum);
    Ok(())
}

#[tokio::test]
async fn commit_does_not_record_metadata_when_storage_write_fails() -> TestResult {
    let planned = sample_planned(b"{}".to_vec(), &"b".repeat(64))?;
    let writer = RecordingWriter::failing("simulated R2 outage");
    let uow = RecordingUow::default();
    let committer = BronzeCommitter::new();

    let error = committer
        .commit(&writer, &uow, planned)
        .await
        .err()
        .ok_or_else(|| anyhow::anyhow!("expected storage failure"))?;

    assert!(matches!(error, BronzeCommitError::Storage { .. }));
    assert!(uow.recorded().is_empty());
    Ok(())
}

#[tokio::test]
async fn commit_reports_record_failure_after_object_is_written() -> TestResult {
    let planned = sample_planned(b"{}".to_vec(), &"c".repeat(64))?;
    let writer = RecordingWriter::default();
    let uow = RecordingUow::failing_record();
    let committer = BronzeCommitter::new();

    let error = committer
        .commit(&writer, &uow, planned)
        .await
        .err()
        .ok_or_else(|| anyhow::anyhow!("expected record failure"))?;

    assert!(matches!(error, BronzeCommitError::Record { .. }));
    // The object was written even though metadata recording failed.
    assert_eq!(writer.writes().len(), 1);
    Ok(())
}

/// Success path: a `CreateOnly` write into an absent key writes the bytes (with the `sha256`
/// metadata stamped) and records exactly one row.
#[tokio::test]
async fn commit_create_only_write_stamps_sha256_and_records_once() -> TestResult {
    let checksum = "d".repeat(64);
    let planned = sample_planned(b"{}".to_vec(), &checksum)?;
    let writer = RecordingWriter::default();
    let uow = RecordingUow::default();
    let committer = BronzeCommitter::new();

    committer
        .commit(&writer, &uow, planned)
        .await
        .map_err(|error| anyhow::anyhow!("commit failed: {error}"))?;

    let recorded_writes = writer.writes();
    assert_eq!(recorded_writes.len(), 1);
    assert_eq!(recorded_writes[0].write_mode, BronzeWriteMode::CreateOnly);
    assert_eq!(
        recorded_writes[0].sha256.as_deref(),
        Some(checksum.as_str())
    );
    assert_eq!(uow.recorded().len(), 1);
    Ok(())
}

/// 412 + a recorded row with the SAME checksum => idempotent success: nothing is written and no
/// second row is recorded (we already collected + recorded this exact object on a prior run).
#[tokio::test]
async fn commit_already_exists_with_matching_row_is_idempotent_skip() -> TestResult {
    let checksum = "e".repeat(64);
    let planned = sample_planned(b"{}".to_vec(), &checksum)?;
    let key = planned.object_key.clone();
    let outcome_checksum = planned.checksum_sha256.clone();
    // The store already holds the object AND its bronze_object row, same checksum.
    let writer = RecordingWriter::with_existing(&key, Some(&checksum));
    let uow = RecordingUow::with_existing_row(planned.record.clone());
    let committer = BronzeCommitter::new();

    let outcome = committer
        .commit(&writer, &uow, planned)
        .await
        .map_err(|error| anyhow::anyhow!("idempotent commit failed: {error}"))?;

    assert_eq!(outcome.object_key, key);
    assert_eq!(outcome.checksum_sha256, outcome_checksum);
    // Nothing written, nothing newly recorded: pure idempotent skip.
    assert!(writer.writes().is_empty());
    assert!(uow.recorded().is_empty());
    Ok(())
}

/// A row this source already recorded at the key settles the page before any write: the body is
/// never sent (a `CreateOnly` write sends it whole before R2 answers 412, coordinator 2026-12-18).
/// The writer here holds no object, so a write would have gone through.
#[tokio::test]
async fn commit_with_a_recorded_row_sends_no_body() -> TestResult {
    let checksum = "e".repeat(64);
    let planned = sample_planned(b"{}".to_vec(), &checksum)?;
    let key = planned.object_key.clone();
    let mut conflicting_row = planned.record.clone();
    conflicting_row.checksum_sha256 = "2".repeat(64);

    let writer = RecordingWriter::default();
    let uow = RecordingUow::with_existing_row(planned.record.clone());
    let outcome = BronzeCommitter::new()
        .commit(&writer, &uow, planned.clone())
        .await
        .map_err(|error| anyhow::anyhow!("recorded page failed: {error}"))?;
    assert_eq!(outcome.object_key, key);
    assert!(writer.writes().is_empty());
    assert!(uow.recorded().is_empty());

    let writer = RecordingWriter::default();
    let uow = RecordingUow::with_existing_row(conflicting_row);
    let error = BronzeCommitter::new()
        .commit(&writer, &uow, planned)
        .await
        .err()
        .ok_or_else(|| anyhow::anyhow!("expected checksum conflict"))?;
    assert!(
        matches!(error, BronzeCommitError::ChecksumConflict { key: conflicted } if conflicted == key)
    );
    assert!(writer.writes().is_empty());
    Ok(())
}

/// 412 + a recorded row with a DIFFERENT checksum => fail loud with `ChecksumConflict`
/// (quarantine terminal): the key is occupied by different content; never silently overwrite.
#[tokio::test]
async fn commit_already_exists_with_conflicting_row_fails_loud() -> TestResult {
    let our_checksum = "1".repeat(64);
    let planned = sample_planned(b"{}".to_vec(), &our_checksum)?;
    let key = planned.object_key.clone();
    // The recorded row carries a DIFFERENT checksum than the payload this run computed.
    let mut conflicting_row = planned.record.clone();
    conflicting_row.checksum_sha256 = "2".repeat(64);
    let writer = RecordingWriter::with_existing(&key, Some(&"2".repeat(64)));
    let uow = RecordingUow::with_existing_row(conflicting_row);
    let committer = BronzeCommitter::new();

    let error = committer
        .commit(&writer, &uow, planned)
        .await
        .err()
        .ok_or_else(|| anyhow::anyhow!("expected checksum conflict"))?;

    match error {
        BronzeCommitError::ChecksumConflict { key: conflicted } => {
            assert_eq!(conflicted, key);
        }
        other => return Err(anyhow::anyhow!("unexpected error: {other}")),
    }
    assert!(uow.recorded().is_empty());
    Ok(())
}

/// 412 + NO recorded row + the existing object's stored sha == ours => RECOVER: the object is
/// ours (R2 written previously, DB record failed), so record the missing row now and succeed.
#[tokio::test]
async fn commit_already_exists_without_row_recovers_when_object_sha_matches() -> TestResult {
    let checksum = "3".repeat(64);
    let planned = sample_planned(b"{}".to_vec(), &checksum)?;
    let key = planned.object_key.clone();
    let expected_record = planned.record.clone();
    // Object present with matching x-amz-meta-sha256, but NO bronze_object row recorded yet.
    let writer = RecordingWriter::with_existing(&key, Some(&checksum));
    let uow = RecordingUow::default();
    let committer = BronzeCommitter::new();

    let outcome = committer
        .commit(&writer, &uow, planned)
        .await
        .map_err(|error| anyhow::anyhow!("recovery commit failed: {error}"))?;

    assert_eq!(outcome.object_key, key);
    assert_eq!(outcome.checksum_sha256, checksum);
    // No write (the object already existed), but the missing row is now recorded.
    assert!(writer.writes().is_empty());
    let recorded = uow.recorded();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].object_key.as_str(), key);
    assert_eq!(recorded[0].checksum_sha256, expected_record.checksum_sha256);
    assert_eq!(recorded[0].dedupe_key, expected_record.dedupe_key);
    Ok(())
}

/// 412 + NO recorded row + the existing object's stored sha != ours => fail loud
/// `ChecksumConflict` (the colliding object is not the one this run produced).
#[tokio::test]
async fn commit_already_exists_without_row_fails_loud_when_object_sha_differs() -> TestResult {
    let our_checksum = "4".repeat(64);
    let planned = sample_planned(b"{}".to_vec(), &our_checksum)?;
    let key = planned.object_key.clone();
    // Object present with a DIFFERENT stored checksum, and no row.
    let writer = RecordingWriter::with_existing(&key, Some(&"5".repeat(64)));
    let uow = RecordingUow::default();
    let committer = BronzeCommitter::new();

    let error = committer
        .commit(&writer, &uow, planned)
        .await
        .err()
        .ok_or_else(|| anyhow::anyhow!("expected checksum conflict"))?;

    match error {
        BronzeCommitError::ChecksumConflict { key: conflicted } => {
            assert_eq!(conflicted, key);
        }
        other => return Err(anyhow::anyhow!("unexpected error: {other}")),
    }
    assert!(uow.recorded().is_empty());
    Ok(())
}

/// 412 + NO recorded row + the existing object has NO stored sha256 metadata => fail loud
/// `ChecksumConflict` (can't prove the object is ours; do not silently adopt it).
#[tokio::test]
async fn commit_already_exists_without_row_fails_loud_when_object_sha_missing() -> TestResult {
    let our_checksum = "6".repeat(64);
    let planned = sample_planned(b"{}".to_vec(), &our_checksum)?;
    let key = planned.object_key.clone();
    // Object present but with NO x-amz-meta-sha256, and no row.
    let writer = RecordingWriter::with_existing(&key, None);
    let uow = RecordingUow::default();
    let committer = BronzeCommitter::new();

    let error = committer
        .commit(&writer, &uow, planned)
        .await
        .err()
        .ok_or_else(|| anyhow::anyhow!("expected checksum conflict"))?;

    assert!(matches!(error, BronzeCommitError::ChecksumConflict { .. }));
    assert!(uow.recorded().is_empty());
    Ok(())
}
