//! A change of a table's contract is up to five commits, and a deploy may stop between any two. The next run then ends
//! in the table an unstopped one makes. The commits are applied here by iceberg-rust's own metadata builder, as the
//! catalog applies them.

use iceberg::{
    memory::{MemoryCatalogBuilder, MEMORY_CATALOG_WAREHOUSE},
    spec::{DataContentType, DataFileBuilder, DataFileFormat, Struct},
    CatalogBuilder, TableUpdate,
};
use lakehouse_domain::LakehouseColumn;

use super::*;

const BRANCH: &str = "rebuild-synthetic";
const ROWS: u64 = 5;

/// Whether `column` is one `contract` orders its rows by and a row may leave empty: a table may be without it.
fn may_be_new(contract: &LakehouseTableContract, column: &LakehouseColumn) -> bool {
    !column.required && contract.sort_order.contains(&column.name)
}

/// `contract` as it was: two more columns, a required one between the others and one after them its rows are in the
/// order of, those not divided, and none of the columns that may be new.
fn as_it_was(contract: &LakehouseTableContract) -> LakehouseTableContract {
    let more = |name, required| LakehouseColumn {
        name,
        logical_type: "string",
        required,
    };
    let mut columns = contract.columns.to_vec();
    columns.retain(|column| !may_be_new(contract, column));
    columns.insert(columns.len() / 2, more("w_dropped_between", true));
    columns.push(more("w_dropped_last", false));
    LakehouseTableContract {
        columns: columns.leak(),
        partition_spec: &[],
        sort_order: &["w_dropped_last"],
        ..*contract
    }
}

/// `table` after a commit of `updates`.
fn after(table: &Table, updates: Value) -> anyhow::Result<Table> {
    let mut metadata = table.metadata().clone().into_builder(None);
    for update in serde_json::from_value::<Vec<TableUpdate>>(updates)? {
        metadata = update.apply(metadata)?;
    }
    Ok(Table::builder()
        .metadata(metadata.build()?.metadata)
        .identifier(table.identifier().clone())
        .file_io(table.file_io().clone())
        .runtime(iceberg::Runtime::current())
        .build()?)
}

/// `contract`'s table with rows on `main` and on a rebuild's branch, both written before the contract changed.
async fn written_before(
    committer: &LakehouseDataCommitter,
    catalog: &dyn Catalog,
    contract: &LakehouseTableContract,
) -> anyhow::Result<Table> {
    committer
        .create_table_if_absent(&as_it_was(contract))
        .await?;
    let made = catalog
        .load_table(&TableIdent::from_strs(contract.table_name.split('.'))?)
        .await?;
    let spec = made.metadata().default_partition_spec();
    let file = DataFileBuilder::default()
        .content(DataContentType::Data)
        .file_path(format!("{}/data/rows.parquet", made.metadata().location()))
        .file_format(DataFileFormat::Parquet)
        .file_size_in_bytes(1)
        .record_count(ROWS)
        .partition_spec_id(spec.spec_id())
        .partition(spec.fields().iter().map(|_| None).collect::<Struct>())
        .build()?;
    let transaction = Transaction::new(&made);
    let filled = transaction
        .fast_append()
        .add_data_files([file])
        .apply(transaction)?
        .commit(catalog)
        .await?;
    let head = filled.metadata().current_snapshot_id();
    after(
        &filled,
        json!([{"action": "set-snapshot-ref", "ref-name": BRANCH, "type": "branch", "snapshot-id": head}]),
    )
}

/// `table` after each commit a run makes on it, the last one with nothing left to do.
async fn run_on(table: &Table, contract: &LakehouseTableContract) -> anyhow::Result<Vec<Table>> {
    let mut states = vec![table.clone()];
    while let Some(step) =
        next_step(&states[states.len() - 1], contract, None, Some(BRANCH)).await?
    {
        ensure!(states.len() <= MOST_STEPS, "more steps than a run takes");
        let updates = match step {
            // `IcebergRestCatalog::set_current_schema`'s.
            Step::Columns(schema, ..) => json!([
                {"action": "add-schema", "schema": schema},
                {"action": "set-current-schema", "schema-id": -1}
            ]),
            Step::Layout(change) => Value::from(change.updates),
            Step::Rows(reshape) => reshape.body()["updates"].take(),
        };
        states.push(after(&states[states.len() - 1], updates)?);
    }
    Ok(states)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_stopped_after_any_commit_is_ended_by_the_next_run() -> anyhow::Result<()> {
    let catalog: Arc<dyn Catalog> = Arc::new(
        MemoryCatalogBuilder::default()
            .load(
                "synthetic",
                [(MEMORY_CATALOG_WAREHOUSE, "memory:///synthetic")]
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
                    .into(),
            )
            .await?,
    );
    for namespace in ["silver", "gold"] {
        catalog
            .create_namespace(&NamespaceIdent::new(namespace.to_owned()), HashMap::new())
            .await?;
    }
    let committer = LakehouseDataCommitter::new(Arc::clone(&catalog));
    let mut waited = 0;
    // Every table of row versions, with its current table: those a rebuild may be in progress on.
    for contract in industrial_complex_lakehouse_contracts()
        .iter()
        .filter_map(|contract| Some([contract, contract.current_table()?]))
        .flatten()
    {
        let name = contract.table_name;
        let (declared, _, _) = contract_layout(contract)?;
        let before = written_before(&committer, catalog.as_ref(), contract).await?;
        let states = run_on(&before, contract).await?;
        let waits = contract
            .columns
            .iter()
            .any(|column| may_be_new(contract, column));
        waited += usize::from(waits);
        // An order that waits for a column has the columns made in two commits.
        assert_eq!(states.len(), MOST_STEPS + usize::from(waits), "{name}");
        for (made, stopped) in states.iter().enumerate() {
            // The run that stopped may have written the next snapshot's list and not committed it.
            next_step(stopped, contract, None, Some(BRANCH)).await?;
            let rest = run_on(stopped, contract).await?;
            assert_eq!(made + rest.len(), states.len(), "{name} after {made}");
            let ended = rest[rest.len() - 1].metadata();
            let schema = ended.current_schema();
            assert_eq!(schema_drift(schema, &declared), None, "{name}");
            assert_eq!(
                ended.default_partition_spec().fields().len(),
                contract.partition_spec.len(),
                "{name}"
            );
            assert_eq!(
                ended.default_sort_order().fields.len(),
                contract.sort_order.len(),
                "{name}"
            );
            let held = before.metadata().current_schema();
            assert!(
                schema.as_struct().fields().iter().all(|field| held
                    .as_struct()
                    .field_by_name(&field.name)
                    .is_none_or(|was| was == field)),
                "{name}: a column that stays is the one it was"
            );
            for branch in [MAIN_BRANCH, BRANCH] {
                let head = ended.snapshot_for_ref(branch).context("a head")?;
                assert_eq!(
                    head.schema_id(),
                    Some(schema.schema_id()),
                    "{name} {branch}"
                );
                assert_eq!(
                    head.summary().additional_properties["total-records"],
                    ROWS.to_string(),
                    "{name} {branch}"
                );
            }
        }
    }
    ensure!(waited > 0, "no table's order waits for a column");
    Ok(())
}
