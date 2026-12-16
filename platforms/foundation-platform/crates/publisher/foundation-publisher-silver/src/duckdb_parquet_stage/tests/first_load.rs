//! The parts of a first-load test (root ADR-0389): one synthetic row of a contract, its table made
//! empty on the library's in-memory catalog, and the first append into it as a publisher Silver load
//! appends it. Every first-load test of the publisher's own writers uses them.

use super::*;

/// One synthetic row of `contract` (PNU under the synthetic 99999 code, 2099 times), every column
/// filled by its type.
pub(super) fn synthetic_row(contract: &LakehouseTableContract) -> anyhow::Result<String> {
    let columns = contract
        .columns
        .iter()
        .map(|column| {
            let value = match (column.name, column.logical_type) {
                ("pnu", _) => "'9999900000000000000'",
                (_, "string") => "'synthetic'",
                (_, "long") => "CAST(99001 AS BIGINT)",
                (_, "int") => "CAST(1 AS INTEGER)",
                (_, "double") => "CAST(1.5 AS DOUBLE)",
                (_, "decimal(18,2)") => "CAST(1.5 AS DECIMAL(18,2))",
                (_, "binary") => "CAST('synthetic' AS BLOB)",
                (_, "date") => "DATE '2099-01-01'",
                (_, "boolean") => "true",
                (_, "timestamp") => "to_timestamp(4071006245)",
                (_, other) => anyhow::bail!("this test has no value for {other}"),
            };
            Ok(format!("{value} AS {}", column.name))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(format!("SELECT {}", columns.join(", ")))
}

/// `file` appended as `object` into `table` while it is empty, as a publisher Silver load appends
/// it: a commit that records the object, pinned on the head the rows were compared against (none
/// yet). Returns the commit's parent and its added rows.
pub(super) async fn first_append(
    catalog: &Arc<dyn Catalog>,
    table: &'static LakehouseTableContract,
    file: StagedFile,
    object: &str,
) -> anyhow::Result<(Option<i64>, u64)> {
    let short = short_name(table)?;
    let object = object.to_owned();
    let (snapshot, parent, added) = appended(
        LakehouseDataCommitter::new(Arc::clone(catalog))
            .append_at_head(
                DataAppend {
                    account: &RowAccount::changing(Unit::Rows, None),
                    table_name: table.table_name.as_str(),
                    contract: table,
                    files: std::slice::from_ref(&file),
                    batch: std::slice::from_ref(&object),
                    already_ingested: &BTreeSet::new(),
                    summary: BTreeMap::new(),
                },
                None,
            )
            .await?,
    )?;
    // The table's own record of the commit: the publisher's snapshot scan reads no `double`
    // column, and some of these tables hold one.
    let loaded = catalog
        .load_table(&TableIdent::from_strs(["silver", short])?)
        .await?;
    let current = loaded
        .metadata()
        .current_snapshot()
        .context("a current snapshot")?;
    assert_eq!(current.snapshot_id(), snapshot.snapshot_id, "{short}");
    let recorded = &current.summary().additional_properties;
    assert_eq!(
        recorded["foundation.ingest-batch-objects"], object,
        "{short}"
    );
    Ok((parent, added))
}

pub(super) fn short_name(table: &LakehouseTableContract) -> anyhow::Result<&'static str> {
    Ok(table
        .table_name
        .as_str()
        .split_once('.')
        .context("namespace.table")?
        .1)
}

/// `table` created empty under `root`, and its write shape.
pub(super) async fn empty_table(
    root: &Path,
    table: &'static LakehouseTableContract,
) -> anyhow::Result<(Arc<dyn Catalog>, TableShape)> {
    let catalog = catalog_with(&root.join(short_name(table)?), table).await?;
    let shape = LakehouseDataCommitter::new(Arc::clone(&catalog))
        .table_shape(table.table_name.as_str())
        .await?;
    Ok((catalog, shape))
}
