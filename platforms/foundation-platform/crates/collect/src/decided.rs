//! What we decide ourselves, as a source of its own: a decision is in Bronze before any table or file says it, so one of
//! those that is lost is built again from what was decided.
//!
//! `perfectory__<dataset>` holds one kind of decision, a line each. No file of it changes or goes: a later decision is
//! another file, and which of two stands is their reader's to say.

use std::io::BufRead as _;

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use collection_application::ports::BronzeIngestUnitOfWork;
use collection_domain::{source_slug, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat};
pub use collection_infrastructure::PgBronzeIngestUnitOfWork as Ledger;
use flate2::read::MultiGzDecoder;
use foundation_outbox::{
    object_storage::{R2InventoryRequest, R2ObjectStorage},
    ObjectStorageService,
};
use foundation_shared_kernel::ids::SourceCatalogId;
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde_json::Value as JsonValue;
use uuid::Uuid;

use crate::bronze_line_objects::{JsonLinesWriter, LineObjects, Target};

/// Our own domain, as the naming registry has it (`config/naming.contract.json` providers).
const PROVIDER: &str = "perfectory.io";
/// What a decision's file is named, before the digest of its bytes.
const FILE: &str = "decision";
const FILES_AT_ONCE: usize = 16;

/// Writes `line`, decided `at`, as a file of `dataset` named by its bytes, and the ledger's row of it. Written again it is
/// the same file, which only gets the row an interrupted run did not write.
///
/// # Errors
/// The ledger or the store refuses.
pub async fn write<Uow, Storage>(
    ledger: &Uow,
    storage: &Storage,
    dataset: &str,
    line: &str,
    at: DateTime<Utc>,
) -> anyhow::Result<()>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let source = SourceCatalogEntry {
        id: SourceCatalogId::new(Uuid::new_v4()),
        slug: source_slug(PROVIDER, dataset)?,
        name: dataset.to_owned(),
        provider: PROVIDER.to_owned(),
        dataset_name: dataset.to_owned(),
        base_url: None,
        auth_kind: SourceAuthKind::NoAuth,
        payload_format: SourcePayloadFormat::Json,
        license_name: None,
        license_url: None,
        terms_url: None,
        collection_frequency: None,
        is_active: true,
        created_at: at,
        updated_at: at,
        version: 1,
    };
    let objects = LineObjects {
        source,
        operation: dataset,
        collected_at: at,
        file_id: Box::new(|_| FILE.to_owned()),
        content_qualified: true,
        params: Box::new(|| JsonValue::Null),
    };
    let target = Target::Live {
        uow: ledger,
        storage,
    };
    let mut writer = JsonLinesWriter::new(objects, target)?;
    writer.push_group(&[line]).await?;
    writer.finish().await?;
    Ok(())
}

/// Where the decisions of `dataset` lie, and nothing else its source may keep beside them.
fn files(dataset: &str) -> anyhow::Result<String> {
    let source = source_slug(PROVIDER, dataset)?;
    Ok(format!("bronze/source={source}/{FILE}--"))
}

/// Every line `dataset` holds, in no order. The store is asked and not the ledger, which may be the one that was lost.
///
/// # Errors
/// The store cannot be listed or read, or a file is none of [`write`]'s.
pub async fn read(storage: &R2ObjectStorage, dataset: &str) -> anyhow::Result<Vec<String>> {
    let prefix = files(dataset)?;
    let listed = storage
        .inventory_audit(R2InventoryRequest::new(Some(&prefix), None)?)
        .await?;
    let keys = listed.objects().iter().map(|object| object.key.clone());
    lines(storage, keys.collect()).await
}

/// The lines of the files at `keys`.
///
/// # Errors
/// As [`read`].
pub async fn lines<Storage>(storage: &Storage, keys: Vec<String>) -> anyhow::Result<Vec<String>>
where
    Storage: ObjectStorageService + ?Sized,
{
    let files: Vec<Vec<u8>> = stream::iter(keys)
        .map(|key| async move { storage.read_object_bytes(&key).await })
        .buffer_unordered(FILES_AT_ONCE)
        .try_collect()
        .await?;
    files
        .iter()
        .flat_map(|file| std::io::BufReader::new(MultiGzDecoder::new(file.as_slice())).lines())
        .collect::<Result<_, _>>()
        .context("a decision's file holds no gzip JSON Lines")
}

#[cfg(test)]
mod tests {
    use foundation_outbox::FileObjectStorage;

    use super::*;
    use crate::recording_ledger::RecordingLedger;

    const LINE: &str = r#"{"cltr_mng_no":"9999-1","row_state":"closed"}"#;

    #[tokio::test]
    async fn a_decision_is_one_file_and_one_row_however_often_it_is_written() -> anyhow::Result<()>
    {
        let root = tempfile::tempdir()?;
        let store = FileObjectStorage::new(root.path())?;
        let ledger = RecordingLedger::default();
        let at = DateTime::from_timestamp_millis(4_070_908_800_123).context("a time")?;
        for _ in 0..2 {
            write(&ledger, &store, "public_closing", LINE, at).await?;
        }
        let another = LINE.replace("closed", "removed");
        write(&ledger, &store, "public_closing", &another, at).await?;

        let objects = ledger.objects()?;
        let keys: Vec<String> = objects
            .iter()
            .map(|object| object.object_key.as_str().to_owned())
            .collect();
        assert_eq!(keys.len(), 2);
        let prefix = files("public_closing")?;
        assert_eq!(
            prefix,
            "bronze/source=perfectory__public_closing/decision--"
        );
        assert!(keys.iter().all(|key| key.starts_with(&prefix)));
        let mut read = lines(&store, keys).await?;
        read.sort();
        assert_eq!(read, [LINE, another.as_str()]);

        // What was decided is in the file alone.
        let rows = serde_json::to_string(&(ledger.sources()?, ledger.runs()?, &objects))?;
        assert!(!rows.contains("9999-1"));

        // A run that ended between the file and its row: the next one writes the row.
        let after = RecordingLedger::default();
        write(&after, &store, "public_closing", LINE, at).await?;
        assert_eq!(after.objects()?.len(), 1);
        Ok(())
    }
}
