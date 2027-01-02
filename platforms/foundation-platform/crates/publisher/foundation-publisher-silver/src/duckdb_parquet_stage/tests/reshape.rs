//! A column the reconciler adds is read through a pinned head only once the head's rows have a
//! snapshot under the new schema (`lakehouse_data_commit::reshape_start`, committed by the
//! reconciler as `Reshape::body`). `DuckDB` reads a pinned snapshot under the schema it was written
//! with, and a schema commit makes no snapshot: on 2026-12-18 the first build of
//! `silver.industrial_complex__current` pinned the head of 12-15 and found no `hierarchy_level`.
//! The commit is applied here by iceberg-rust's own metadata builder, as the catalog applies it.

use foundation_publisher_core::lakehouse_data_commit::{recolumned, reshape_start};
use iceberg::{
    spec::{Schema, TableMetadata, TableMetadataBuilder, MAIN_BRANCH},
    table::Table,
    transaction::{AddColumn, ApplyTransactionAction, Transaction},
    TableUpdate,
};

use super::*;

const ADDED: &str = "w_reshape_probe";

/// `SELECT count(*), count(column)` of `metadata`'s table pinned at `snapshot`, or `DuckDB`'s refusal.
fn pinned_count(
    duckdb: &duckdb::Connection,
    metadata: &str,
    snapshot: i64,
    column: &str,
) -> Result<(i64, i64), duckdb::Error> {
    duckdb.query_row(
        &format!(
            "SELECT count(*), count({column}) FROM iceberg_scan('{}', snapshot_from_id => {snapshot})",
            local(metadata)
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// `metadata` after `updates` (the REST spec's), as the catalog applies them.
fn after(metadata: &TableMetadata, updates: &serde_json::Value) -> anyhow::Result<TableMetadata> {
    let mut builder = TableMetadataBuilder::new_from_metadata(metadata.clone(), None);
    for update in updates.as_array().context("the commit's updates")? {
        builder = serde_json::from_value::<TableUpdate>(update.clone())?.apply(builder)?;
    }
    Ok(builder.build()?.metadata)
}

/// `metadata` written beside `table`'s own, as a table.
fn table_of(table: &Table, metadata: TableMetadata, name: &str) -> anyhow::Result<Table> {
    let at = format!(
        "{}/metadata/99999-{name}.metadata.json",
        metadata.location().trim_end_matches('/')
    );
    std::fs::write(local(&at), serde_json::to_vec(&metadata)?)?;
    Ok(Table::builder()
        .metadata(metadata)
        .identifier(table.identifier().clone())
        .file_io(table.file_io().clone())
        .metadata_location(at)
        .runtime(iceberg::Runtime::current())
        .build()?)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_column_added_after_the_head_is_read_through_its_pin_once_the_head_is_reshaped(
) -> anyhow::Result<()> {
    let lineage = Lineage::new().await?;
    // The stage owns the staged file's folder: it lives until the append has read the file.
    let written_by = lineage.stage()?;
    let rows = written_by.write(&lineage.shape, &lineage_rows("run-a", 0, 500), "run-a")?;
    let (head, _, _) = appended(lineage.append(&[rows], "run-a", &[]).await?)?;
    let ident = TableIdent::from_strs(["silver", "parcel_lineage"])?;
    let written = lineage.catalog.load_table(&ident).await?;
    assert!(
        reshape_start(&written, MAIN_BRANCH).await?.is_none(),
        "a head under the current schema"
    );

    let transaction = Transaction::new(&written);
    let evolved = transaction
        .update_schema()
        .add_column(AddColumn::optional(
            ADDED,
            Type::Primitive(PrimitiveType::String),
        ))
        .apply(transaction)?
        .commit(lineage.catalog.as_ref())
        .await?;
    let duckdb = reader()?;
    let evolved_at = evolved.metadata_location().context("a metadata file")?;
    let refused = pinned_count(&duckdb, evolved_at, head.snapshot_id, ADDED)
        .err()
        .context("the pinned head does not hold the added column")?;
    assert!(refused.to_string().contains(ADDED), "{refused}");

    let reshape = reshape_start(&evolved, MAIN_BRANCH)
        .await?
        .context("the head was written under an older schema")?;
    assert_eq!(reshape.start.parent_snapshot_id, head.snapshot_id);
    assert_eq!(
        reshape.start.schema_id,
        evolved.metadata().current_schema_id()
    );
    assert_eq!(reshape.totals["total-records"], "500");
    let reshaped = after(evolved.metadata(), &reshape.body()["updates"])?;
    let reshaped = table_of(&evolved, reshaped, "reshaped")?;
    let reshaped_at = reshaped.metadata_location().context("a metadata file")?;
    assert_eq!(
        pinned_count(&duckdb, reshaped_at, reshape.start.snapshot_id, ADDED)?,
        (500, 0),
        "the head's rows, the added column empty"
    );
    assert!(
        reshape_start(&reshaped, MAIN_BRANCH).await?.is_none(),
        "reshaped once"
    );
    Ok(())
}

/// A contract that loses two columns every row holds a value of: the rows written before are all read under the columns
/// left, and the snapshot before the change still gives the two, which is the way back for as long as it is kept.
#[tokio::test(flavor = "multi_thread")]
async fn the_rows_written_before_two_required_columns_go_are_read_after_it() -> anyhow::Result<()> {
    const GONE: [&str; 2] = ["relation", "rules_version"];
    let lineage = Lineage::new().await?;
    let written_by = lineage.stage()?;
    let rows = written_by.write(&lineage.shape, &lineage_rows("run-a", 0, 500), "run-a")?;
    let (head, _, _) = appended(lineage.append(&[rows], "run-a", &[]).await?)?;
    let ident = TableIdent::from_strs(["silver", "parcel_lineage"])?;
    let written = lineage.catalog.load_table(&ident).await?;

    let columns = written.metadata().current_schema().as_struct().fields();
    let (gone, left): (Vec<_>, Vec<_>) = columns
        .iter()
        .cloned()
        .partition(|field| GONE.contains(&field.name.as_str()));
    assert!(gone.len() == 2 && gone.iter().all(|field| field.required));
    let fewer = Schema::builder().with_fields(left).build()?;
    let change = recolumned(&written, lineage.contract.table_name, fewer)?;
    let fewer = after(
        written.metadata(),
        &serde_json::Value::Array(change.updates),
    )?;
    let fewer = table_of(&written, fewer, "fewer")?;
    let reshape = reshape_start(&fewer, MAIN_BRANCH)
        .await?
        .context("the head was written under the older schema")?;
    let reshaped = after(fewer.metadata(), &reshape.body()["updates"])?;
    let reshaped = table_of(&fewer, reshaped, "reshaped")?;

    let duckdb = reader()?;
    let at = reshaped.metadata_location().context("a metadata file")?;
    let now = reshape.start.snapshot_id;
    assert_eq!(
        pinned_count(&duckdb, at, now, "successor_pnu")?,
        (500, 500),
        "every row written before"
    );
    for column in GONE {
        let refused = pinned_count(&duckdb, at, now, column)
            .err()
            .context("the column is gone")?;
        assert!(refused.to_string().contains(column), "{refused}");
        assert_eq!(
            pinned_count(&duckdb, at, head.snapshot_id, column)?,
            (500, 500),
            "{column} in the snapshot before"
        );
    }
    Ok(())
}

/// The reconciler starts a rebuild before it renames the table's columns: the branch's head is read under the new name
/// once it is reshaped as `main`'s is, keeps the rows it holds, and `main` stays where it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_rebuilds_branch_started_before_a_rename_is_read_under_the_new_name() -> anyhow::Result<()>
{
    const BRANCH: &str = "rebuild-one-row-a-relation";
    let lineage = Lineage::new().await?;
    let written_by = lineage.stage()?;
    let rows = written_by.write(&lineage.shape, &lineage_rows("run-a", 0, 500), "run-a")?;
    let (head, _, _) = appended(lineage.append(&[rows], "run-a", &[]).await?)?;
    let ident = TableIdent::from_strs(["silver", "parcel_lineage"])?;
    let written = lineage.catalog.load_table(&ident).await?;

    let mut renamed = serde_json::to_value(written.metadata().current_schema().as_ref())?;
    for field in renamed["fields"].as_array_mut().context("the columns")? {
        if field["name"] == "successor_pnu" {
            field["name"] = "successor_number".into();
        }
    }
    let renamed: Schema = serde_json::from_value(renamed)?;
    let metadata = after(
        written.metadata(),
        &serde_json::json!([
            {"action": "set-snapshot-ref", "ref-name": BRANCH, "type": "branch", "snapshot-id": head.snapshot_id},
            {"action": "add-schema", "schema": renamed},
            {"action": "set-current-schema", "schema-id": -1}
        ]),
    )?;
    let table = table_of(&written, metadata, "renamed")?;
    let duckdb = reader()?;
    let at = table.metadata_location().context("a metadata file")?;
    let refused = pinned_count(&duckdb, at, head.snapshot_id, "successor_number")
        .err()
        .context("the branch's head does not hold the new name")?;
    assert!(
        refused.to_string().contains("successor_number"),
        "{refused}"
    );

    let reshape = reshape_start(&table, BRANCH)
        .await?
        .context("the branch's head was written under the older schema")?;
    let reshaped = after(table.metadata(), &reshape.body()["updates"])?;
    let reshaped = table_of(&table, reshaped, "reshaped")?;
    let at = reshaped.metadata_location().context("a metadata file")?;
    assert_eq!(
        pinned_count(&duckdb, at, reshape.start.snapshot_id, "successor_number")?,
        (500, 500),
        "the branch's rows, under the new name"
    );
    let head_of = |branch| {
        reshaped
            .metadata()
            .snapshot_for_ref(branch)
            .map(|snapshot| snapshot.snapshot_id())
    };
    assert_eq!(head_of(MAIN_BRANCH), Some(head.snapshot_id));
    assert_eq!(head_of(BRANCH), Some(reshape.start.snapshot_id));
    assert!(
        reshape_start(&reshaped, BRANCH).await?.is_none(),
        "reshaped once"
    );
    assert!(
        reshape_start(&reshaped, "rebuild-none").await?.is_none(),
        "a table with no such branch"
    );
    Ok(())
}
