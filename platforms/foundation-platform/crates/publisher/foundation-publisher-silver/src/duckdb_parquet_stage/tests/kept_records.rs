//! The batch record outlives the summary that Iceberg's own `expire_snapshots` removes (root ADR-0624
//! P3, ADR-0631): a commit writes its own record as a table property, and copies the record of every
//! earlier commit of `main` that has none.
//!
//! What this prevents: the re-run guard reads the record from the summaries of `main` (and the
//! copies); expiry removes the snapshots older than 30 days with their summaries (measured on R2's
//! managed expiry, 2026-11-12), so a table whose record lived only in summaries would owe every
//! expired object again and load it twice. The ILIS and sale notice tables were committed per object
//! before the copies existed.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn an_append_keeps_its_record_and_copies_the_earlier_ones() -> anyhow::Result<()> {
    let table = contract("silver.parcel_number_change_history")?;
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let (catalog, shape) = empty_table(root.path(), table).await?;
    let committer = LakehouseDataCommitter::new(Arc::clone(&catalog));
    let none = BTreeSet::new();

    // Planted: a commit made before the copies existed records its object in its summary only.
    let early = stage.write(&shape, &synthetic_row(table)?, "record-early")?;
    let early_object = "object-early".to_owned();
    let (first, _, _) = appended(
        committer
            .append_at_head(release_append(table, &early, &early_object, &none), None)
            .await?,
    )?;

    let later = stage.write(&shape, &synthetic_row(table)?, "record-later")?;
    let later_object = "object-later".to_owned();
    appended(
        committer
            .append_at_head_keeping_record(
                release_append(table, &later, &later_object, &none),
                Some(first.snapshot_id),
            )
            .await?,
    )?;
    let loaded = catalog
        .load_table(&TableIdent::from_strs(["silver", short_name(table)?])?)
        .await?;
    let copies = loaded
        .metadata()
        .properties()
        .iter()
        .filter(|(key, _)| key.starts_with("foundation.ingest-batch-objects."))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        copies
            .get(&format!(
                "foundation.ingest-batch-objects.{}",
                first.snapshot_id
            ))
            .map(String::as_str),
        Some("object-early"),
        "the earlier commit's record, named by its snapshot"
    );
    assert_eq!(
        copies
            .values()
            .filter(|value| *value == "object-later")
            .count(),
        1,
        "its own record, once"
    );
    assert_eq!(copies.len(), 2);
    Ok(())
}
