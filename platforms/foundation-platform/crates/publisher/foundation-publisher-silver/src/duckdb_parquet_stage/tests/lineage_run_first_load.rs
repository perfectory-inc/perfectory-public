//! The lineage lane's run markers (`silver.parcel_lineage_run`, root ADR-0645 2026-12-09 addendum):
//! the first append into the empty table the first-load case table names (root ADR-0389), on a real
//! Iceberg table of its contract made by `empty_table` on the library's `MemoryCatalogBuilder` over
//! local files.

use super::*;

/// A marker of a run that made no row, staged by the query the lane stages, is the first append
/// into the empty table.
#[tokio::test(flavor = "multi_thread")]
async fn a_lineage_run_marker_is_the_first_append_into_the_empty_table() -> anyhow::Result<()> {
    let table = contract("silver.parcel_lineage_run")?;
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let (catalog, shape) = empty_table(root.path(), table).await?;
    let group = crate::parcel_lineage_stage::LineageGroup {
        from_snapshot_id: "synthetic__parcel-209906".to_owned(),
        to_snapshot_id: "synthetic__parcel-209909".to_owned(),
        from_date: "2099-06-01".to_owned(),
        to_date: "2099-09-01".to_owned(),
        from_sido: vec!["99".to_owned()],
        to_sido: vec!["99".to_owned()],
        from_start: true,
    };
    let (marker_id, query) = crate::parcel_lineage_stage::run_markers(
        &group,
        "parcel-lineage-synthetic",
        crate::parcel_lineage_stage::RULES_VERSION,
        chrono::Utc::now(),
        &std::collections::BTreeMap::from([("99".to_owned(), 0)]),
    )?;
    let file = stage.write(&shape, &query, &marker_id)?;
    let first = first_append(&catalog, table, file, &marker_id).await?;
    assert_eq!(first, (None, 1));
    Ok(())
}
