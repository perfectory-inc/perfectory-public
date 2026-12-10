//! The judgment of root ADR-0621 §4 on synthetic edits (`served_gold_common.judge`'s cases).

use duckdb::Connection;

use super::*;

/// (`change_seq`, `feature_id`, op, `base_source_snapshot_id`, base checksum) as SQL literals.
type Edit<'a> = (i64, &'a str, &'a str, &'a str, &'a str);

fn judged(edits: &[Edit<'_>], source: &[(&str, &str)]) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    let ledger = edits
        .iter()
        .map(|(seq, feature, op, pin, base)| {
            format!("({seq}, '{feature}', '{op}', NULL, 4326, NULL, '{{}}', {pin}, {base})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let served = source
        .iter()
        .map(|(feature, checksum)| format!("('{feature}', '{checksum}')"))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE TABLE edit_ledger (change_seq BIGINT, feature_id VARCHAR, op VARCHAR, geometry_wkb BLOB, \
           geometry_srid INTEGER, geometry_checksum_sha256 VARCHAR, properties_json VARCHAR, \
           base_source_snapshot_id VARCHAR, base_geometry_checksum_sha256 VARCHAR); \
         INSERT INTO edit_ledger VALUES {ledger}; \
         CREATE TABLE fold_source (feature_id VARCHAR, geometry_checksum_sha256 VARCHAR); \
         INSERT INTO fold_source VALUES {served};"
    ))?;
    judge(&connection)?;
    Ok(connection)
}

fn reason(connection: &Connection, seq: i64) -> anyhow::Result<Option<String>> {
    Ok(connection.query_row(
        "SELECT reason FROM edit_outcomes WHERE change_seq = ?",
        [seq],
        |row| row.get(0),
    )?)
}

#[test]
fn an_edit_applies_only_while_its_target_is_as_pinned() -> anyhow::Result<()> {
    let connection = judged(
        &[
            (1, "same", "upsert", "'7'", "'aa'"),
            (2, "moved", "upsert", "'7'", "'aa'"),
            (3, "gone", "delete", "'7'", "'aa'"),
            (4, "added", "upsert", "'7'", "NULL"),
            (5, "gained", "upsert", "'7'", "NULL"),
            (6, "never", "delete", "'7'", "''"),
            (7, "same", "upsert", "NULL", "'aa'"),
        ],
        &[("same", "aa"), ("moved", "bb"), ("gained", "cc")],
    )?;
    for (seq, want) in [
        (1, None),
        (2, Some("source_changed")),
        (3, Some("source_removed_id")),
        (4, None),
        (5, Some("source_gained_id")),
        (6, Some("absent_at_base")),
        (7, Some("pin_unreadable")),
    ] {
        assert_eq!(reason(&connection, seq)?.as_deref(), want, "edit {seq}");
    }
    for name in STALE_REASONS {
        assert!(JUDGE_SQL.contains(&format!("'{name}'")), "{name}");
    }
    Ok(())
}

#[test]
fn a_feature_serves_its_newest_applied_edit_whatever_went_stale_after_it() -> anyhow::Result<()> {
    let connection = judged(
        &[
            (1, "a", "upsert", "'7'", "'aa'"),
            (2, "a", "delete", "'7'", "'aa'"),
            (3, "b", "delete", "'7'", "'bb'"),
            (4, "b", "upsert", "'7'", "'bb'"),
            (5, "c", "upsert", "'7'", "'cc'"),
            (6, "c", "upsert", "NULL", "'cc'"),
        ],
        &[("a", "aa"), ("b", "bb"), ("c", "cc")],
    )?;
    let mut statement = connection
        .prepare("SELECT feature_id, change_seq, op FROM edit_last_applied ORDER BY 1")?;
    let last: Vec<(String, i64, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        last,
        vec![
            ("a".to_owned(), 2, "delete".to_owned()),
            ("b".to_owned(), 4, "upsert".to_owned()),
            ("c".to_owned(), 5, "upsert".to_owned()),
        ]
    );
    assert_eq!(through_of(&connection)?, 6);
    Ok(())
}

fn through_of(connection: &Connection) -> anyhow::Result<i64> {
    through(connection)
}

#[test]
fn a_source_that_serves_one_feature_twice_is_refused() {
    assert!(judged(
        &[(1, "a", "delete", "'7'", "'aa'")],
        &[("a", "aa"), ("a", "ab")]
    )
    .is_err());
}

#[test]
fn a_ledger_with_no_snapshot_holds_no_edit() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load_ledger(&connection, "admin", None)?;
    let rows: i64 =
        connection.query_row("SELECT count(*) FROM edit_ledger", [], |row| row.get(0))?;
    assert_eq!(rows, 0);
    // The empty ledger is judged as a pinned one is: no edit, no outcome.
    connection.execute_batch(
        "CREATE TABLE fold_source (feature_id VARCHAR, geometry_checksum_sha256 VARCHAR); \
         INSERT INTO fold_source VALUES ('a', 'x');",
    )?;
    judge(&connection)?;
    let outcomes: i64 =
        connection.query_row("SELECT count(*) FROM edit_outcomes", [], |row| row.get(0))?;
    assert_eq!(outcomes, 0);
    Ok(())
}
