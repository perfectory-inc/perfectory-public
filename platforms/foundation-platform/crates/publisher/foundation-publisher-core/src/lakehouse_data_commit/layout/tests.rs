//! A table's partitioning and order brought to its contract's, each commit applied by iceberg-rust's own metadata builder
//! as the catalog applies it.

use std::collections::{BTreeMap, HashMap};

use iceberg::{
    io::FileIO,
    spec::{FormatVersion, TableMetadata, TableMetadataBuilder},
    TableIdent, TableRequirement, TableUpdate,
};
use lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name;
use serde_json::Value;

use super::*;

fn holding(metadata: TableMetadata) -> anyhow::Result<Table> {
    Ok(Table::builder()
        .metadata(metadata)
        .identifier(TableIdent::from_strs(["silver", "synthetic"])?)
        .file_io(FileIO::new_with_memory())
        .runtime(iceberg::Runtime::current())
        .build()?)
}

/// `table` after `change`, which asks nothing the table does not hold.
fn after(table: &Table, change: &TableChange) -> anyhow::Result<Table> {
    let parts = |parts: &[Value]| Value::from(parts.to_vec());
    for held in
        serde_json::from_value::<Vec<TableRequirement>>(parts(change.requirements.as_slice()))?
    {
        held.check(Some(table.metadata()))?;
    }
    let mut metadata = table.metadata().clone().into_builder(None);
    for update in serde_json::from_value::<Vec<TableUpdate>>(parts(change.updates.as_slice()))? {
        metadata = update.apply(metadata)?;
    }
    holding(metadata.build()?.metadata)
}

/// A table's contract, its rows divided and ordered another way.
fn laid(
    partition_spec: &'static [&'static str],
    sort_order: &'static [&'static str],
) -> anyhow::Result<LakehouseTableContract> {
    let contract =
        industrial_complex_lakehouse_contract_by_table_name("silver.building_permit_annex_parking")
            .context("its contract")?;
    Ok(LakehouseTableContract {
        partition_spec,
        sort_order,
        ..*contract
    })
}

/// The table of `contract` as it is made.
fn made(contract: &LakehouseTableContract) -> anyhow::Result<Table> {
    let (schema, partition, order) = contract_layout(contract)?;
    holding(
        TableMetadataBuilder::new(
            schema,
            partition,
            order,
            "memory:///synthetic".to_owned(),
            FormatVersion::V2,
            HashMap::new(),
        )?
        .build()?
        .metadata,
    )
}

#[tokio::test]
async fn a_table_that_goes_back_is_told_which_of_its_own_to_take() -> anyhow::Result<()> {
    let once = laid(&[], &[])?;
    let born = made(&once)?;
    let first = born.metadata().current_schema().as_ref().clone();
    let mut fewer = first.as_struct().fields().to_vec();
    fewer.pop();
    let fewer = Schema::builder().with_fields(fewer).build()?;
    let left_out = recolumned(&born, once.table_name, fewer)?;
    assert_eq!(
        left_out.updates[0]["last-column-id"],
        born.metadata().last_column_id(),
        "the id of the column that goes is not given again"
    );
    let divided = relaid(&born, &laid(&["vintage"], &["pnu"])?)?.context("another layout")?;
    let mut live = after(&after(&born, &divided)?, &left_out)?;

    let back = [
        relaid(&live, &once)?.context("the layout it had")?,
        recolumned(&live, once.table_name, first.clone())?,
    ];
    assert_eq!(
        back.iter()
            .flat_map(|change| change.updates.clone())
            .collect::<Vec<_>>(),
        [
            json!({"action": "set-default-spec", "spec-id": 0}),
            json!({"action": "set-default-sort-order", "sort-order-id": 0}),
            json!({"action": "set-current-schema", "schema-id": 0}),
        ]
    );
    for change in &back {
        live = after(&live, change)?;
    }
    assert_eq!(live.metadata().current_schema().as_ref(), &first);
    Ok(())
}

#[tokio::test]
async fn a_table_takes_its_contracts_partitioning_and_order_in_one_commit() -> anyhow::Result<()> {
    let mut live = made(&laid(&[], &[])?)?;
    for wanted in [
        laid(&["vintage"], &["pnu"])?,
        laid(&["truncate(2, pnu)"], &["pnu"])?,
        laid(&["truncate(3, pnu)", "vintage"], &["vintage", "pnu"])?,
        laid(&[], &[])?,
        laid(&["vintage"], &["pnu"])?,
    ] {
        let change = relaid(&live, &wanted)?.context("another layout is a commit")?;
        live = after(&live, &change)?;
        assert!(relaid(&live, &wanted)?.is_none(), "it has the layout now");
        let (partition, order) = layout_over(&wanted, live.metadata().current_schema())?
            .context("the table has the columns")?;
        let read = |id: i32, name: &str, by: Transform| (id, name.to_owned(), by);
        assert_eq!(
            live.metadata()
                .default_partition_spec()
                .fields()
                .iter()
                .map(|field| read(field.source_id, &field.name, field.transform))
                .collect::<Vec<_>>(),
            partition
                .fields()
                .iter()
                .map(|field| read(field.source_id, &field.name, field.transform))
                .collect::<Vec<_>>()
        );
        assert_eq!(live.metadata().default_sort_order().fields, order.fields);
        for field in change
            .updates
            .iter()
            .filter_map(|update| update["spec"]["fields"].as_array())
            .flatten()
        {
            assert!(field["field-id"].is_i64(), "sent with its id: {field}");
        }
    }
    let mut ids = BTreeMap::new();
    for field in live
        .metadata()
        .partition_specs_iter()
        .flat_map(|spec| spec.fields())
    {
        let by = (field.source_id, field.transform);
        assert_eq!(
            *ids.entry(field.field_id).or_insert(by),
            by,
            "one id, one field"
        );
    }
    assert_eq!(ids.len(), 3);
    assert!(
        relaid(&live, &laid(&["vintage"], &["pnu", "not_yet_a_column"])?)?.is_none(),
        "it waits for the column"
    );
    Ok(())
}
