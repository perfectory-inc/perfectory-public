//! The 법정동 code tables' first loads (root ADR-0389). Both became Silver tables in the root switch
//! (root ADR-0635), so each needs the first append into its empty table that the first-load case table
//! names: a real Iceberg table of its contract, made by `empty_table` on the library's
//! `MemoryCatalogBuilder` over local files, and a first commit with no parent.

use super::*;

/// The 법정동 code table's first snapshot into its empty table (root ADR-0389; a Silver table since
/// the root switch, ADR-0635), as `run-legal-dong-code-snapshot-silver` appends it: a commit that
/// records the collected table file.
#[tokio::test(flavor = "multi_thread")]
async fn a_legal_dong_code_table_is_the_first_append_into_the_empty_table() -> anyhow::Result<()> {
    let table = contract("silver.legal_dong_code")?;
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let (catalog, shape) = empty_table(root.path(), table).await?;
    let file = stage.write(&shape, &synthetic_row(table)?, "legal-dong-code-first")?;
    let object = "bronze/source=synthetic/legal-dong-code-20990102t030405z.txt";
    let first = first_append(&catalog, table, file, object).await?;
    assert_eq!(first, (None, 1));
    Ok(())
}

/// The 법정동 pairing's first changes into the empty change table (root ADR-0389; a Silver table
/// since the root switch, ADR-0635), as `append-legal-dong-code-changes` appends them in the
/// lineage stewardship lane: a commit that records the pairing run's unit.
#[tokio::test(flavor = "multi_thread")]
async fn a_legal_dong_pairing_is_the_first_append_into_the_empty_change_table() -> anyhow::Result<()>
{
    let table = contract("silver.legal_dong_code_change")?;
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let (catalog, shape) = empty_table(root.path(), table).await?;
    let file = stage.write(
        &shape,
        &synthetic_row(table)?,
        "legal-dong-code-change-first",
    )?;
    let first = first_append(&catalog, table, file, "synthetic-pairing").await?;
    assert_eq!(first, (None, 1));
    Ok(())
}
