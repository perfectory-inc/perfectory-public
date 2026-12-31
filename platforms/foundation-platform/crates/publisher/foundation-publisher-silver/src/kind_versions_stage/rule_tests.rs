use serde_json::json;

use super::*;
use crate::duckdb_parquet_stage::contract_table;

fn found_and_allowed(rule: &CurrentRule, rows: &str) -> anyhow::Result<(i64, i64)> {
    let connection = Connection::open_in_memory()?;
    let dir = tempfile::tempdir()?;
    let dir_text = sql_dir(dir.path())?;
    let carried = (0..rule.carried.len())
        .map(|index| format!("{TIE_PREFIX}{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES {rows}) v({carried})) TO '{dir_text}/set.parquet' (FORMAT parquet);"
    ))?;
    Ok(connection.query_row(
        &rule.check_sql(&format!("'{dir_text}/set.parquet'")),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

#[test]
fn two_editions_tied_on_the_order_are_refused() -> anyhow::Result<()> {
    let boundaries = contract("silver.administrative_boundary")?;
    let rule = CurrentRule::of(boundaries)?;
    assert_eq!(
        (rule.carried.as_slice(), rule.group, rule.editions),
        (&["source_snapshot_id"][..], 0, true)
    );
    // Two rounds loaded at one instant: both are the newest, and the check refuses them.
    assert_eq!(
        found_and_allowed(&rule, "('round-a'), ('round-b')")?,
        (2, 1)
    );
    assert_eq!(
        found_and_allowed(&rule, "('round-b'), ('round-b')")?,
        (1, 1)
    );
    Ok(())
}

#[test]
fn each_group_holds_one_newest_edition() -> anyhow::Result<()> {
    let schedule = contract("silver.court_auction_item_schedule")?;
    let rule = CurrentRule::of(schedule)?;
    assert_eq!((rule.carried.len(), rule.group), (4, 3));
    let one_each = "('c', '1', '1', '2099-01-02'), ('c', '2', '1', '2099-01-01')";
    assert_eq!(found_and_allowed(&rule, one_each)?, (2, 2));
    let tied = "('c', '1', '1', '2099-01-02'), ('c', '1', '1', '2099-01-03')";
    assert_eq!(found_and_allowed(&rule, tied)?, (2, 1));
    Ok(())
}

/// The contract's SQL of the newest edition picks the rows its row twin does, and a filter restricts them only after the
/// choice: a table without such a row in its newest edition gives none, never an older one's.
#[test]
fn the_newest_edition_sql_picks_the_rows_the_row_rule_picks() -> anyhow::Result<()> {
    let factories = contract("silver.registered_factory")?;
    // An older day loaded later is no newer edition.
    let rows = [
        ("가", "20991231", "2099-12-31T00:00:00Z"),
        ("나", "20991231", "2099-12-31T00:00:00Z"),
        ("다", "20990630", "2100-01-01T00:00:00Z"),
    ];
    let listed = rows
        .map(|(name, edition, at)| format!("('{name}', '{edition}', TIMESTAMPTZ '{at}')"))
        .join(", ");
    let connection = Connection::open_in_memory()?;
    contract_table(
        &connection,
        factories,
        "factories",
        &format!(
            "SELECT * FROM (VALUES {listed}) v(company_name, source_snapshot_id, ingested_at_utc)"
        ),
    )?;
    let held = rows
        .iter()
        .map(|(name, edition, at)| {
            json!({"company_name": name, "source_snapshot_id": edition, "ingested_at_utc": at})
        })
        .filter_map(|row| row.as_object().cloned())
        .collect::<Vec<_>>();
    let picked = factories.newest_edition_rows(&held)?;
    let picked = picked.iter().map(|row| row["company_name"].clone());
    for (filter, names) in [("TRUE", picked.collect()), ("company_name = '다'", vec![])] {
        let sql = factories
            .newest_edition_sql("factories", &["company_name"], filter)
            .context("read by its newest edition")?;
        let read = connection
            .prepare(&format!("SELECT company_name FROM ({sql}) ORDER BY 1"))?
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        assert_eq!(json!(read), json!(names), "{filter}");
    }
    Ok(())
}

/// A table that keeps its editions by group reads each group's own newest, one loaded twice once.
#[test]
fn each_group_reads_its_own_newest_edition() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let schedule = contract("silver.court_auction_item_schedule")?;
    contract_table(
        &connection,
        schedule,
        "schedule",
        "SELECT 'c' AS court_office_code, '1' AS property_seq, * FROM (VALUES \
           ('1', '2099-01-01', TIMESTAMPTZ '2099-01-01T00:00:00Z'), ('1', '2099-01-02', TIMESTAMPTZ '2099-01-02T00:00:00Z'), \
           ('2', '2099-01-01', TIMESTAMPTZ '2099-01-01T00:00:00Z'), ('2', '2099-01-01', TIMESTAMPTZ '2099-01-03T00:00:00Z')) \
           v(case_no, source_snapshot_id, ingested_at_utc)",
    )?;
    let sql = schedule
        .newest_edition_sql("schedule", &["case_no", "source_snapshot_id"], "TRUE")
        .context("read by its newest edition")?;
    let read = connection
        .prepare(&format!(
            "SELECT case_no || ' ' || source_snapshot_id FROM ({sql}) ORDER BY 1"
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    assert_eq!(read, ["1 2099-01-02", "2 2099-01-01"]);
    Ok(())
}

#[test]
fn a_key_read_twice_is_refused_and_a_pinned_edition_table_is_not_a_row_set() -> anyhow::Result<()> {
    let rule = CurrentRule::of(contract("silver.onbid_item_bid_info")?)?;
    assert!(!rule.editions);
    assert_eq!(found_and_allowed(&rule, "('k1'), ('k1')")?, (2, 1));
    assert_eq!(found_and_allowed(&rule, "('k1'), ('k2')")?, (2, 2));
    // The parcels are read by the edition the caller names, never as a row set's newest.
    assert!(CurrentRule::of(contract(crate::parcel_shape::PARCEL_SOURCE.as_str())?).is_err());
    Ok(())
}

/// Reading a current table as it is answers what ranking it again answers, ties and all.
#[test]
fn a_current_table_reads_as_its_rule_would() -> anyhow::Result<()> {
    let plan = contract("silver.land_use_plan")?;
    let connection = Connection::open_in_memory()?;
    let columns = plan
        .columns
        .iter()
        .map(|column| format!("{} VARCHAR", column.name))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE TABLE silver_land_use_plan ({columns}); \
         INSERT INTO silver_land_use_plan (pnu, source_snapshot_id) VALUES \
           ('9999900000100010000', 'b'), ('9999900000100010000', 'b'), ('9999900000100020000', 'a');"
    ))?;
    let count = |sql: &str| -> anyhow::Result<i64> {
        Ok(
            connection.query_row(&format!("SELECT count(*) FROM ({sql})"), [], |row| {
                row.get(0)
            })?,
        )
    };
    let ranked = Source::Local.current_rows_sql(&connection, plan, &["pnu"], "TRUE")?;
    let direct = plan.current_table_rows_sql("silver_land_use_plan", &["pnu"], "TRUE");
    assert!(ranked.contains("OVER (") && !direct.contains("OVER ("));
    assert_eq!((count(&ranked)?, count(&direct)?), (3, 3));
    // A table that also keeps rows by a predicate still does.
    assert!(contract("silver.industrial_complex")?
        .current_table_rows_sql("t", &["*"], "TRUE")
        .ends_with("AND (valid_to_utc IS NULL)"));
    Ok(())
}
