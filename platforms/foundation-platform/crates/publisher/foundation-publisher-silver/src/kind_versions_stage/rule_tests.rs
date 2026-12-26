use super::*;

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
    let rule = CurrentRule::of(boundaries, None)?;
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
    let rule = CurrentRule::of(schedule, None)?;
    assert_eq!((rule.carried.len(), rule.group), (4, 3));
    let one_each = "('c', '1', '1', '2099-01-02'), ('c', '2', '1', '2099-01-01')";
    assert_eq!(found_and_allowed(&rule, one_each)?, (2, 2));
    let tied = "('c', '1', '1', '2099-01-02'), ('c', '1', '1', '2099-01-03')";
    assert_eq!(found_and_allowed(&rule, tied)?, (2, 1));
    Ok(())
}

#[test]
fn a_key_read_twice_is_refused_and_a_pinned_edition_table_is_not_a_row_set() -> anyhow::Result<()> {
    let rule = CurrentRule::of(contract("silver.onbid_item_bid_info")?, None)?;
    assert!(!rule.editions);
    assert_eq!(found_and_allowed(&rule, "('k1'), ('k1')")?, (2, 1));
    assert_eq!(found_and_allowed(&rule, "('k1'), ('k2')")?, (2, 2));
    // The parcels are read by the edition the caller names, never as a row set's newest.
    assert!(CurrentRule::of(
        contract(crate::parcel_nearby_stage::PARCEL_SOURCE.as_str())?,
        None
    )
    .is_err());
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
