use std::path::PathBuf;

use chrono::{DateTime, Utc};
use collection_application::{
    plan_public_data_bulk_file, PublicDataBulkFileIdentity, PublicDataBulkFilePlanInput,
};
use collection_domain::{
    IngestionRunStatus, IngestionTrigger, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat,
};
use foundation_outbox::FileObjectStorage;
use foundation_shared_kernel::ids::SourceCatalogId;
use serde_json::json;
use uuid::Uuid;

use super::{land_file, Landed, Landing};
use crate::recording_ledger::RecordingLedger;

const SLUG: &str = "jusogokr__electronic_map_base";

/// Lands one synthetic file in a store that takes no object: a file stands where its `bronze/`
/// folder would be.
async fn land_in_a_store_that_refuses(uow: &RecordingLedger) -> anyhow::Result<Landed> {
    let root: PathBuf = std::env::temp_dir().join(format!("land-file-{}", Uuid::new_v4()));
    let storage = FileObjectStorage::new(&root)?;
    std::fs::write(root.join("bronze"), b"not a folder")?;
    let at = DateTime::<Utc>::UNIX_EPOCH;
    let source = SourceCatalogEntry {
        id: SourceCatalogId::new(Uuid::new_v4()),
        slug: SLUG.to_owned(),
        name: "synthetic".to_owned(),
        provider: "synthetic".to_owned(),
        dataset_name: "synthetic".to_owned(),
        base_url: None,
        auth_kind: SourceAuthKind::Manual,
        payload_format: SourcePayloadFormat::Binary,
        license_name: None,
        license_url: None,
        terms_url: None,
        collection_frequency: None,
        is_active: true,
        created_at: at,
        updated_at: at,
        version: 1,
    };
    let landing = Landing {
        source: &source,
        trigger: IngestionTrigger::Manual,
        run_params: json!({}),
        records: Some(3),
        provider_file: None,
        at,
    };
    let landed = land_file(uow, &storage, landing, |run| {
        Ok(plan_public_data_bulk_file(PublicDataBulkFilePlanInput {
            source_slug: SLUG,
            ingest_date: at.date_naive(),
            ingestion_run_id: run,
            identity: PublicDataBulkFileIdentity {
                operation: "juso_electronic_map_base".to_owned(),
                provider_file_period: Some("2099-01".to_owned()),
                provider_snapshot_date: None,
                provider_file_id: "base-synthetic".to_owned(),
                provider_file_name: "synthetic.zip".to_owned(),
                provider_updated_at: None,
            },
            raw_payload: b"synthetic".to_vec(),
            content_type: "application/zip".to_owned(),
        })?)
    })
    .await;
    std::fs::remove_dir_all(&root)?;
    landed
}

#[tokio::test]
async fn a_file_the_store_refuses_ends_its_run_as_failed() -> anyhow::Result<()> {
    let uow = RecordingLedger::default();
    let Err(error) = land_in_a_store_that_refuses(&uow).await else {
        anyhow::bail!("the store takes no object");
    };
    let error = format!("{error:#}");
    assert!(error.contains("failed to commit bronze/"), "{error}");
    let (runs, completions) = (uow.runs()?, uow.completions()?);
    assert_eq!((runs.len(), completions.len()), (1, 1));
    assert_eq!(completions[0].id, runs[0].id);
    assert_eq!(completions[0].status, IngestionRunStatus::Failed);
    assert_eq!(completions[0].logical_records_seen, 0);
    assert_eq!(completions[0].objects_written, 0);
    assert_eq!(completions[0].error_message, Some(error));
    assert!(uow.objects()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_run_the_ledger_will_not_end_keeps_the_first_error() -> anyhow::Result<()> {
    let uow = RecordingLedger::refusing_to_end_runs();
    let Err(error) = land_in_a_store_that_refuses(&uow).await else {
        anyhow::bail!("the store takes no object");
    };
    let error = format!("{error:#}");
    assert!(error.contains("failed to commit bronze/"), "{error}");
    assert!(error.contains("synthetic ledger outage"), "{error}");
    Ok(())
}
