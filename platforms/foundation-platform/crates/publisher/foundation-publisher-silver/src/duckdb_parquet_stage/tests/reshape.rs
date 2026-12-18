//! A column the reconciler adds is read through a pinned head only once the head's rows have a
//! snapshot under the new schema (`lakehouse_data_commit::reshape_start`, committed by the
//! reconciler as `Reshape::body`). `DuckDB` reads a pinned snapshot under the schema it was written
//! with, and a schema commit makes no snapshot: on 2026-12-18 the first build of
//! `silver.industrial_complex__current` pinned the head of 12-15 and found no `hierarchy_level`.
//! The commit is applied here by iceberg-rust's own metadata builder, as the catalog applies it.

use foundation_publisher_core::lakehouse_data_commit::reshape_start;
use iceberg::{
    spec::TableMetadataBuilder,
    table::Table,
    transaction::{AddColumn, ApplyTransactionAction, Transaction},
    TableUpdate,
};

use super::*;

const ADDED: &str = "w_reshape_probe";

fn local(location: &str) -> &str {
    location.strip_prefix("file://").unwrap_or(location)
}

/// `SELECT count(*), count(ADDED)` of `metadata`'s table pinned at `snapshot`, or `DuckDB`'s refusal.
fn pinned_count(
    duckdb: &duckdb::Connection,
    metadata: &str,
    snapshot: i64,
) -> Result<(i64, i64), duckdb::Error> {
    duckdb.query_row(
        &format!(
            "SELECT count(*), count({ADDED}) FROM iceberg_scan('{}', snapshot_from_id => {snapshot})",
            local(metadata)
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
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
        reshape_start(&written).await?.is_none(),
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
    // A reader of the warehouse's files, which a stage (its own folder only) may not open.
    let duckdb = duckdb::Connection::open_in_memory()?;
    duckdb.execute_batch("INSTALL avro; LOAD avro; INSTALL iceberg; LOAD iceberg;")?;
    let evolved_at = evolved.metadata_location().context("a metadata file")?;
    let refused = pinned_count(&duckdb, evolved_at, head.snapshot_id)
        .err()
        .context("the pinned head does not hold the added column")?;
    assert!(refused.to_string().contains(ADDED), "{refused}");

    let reshape = reshape_start(&evolved)
        .await?
        .context("the head was written under an older schema")?;
    assert_eq!(reshape.start.parent_snapshot_id, head.snapshot_id);
    assert_eq!(
        reshape.start.schema_id,
        evolved.metadata().current_schema_id()
    );
    assert_eq!(reshape.totals["total-records"], "500");
    assert!(!reshape.moves_current_mark);
    let mut builder = TableMetadataBuilder::new_from_metadata(
        evolved.metadata().clone(),
        Some(evolved_at.to_owned()),
    );
    for update in reshape.body()["updates"]
        .as_array()
        .context("the commit's updates")?
    {
        builder = serde_json::from_value::<TableUpdate>(update.clone())?.apply(builder)?;
    }
    let reshaped = builder.build()?.metadata;
    let reshaped_at = format!(
        "{}/metadata/99999-reshaped.metadata.json",
        reshaped.location().trim_end_matches('/')
    );
    std::fs::write(local(&reshaped_at), serde_json::to_vec(&reshaped)?)?;
    assert_eq!(
        pinned_count(&duckdb, &reshaped_at, reshape.start.snapshot_id)?,
        (500, 0),
        "the head's rows, the added column empty"
    );

    let after = Table::builder()
        .metadata(reshaped)
        .identifier(ident)
        .file_io(evolved.file_io().clone())
        .metadata_location(reshaped_at)
        .runtime(iceberg::Runtime::current())
        .build()?;
    assert!(reshape_start(&after).await?.is_none(), "reshaped once");
    Ok(())
}
