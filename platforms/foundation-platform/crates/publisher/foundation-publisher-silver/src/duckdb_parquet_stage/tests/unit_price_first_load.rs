//! The unit prices' first composition into the versions table on the Lakekeeper catalog (root ADR-0317
//! 2026-12-10 addendum): the lane appends each vintage's composition, so its first is a first append
//! into an empty table partitioned by vintage: a real Iceberg table of its contract, made by
//! `catalog_partitioned` on the library's `MemoryCatalogBuilder` over local files.

use super::*;

/// A vintage's unit price composition is the first append into the empty table (root ADR-0389; the
/// lane `silver_unit_official_price_versions_build`, root ADR-0317 2026-12-10 addendum): one file of
/// the vintage's partition, every row new.
#[tokio::test(flavor = "multi_thread")]
async fn a_unit_price_composition_is_the_first_append_into_the_empty_table() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let table = contract("silver.unit_official_price")?;
    let catalog = catalog_partitioned(
        &root.path().join("unit_official_price"),
        table,
        &[("vintage", Transform::Identity)],
    )
    .await?;
    let committer = LakehouseDataCommitter::new(Arc::clone(&catalog));
    let shape = committer.table_shape(table.table_name.as_str()).await?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let batch = "price:1|exclusive:2|vintage:209912".to_owned();
    let file = stage.write(
        &shape,
        &format!(
            "SELECT '99999-' || i AS mgm_bldrgst_pk, \
             '9999910100100' || lpad(CAST(i AS VARCHAR), 6, '0') AS pnu, '1' AS dong_name, \
             CAST(100 + i AS VARCHAR) AS ho_name, '20990101' AS base_date, \
             CAST(1000 * i AS BIGINT) AS price_won, '99' AS sido, '209912' AS vintage, \
             '{batch}' AS source_snapshot_id, 'record-' || i AS source_record_id, \
             to_timestamp(4099766400) AS ingested_at_utc, CAST(NULL AS VARCHAR) AS row_state \
             FROM range(12) t(i)"
        ),
        "composition-209912",
    )?;
    let (snapshot, parent, added) = appended(
        committer
            .append_at_head(
                DataAppend {
                    account: &RowAccount::changing(Unit::Rows, None),
                    table_name: table.table_name.as_str(),
                    contract: table,
                    files: std::slice::from_ref(&file),
                    batch: std::slice::from_ref(&batch),
                    already_ingested: &BTreeSet::new(),
                    summary: BTreeMap::new(),
                },
                None,
            )
            .await?,
    )?;
    assert_eq!(
        (parent, added),
        (None, 12),
        "the composition is the table's first commit"
    );
    let scanned = scan_snapshot_rows(table, &LocalFiles, &snapshot).await?;
    scanned.ensure_complete()?;
    assert_eq!(scanned.rows.len(), 12);
    Ok(())
}
