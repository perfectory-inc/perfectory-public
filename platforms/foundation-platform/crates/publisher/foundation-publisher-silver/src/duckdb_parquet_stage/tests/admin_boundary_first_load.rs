//! The administrative boundary Silver table's first load (root ADR-0389). It moved from the host's
//! Spark handoff (`administrative_boundaries_handoff_to_silver.py`, deleted with the host, W136) to the
//! AWS lane `admin_boundary_release` (`run-administrative-boundary`, B4c of the Basin move), so it needs
//! the first append into its empty table that the first-load case table names: a real Iceberg table of
//! its contract, made by `empty_table` on the library's `MemoryCatalogBuilder` over local files, and a
//! first commit with no parent.

use super::*;

/// One round of the 읍면동 boundaries into the empty administrative boundary table (root ADR-0389), as
/// `run-administrative-boundary` appends it on AWS.
#[tokio::test(flavor = "multi_thread")]
async fn an_admin_boundary_round_is_the_first_append_into_the_empty_table() -> anyhow::Result<()> {
    let table = contract("silver.administrative_boundary")?;
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let (catalog, shape) = empty_table(root.path(), table).await?;
    let file = stage.write(&shape, &synthetic_row(table)?, "admin-boundary-first")?;
    let object = "bronze/source=synthetic/admin-boundary-20990102t030405z.zip";
    let first = first_append(&catalog, table, file, object).await?;
    assert_eq!(first, (None, 1));
    Ok(())
}
