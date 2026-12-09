//! The industrial-complex boundary Silver table's first load (root ADR-0389). It moved from the host's
//! Spark job to the publisher's `DuckDB` load on AWS in the polygon edit-folding switch (W135, root
//! ADR-0618 addendum 6), so it needs the first append into its empty table that the first-load case
//! table names: a real Iceberg table of its contract, made by `empty_table` on the library's
//! `MemoryCatalogBuilder` over local files, and a first commit with no parent.

use super::*;

/// The industrial-complex boundary Silver load's first file into its empty table (root ADR-0389), as
/// `run-complex-boundary-release` appends it on AWS (W135).
#[tokio::test(flavor = "multi_thread")]
async fn a_complex_boundary_file_is_the_first_append_into_the_empty_table() -> anyhow::Result<()> {
    let table = contract("silver.industrial_complex_boundary")?;
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let (catalog, shape) = empty_table(root.path(), table).await?;
    let file = stage.write(&shape, &synthetic_row(table)?, "complex-boundary-first")?;
    let object = "bronze/source=synthetic/complex-boundary-20990102t030405z.zip";
    let first = first_append(&catalog, table, file, object).await?;
    assert_eq!(first, (None, 1));
    Ok(())
}
