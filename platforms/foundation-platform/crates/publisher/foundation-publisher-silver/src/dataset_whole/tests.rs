//! What a whole table's definition may say, and each folder's rules over its own made-up inputs (codes under `98` and
//! `99`, invented names).

use duckdb::Connection;

use super::WholeDataset;
use crate::{
    dataset_folders::{dataset, Dataset},
    dataset_stage::contract,
    duckdb_parquet_stage::{contract_table, create_contract_table},
    parcel_nearby_stage::Source,
    whole_table_stage::WholeTableStage,
};

mod factory_industries;
mod industrial_complexes;
mod search_names;

const STAMP: &str = "2099-01-02T03:04:05Z";

fn folder(path: &str) -> anyhow::Result<&'static WholeDataset> {
    match dataset(path)? {
        Dataset::Whole(stage) => Ok(stage),
        _ => anyhow::bail!("{path} is not built whole"),
    }
}

/// Fills the input `table` with `rows` (a query naming any of its columns).
fn fill(connection: &Connection, table: &str, rows: &str) -> anyhow::Result<()> {
    contract_table(
        connection,
        contract(table)?,
        &Source::Local.of(table)?,
        rows,
    )
}

/// Every input of `stage`, empty.
fn empty_inputs(connection: &Connection, stage: &WholeDataset) -> anyhow::Result<()> {
    for table in stage.inputs() {
        create_contract_table(connection, contract(table)?, &Source::Local.of(table)?)?;
    }
    Ok(())
}

/// The digests of `built`, in the order of `key`.
fn digests(connection: &Connection, key: &str) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare(&format!("SELECT row_digest FROM built ORDER BY {key}"))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

#[test]
fn a_whole_table_names_its_key_its_reads_and_its_sql() {
    let definition =
        include_str!("../../../../../datasets/national/industrial-complexes/dataset.yaml");
    let files = [("document.sql", "SELECT * FROM complexes")];
    assert!(WholeDataset::of(definition, &files).is_ok());
    for (from, to) in [
        ("split: whole", "split: sido"),
        ("split: whole", "split: whole\npins: [gold.place_number]"),
        ("key: [complex_id]", "key: [name]"),
        (
            "columns: [code, current_code]",
            "columns: [code, no_such_column]",
        ),
        ("    columns: [code, current_code]\n", ""),
        ("  codes:", "  document:"),
        ("  complexes:", "  parcels:"),
    ] {
        assert!(definition.contains(from), "{from}");
        let changed = definition.replacen(from, to, 1);
        assert!(WholeDataset::of(&changed, &files).is_err(), "{to}");
    }
}

#[test]
fn a_column_the_table_does_not_take_or_a_required_one_left_empty_is_refused() -> anyhow::Result<()>
{
    let definition =
        "table: gold.search_name\nkey: [name_id]\nsplit: whole\nreads:\n  codes:\n    \
         table: silver.legal_dong_code_current\n    columns: [code]\nsql: document.sql";
    let names = |sql: &'static str| WholeDataset::of(definition, &[("document.sql", sql)]);
    let connection = Connection::open_in_memory()?;
    fill(
        &connection,
        "silver.legal_dong_code_current",
        "SELECT '9999910100' AS code",
    )?;
    let build =
        |sql: &'static str| names(sql)?.build_from(&connection, &Source::Local, "1/2", STAMP);
    let refused = |sql| build(sql).err().map(|error| format!("{error:#}"));
    assert_eq!(
        build(
            "SELECT code AS name_id, 'region' AS kind, code AS name, code AS display_name, '[]' AS aliases_json, \
             'ㄱ' AS chosung, NULL AS sido, NULL AS sigungu, NULL AS legal_dong_code, NULL AS place_id, \
             NULL AS complex_id, NULL AS lon, NULL AS lat, NULL AS register_json FROM codes"
        )?,
        1
    );
    assert_eq!(
        refused(
            "SELECT code AS name_id, 'region' AS kind, NULL AS name, code AS display_name, NULL AS aliases_json, \
             'ㄱ' AS chosung, NULL AS sido, NULL AS sigungu, NULL AS legal_dong_code, NULL AS place_id, \
             NULL AS complex_id, NULL AS lon, NULL AS lat, NULL AS register_json FROM codes"
        )
        .as_deref(),
        Some("gold.search_name: rows hold nothing in the required name, aliases_json")
    );
    assert!(
        refused("SELECT code AS name_id, 1 AS row_digest FROM codes")
            .is_some_and(|why| why.contains("returns row_digest"))
    );
    assert!(refused("SELECT code AS name_id FROM codes")
        .is_some_and(|why| why.contains("the columns of gold.search_name")));
    Ok(())
}
