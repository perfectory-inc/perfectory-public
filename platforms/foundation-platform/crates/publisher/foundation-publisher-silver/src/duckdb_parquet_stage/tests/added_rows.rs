//! The current rows a candidate's added rows make, against the rule over everything.

use lakehouse_domain::LakehouseCurrentRowLatest;

/// Ranking only the touched keys answers what ranking every row answers: a newer version, an older
/// one, a tie, a removal, a new key and a key left alone.
#[test]
fn ranking_the_touched_keys_answers_as_ranking_every_row() -> anyhow::Result<()> {
    let latest = LakehouseCurrentRowLatest {
        key: &["pnu", "kind"],
        newest_first: &["snapshot"],
        removal_column: Some("change"),
        not_content: &[],
        keep_ties: true,
    };
    let columns = ["pnu", "kind", "snapshot", "change", "told"];
    let connection = duckdb::Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE held AS SELECT * FROM (VALUES \
           ('9999900000100010000', 'a', 2, 'live', 'replaced'), \
           ('9999900000100010000', 'b', 2, 'live', 'left alone'), \
           ('9999900000100020000', 'a', 2, 'live', 'newer than what is added'), \
           ('9999900000100030000', 'a', 2, 'live', 'tied'), \
           ('9999900000100040000', 'a', 2, 'live', 'removed') \
         ) t(pnu, kind, snapshot, change, told); \
         CREATE TABLE added AS SELECT * FROM (VALUES \
           ('9999900000100010000', 'a', 3, 'live', 'replaces'), \
           ('9999900000100020000', 'a', 1, 'live', 'late'), \
           ('9999900000100030000', 'a', 2, 'live', 'ties'), \
           ('9999900000100040000', 'a', 3, 'removed', 'removes'), \
           ('9999900000100050000', 'a', 3, 'live', 'new') \
         ) t(pnu, kind, snapshot, change, told);",
    )?;
    let told = |rows: &str| -> anyhow::Result<Vec<String>> {
        let mut read = connection.prepare(&format!("SELECT told FROM {rows} ORDER BY told"))?;
        let rows = read.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    let every = latest.current_rows_sql(
        "(SELECT * FROM held UNION ALL SELECT * FROM added)",
        &columns,
        "TRUE",
    );
    let touched = super::super::with_added_rows(&latest, &columns, "held", "added");
    assert_eq!(told(&touched)?, told(&format!("({every})"))?);
    assert_eq!(
        told(&touched)?,
        [
            "left alone",
            "new",
            "newer than what is added",
            "replaces",
            "tied",
            "ties"
        ]
    );
    Ok(())
}
