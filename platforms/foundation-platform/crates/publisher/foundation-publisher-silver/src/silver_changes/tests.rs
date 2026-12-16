//! The editions compare over a table that already holds editions (root ADR-0540 §3).
//!
//! The newest edition is read by one rule in its three twins, held to one fixture here.
//! Reserved 99999 codes only.

use anyhow::Context as _;
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, LakehouseTableContract,
};

use super::changed_editions_of;
use crate::duckdb_parquet_stage::DuckDbParquetStage;

const TABLE: &str = "silver.court_auction_related_case";

fn contract() -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(TABLE).context("the related cases table")
}

/// `name` holding `rows` (the case, the row's place in its list, the related case, the read), every
/// other column of the table one fixed value of its type.
fn table(stage: &DuckDbParquetStage, name: &str, rows: &str) -> anyhow::Result<()> {
    let columns = contract()?
        .columns
        .iter()
        .map(|column| match (column.name, column.logical_type) {
            ("case_no" | "related_seq" | "related_case_no" | "source_snapshot_id", _) => {
                format!("v.{}", column.name)
            }
            (other, "int") => format!("1 AS {other}"),
            (other, "timestamp") => format!("TIMESTAMPTZ '2099-01-01 00:00:00+00' AS {other}"),
            (other, _) => format!("'x' AS {other}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    stage.connection().execute_batch(&format!(
        "CREATE OR REPLACE TABLE {name} AS SELECT {columns} FROM (VALUES {rows}) \
         v(case_no, related_seq, related_case_no, source_snapshot_id)"
    ))?;
    Ok(())
}

// 2026-11-23 21:35Z: the first production load onto a table that already held editions failed with
// `syntax error at or near "r"`, because the table pinned at its head was followed by an alias.
// Every earlier run and test read a table with no snapshot, which is a parenthesised query.
#[test]
fn a_table_named_with_a_clause_after_it_gives_only_the_groups_whose_list_moved(
) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    // The table: case A read twice (the newest list is one row), case B read once.
    table(
        &stage,
        "table_rows",
        "('2099타경99999', 1, '2099타경99991', 'e1'), ('2099타경99999', 2, '2099타경99992', 'e1'), \
         ('2099타경99999', 1, '2099타경99991', 'e2'), ('2099타경99998', 1, '2099타경99993', 'e1')",
    )?;
    // The read: A's list is its newest edition's, B's list gained a row, C is new.
    table(
        &stage,
        "staged_rows",
        "('2099타경99999', 1, '2099타경99991', 'e3'), ('2099타경99998', 1, '2099타경99993', 'e3'), \
         ('2099타경99998', 2, '2099타경99994', 'e3'), ('2099타경99997', 1, '2099타경99995', 'e3')",
    )?;
    let changed = changed_editions_of(
        &stage,
        contract()?,
        // As the load names the table: a clause after the name (`AT (VERSION => n)` there), which
        // takes no alias.
        Some("table_rows TABLESAMPLE (100 PERCENT)"),
        "staged_rows",
        "changed_rows",
    )?;
    assert_eq!(changed, 3);
    let cases: Vec<String> = stage
        .connection()
        .prepare("SELECT DISTINCT case_no FROM changed_rows ORDER BY case_no")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(cases, ["2099타경99997", "2099타경99998"]);
    Ok(())
}

/// A group whose newest edition was appended again compares with its newest load alone: a read
/// that lists what that load lists appends nothing (2026-12-16: a factory edition read twice).
#[test]
fn a_group_whose_edition_was_appended_again_compares_with_its_newest_load() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    table(
        &stage,
        "table_rows",
        "('2099타경99999', 1, '2099타경99991', 'e1'), ('2099타경99999', 2, '2099타경99992', 'e1')",
    )?;
    // The edition again: a later load of it that lists one related case.
    stage.connection().execute_batch(
        "INSERT INTO table_rows SELECT * REPLACE (TIMESTAMPTZ '2099-02-01 00:00:00+00' AS ingested_at_utc) \
         FROM table_rows WHERE related_seq = 1",
    )?;
    table(
        &stage,
        "staged_rows",
        "('2099타경99999', 1, '2099타경99991', 'e2')",
    )?;
    let changed = changed_editions_of(
        &stage,
        contract()?,
        Some("table_rows"),
        "staged_rows",
        "changed_rows",
    )?;
    assert_eq!(changed, 0);
    Ok(())
}

/// The newest edition's SQL (`DuckDB`) and its rows twin read the same rows of one fixture, the
/// newest load of each group's newest edition; `platform_contracts.newest_edition` reads the same
/// file (`test_row_versions_editions_spark.py`).
#[test]
fn the_newest_edition_sql_and_rows_read_the_fixtures_newest_loads() -> anyhow::Result<()> {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../lakehouse/lakehouse-domain/tests/fixtures/newest_edition_loads.json"
    ))?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    for case in fixture["cases"].as_array().context("the cases")? {
        let table = case["table"].as_str().context("a case's table")?;
        let contract =
            industrial_complex_lakehouse_contract_by_table_name(table).context("its contract")?;
        let rows = case["rows"]
            .as_array()
            .context("a case's rows")?
            .iter()
            .map(|row| row.as_object().cloned().context("a row"))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut expected: Vec<&str> = case["read"]
            .as_array()
            .context("a case's read")?
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        expected.sort_unstable();
        let mut by_rows: Vec<&str> = contract
            .newest_edition_rows(&rows)?
            .iter()
            .filter_map(|row| row.get("id").and_then(serde_json::Value::as_str))
            .collect();
        by_rows.sort_unstable();
        assert_eq!(by_rows, expected, "{table}: the rows twin");
        let names: Vec<&str> = rows
            .first()
            .context("a case has rows")?
            .keys()
            .map(String::as_str)
            .collect();
        let values = rows
            .iter()
            .map(|row| {
                let cells = names
                    .iter()
                    .map(|name| {
                        let value = row.get(*name).and_then(serde_json::Value::as_str);
                        format!("'{}'", value.unwrap_or_default())
                    })
                    .collect::<Vec<_>>();
                format!("({})", cells.join(", "))
            })
            .collect::<Vec<_>>()
            .join(", ");
        stage.connection().execute_batch(&format!(
            "CREATE OR REPLACE TABLE fixture_rows AS SELECT * FROM (VALUES {values}) v({})",
            names.join(", ")
        ))?;
        let sql = contract
            .newest_edition_sql("fixture_rows", &["id"], "TRUE")
            .context("read by its newest edition")?;
        let by_sql: Vec<String> = stage
            .connection()
            .prepare(&format!("SELECT id FROM ({sql}) ORDER BY id"))?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert_eq!(by_sql, expected, "{table}: the SQL");
    }
    Ok(())
}
