//! Tests for the industrial-complex Gold profile export.

use std::path::PathBuf;

use serde_json::{json, Map as JsonMap, Value as JsonValue};

use super::{
    complex_index, export_entry, parse_max_concurrency, profile_document,
    write_artifact_create_only, ProfileExportConfig, ProfileOutput, ProfileOutputConfig,
};
use foundation_shared_kernel::ObjectUrlTemplate;
use profile_document::GoldSnapshotProvenance;

fn temporary_root(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "foundation-platform-gold-profile-{label}-{}",
        uuid::Uuid::now_v7()
    ))
}

// Snapshot ids here sit in the repository-reserved synthetic namespace
// (`scripts/guard/public-fixture-safety.py`), not the production values: a real Iceberg
// snapshot id is a 19-digit integer and is indistinguishable by shape from a parcel number.
// The production snapshot this command was proven against is recorded in root ADR-0036.
fn provenance() -> GoldSnapshotProvenance {
    GoldSnapshotProvenance {
        table: "gold.complex_catalog".to_owned(),
        iceberg_snapshot_id: "999990000000000001".to_owned(),
        metadata_location:
            "s3://foundation-platform-lakehouse-prod/__r2_data_catalog/t/metadata/00001.metadata.json"
                .to_owned(),
        manifest_list_location:
            "s3://foundation-platform-lakehouse-prod/__r2_data_catalog/t/metadata/snap-1.avro"
                .to_owned(),
    }
}

fn row() -> JsonMap<String, JsonValue> {
    let JsonValue::Object(map) = json!({
        "complex_id": "0196e7e0-3c20-7000-8000-100000000002",
        "official_complex_code": "446400",
        "name": "fixture complex",
        "kind": "general",
        "status": "active",
        "sido_code": "41",
        "sigungu_code": JsonValue::Null,
        "address_text": "fixture address",
        "official_area_sqm": "1234.56",
        "calculated_area_sqm": JsonValue::Null,
        "parcel_count": 0,
        "boundary_object_key": JsonValue::Null,
        "source_snapshot_id": "vworldkr__industrial_complex_profile-202506",
        "iceberg_snapshot_id": "999990000000000003",
        "published_at_utc": "2026-08-18T00:00:00Z"
    }) else {
        unreachable!("fixture literal is an object")
    };
    map
}

fn config(root: PathBuf) -> anyhow::Result<ProfileExportConfig> {
    Ok(ProfileExportConfig {
        output: ProfileOutputConfig::Local { root },
        profile_url_template: Some(ObjectUrlTemplate::parse(
            "https://lakehouse.example.com/{object_key}",
        )?),
        expected_row_count: None,
        max_concurrency: 1,
        summary_path: None,
        rebuild: None,
    })
}

#[tokio::test]
async fn re_running_the_same_snapshot_reuses_the_identical_object() -> anyhow::Result<()> {
    let root = temporary_root("idempotent");
    let output = ProfileOutput::open(&ProfileOutputConfig::Local { root: root.clone() })?;
    let artifact = profile_document::build(&provenance(), &row())?;

    let created = write_artifact_create_only(&output, &artifact).await?;
    let recreated = write_artifact_create_only(&output, &artifact).await?;

    std::fs::remove_dir_all(&root)?;
    assert!(created, "first create-only write did not create the object");
    assert!(
        !recreated,
        "second create-only write reported a fresh create instead of reusing stored bytes"
    );
    Ok(())
}

#[tokio::test]
async fn a_colliding_key_with_different_bytes_fails_instead_of_overwriting() -> anyhow::Result<()> {
    let root = temporary_root("collision");
    let output = ProfileOutput::open(&ProfileOutputConfig::Local { root: root.clone() })?;
    let artifact = profile_document::build(&provenance(), &row())?;
    write_artifact_create_only(&output, &artifact).await?;

    let mut different = artifact.clone();
    different.body = b"{\"schema_version\":\"other\"}\n".to_vec();
    let result = write_artifact_create_only(&output, &different).await;

    let stored = std::fs::read(
        root.join("serving/industrial_complex/profile")
            .join(format!("{}.json", artifact.artifact_id)),
    )?;
    std::fs::remove_dir_all(&root)?;
    assert!(
        result.is_err(),
        "a differing object was silently overwritten"
    );
    assert_eq!(stored, artifact.body, "stored bytes were replaced");
    Ok(())
}

#[test]
fn export_entries_carry_the_pointer_publish_inputs() -> anyhow::Result<()> {
    let provenance = provenance();
    let row = row();
    let artifact = profile_document::build(&provenance, &row)?;

    let entry = export_entry(
        &config(temporary_root("entry"))?,
        &provenance,
        &row,
        &artifact,
        true,
    )?;

    assert_eq!(entry.current_version, artifact.artifact_id.to_string());
    assert_eq!(entry.profile_object_key, artifact.object_key);
    assert_eq!(
        entry.profile_url,
        Some(format!(
            "https://lakehouse.example.com/{}",
            artifact.object_key
        ))
    );
    assert_eq!(entry.profile_row_count, 1);
    assert_eq!(entry.profile_checksum_sha256, artifact.checksum_sha256);
    assert_eq!(
        entry.source_snapshot_id,
        "vworldkr__industrial_complex_profile-202506"
    );
    // The scanned Gold snapshot, not the `iceberg_snapshot_id` column the projection job wrote.
    assert_eq!(entry.iceberg_snapshot_id, "999990000000000001");
    assert_eq!(entry.published_at_utc, "2026-08-18T00:00:00Z");
    Ok(())
}

/// Producing the artifact must not wait on a serving hostname; pointing at it must not proceed
/// without one (root ADR-0037). Without a template the entry simply carries no URL.
#[test]
fn an_export_without_an_address_template_still_produces_the_artifact() -> anyhow::Result<()> {
    let provenance = provenance();
    let row = row();
    let artifact = profile_document::build(&provenance, &row)?;
    let mut config = config(temporary_root("no-template"))?;
    config.profile_url_template = None;

    let entry = export_entry(&config, &provenance, &row, &artifact, true)?;

    assert_eq!(entry.profile_url, None);
    assert_eq!(entry.profile_object_key, artifact.object_key);
    Ok(())
}

#[test]
fn export_concurrency_is_explicitly_bounded() -> anyhow::Result<()> {
    assert_eq!(parse_max_concurrency("1")?, 1);
    assert_eq!(parse_max_concurrency("32")?, 32);
    assert!(parse_max_concurrency("0").is_err());
    assert!(parse_max_concurrency("33").is_err());
    Ok(())
}

/// A version of [`row`] in the catalog's versions table: the same content and the table's own
/// columns.
fn version(
    complex_id: &str,
    version_seq: i64,
    row_state: Option<&str>,
) -> JsonMap<String, JsonValue> {
    let mut row = row();
    row.insert("complex_id".to_owned(), json!(complex_id));
    row.insert(
        "row_digest".to_owned(),
        json!(format!("digest-{version_seq}")),
    );
    row.insert("version_seq".to_owned(), json!(version_seq));
    row.insert(
        "row_state".to_owned(),
        row_state.map_or(JsonValue::Null, |state| json!(state)),
    );
    row
}

/// The export reads the catalog's current rows by the contract's rule, with the replaced table's
/// columns only: the newest version of a complex is its row, a complex whose newest version is a
/// removal is gone, and a row's content hash is the one its profile had before the takeover.
#[test]
fn the_export_reads_the_current_rows_with_the_catalog_s_columns() -> anyhow::Result<()> {
    let (kept, removed) = (
        "0196e7e0-3c20-7000-8000-100000000002",
        "0196e7e0-3c20-7000-8000-100000000003",
    );
    let mut older = version(kept, 1, None);
    older.insert("name".to_owned(), json!("fixture complex, before"));
    let rows = vec![
        older,
        version(kept, 2, None),
        version(removed, 1, None),
        version(removed, 2, Some("removed")),
    ];
    let current = crate::complex_catalog_current::current_rows(&rows)?;
    assert_eq!(current.len(), 1);
    assert_eq!(current[0], row());
    assert_eq!(
        complex_index::content_sha256(&current[0])?,
        complex_index::content_sha256(&row())?
    );
    Ok(())
}

#[test]
fn the_launch_check_holds_each_gold_complex_of_the_sido_to_its_served_entry() -> anyhow::Result<()>
{
    let served_row = row();
    let content =
        complex_index::content_sha256(&super::document_facts::content_row(&served_row, None))?;
    let mut gone =
        complex_index::entry(&served_row, "serving/k1.json".to_owned(), content.clone())?;
    gone.complex_id = "0196e7e0-3c20-7000-8000-100000000009".to_owned();
    let index = complex_index::IndexDocument {
        schema_version: "synthetic".to_owned(),
        schema_revision: None,
        generation: 1,
        source: complex_index::IndexSource {
            table: "gold.complex_catalog".to_owned(),
            iceberg_snapshot_id: "999990000000000001".to_owned(),
        },
        complexes: vec![complex_index::entry(
            &served_row,
            "serving/k1.json".to_owned(),
            content,
        )?],
    };
    let facts = std::collections::HashMap::new();
    let held = super::verify::compare(&index, std::slice::from_ref(&served_row), &facts, "41")?;
    assert_eq!((held.compared, held.equal, held.gone), (1, 1, 0));
    assert_eq!(
        super::verify::compare(&index, std::slice::from_ref(&served_row), &facts, "11")?.compared,
        0,
        "another 시도"
    );

    let mut renamed = served_row.clone();
    renamed.insert("name".to_owned(), json!("fixture complex renamed"));
    let changed = super::verify::compare(&index, &[renamed], &facts, "41")?;
    assert_eq!(
        (changed.compared, changed.equal),
        (1, 0),
        "a Gold row the index does not serve as it is"
    );

    let mut stale = index.clone();
    stale.complexes.push(gone);
    let extra = super::verify::compare(&stale, &[served_row], &facts, "41")?;
    assert_eq!(
        (extra.equal, extra.gone),
        (1, 1),
        "a served complex Gold no longer holds"
    );
    Ok(())
}
