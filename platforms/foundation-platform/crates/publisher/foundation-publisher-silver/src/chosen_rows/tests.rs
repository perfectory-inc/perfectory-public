use super::*;

const COLUMNS: [&str; 5] = ["code", "kind", "seq", "marker", "told"];

const LATEST: LakehouseCurrentRowLatest = LakehouseCurrentRowLatest {
    key: &["code", "kind"],
    newest_first: &["seq"],
    removal_column: Some("marker"),
    not_content: &[],
    keep_ties: true,
};

/// What `rows` tells, in order.
fn told(connection: &Connection, rows: &str) -> anyhow::Result<Vec<String>> {
    let mut read = connection.prepare(&format!("SELECT told FROM {rows} ORDER BY told"))?;
    let rows = read.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Whatever is ranked at once and whichever keys are chosen again, the current rows are those the
/// rule picks over everything: a newer version, an older one, a tie, a removal, a new key and a key
/// left alone. The held rows not replaced stand with the rows chosen, as the current table takes them.
#[test]
fn the_rows_chosen_are_the_rule_s_over_every_row() -> anyhow::Result<()> {
    // Keys of two parts at the first cut (`aa`, `ab`) and several at the second; not PNUs, so the
    // reserved range's one 시도 does not hide a part.
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE held (code VARCHAR, kind VARCHAR, seq BIGINT, marker VARCHAR, told VARCHAR); \
         CREATE TABLE added AS FROM held; \
         INSERT INTO held VALUES \
           ('aa101', 'a', 2, NULL, 'replaced'), ('aa101', 'b', 2, NULL, 'left alone'), \
           ('aa102', 'a', 2, NULL, 'newer than what is added'), ('ab201', 'a', 2, NULL, 'tied'), \
           ('ab301', 'a', 2, NULL, 'removed'); \
         INSERT INTO added VALUES \
           ('aa101', 'a', 3, NULL, 'replaces'), ('aa102', 'a', 1, NULL, 'late'), \
           ('ab201', 'a', 2, NULL, 'ties'), ('ab301', 'a', 3, 'removed', 'removes'), \
           ('ab401', 'a', 3, NULL, 'new'), ('ab401', 'a', 2, NULL, 'outranked');",
    )?;
    let every = "(SELECT * FROM held UNION ALL SELECT * FROM added)";
    let whole = format!("({})", LATEST.current_rows_sql(every, &COLUMNS, "TRUE"));
    let expected = [
        "left alone",
        "new",
        "newer than what is added",
        "replaces",
        "tied",
        "ties",
    ];
    assert_eq!(told(&connection, &whole)?, expected);
    let dir = tempfile::tempdir()?;
    // Ranked at once; the touched keys split (as many are held as added); every key split.
    for (at_once, held, only_touched) in [
        (ROWS_AT_ONCE, "held", true),
        (2, "(SELECT * FROM held UNION ALL SELECT 'zz' || i, 'z', 1, NULL, NULL FROM range(9) r(i))", true),
        (1, "held", false),
    ] {
        let chosen = ChosenRows::choose(
            &connection,
            &LATEST,
            &COLUMNS,
            (Some(held), "added"),
            dir.path(),
            at_once,
        )?;
        let all = chosen.all(&COLUMNS, Some(held));
        let named = format!("(SELECT * FROM {all} WHERE told IS NOT NULL)");
        assert_eq!(told(&connection, &named)?, expected, "{at_once}");
        assert_eq!(!chosen.replaced().is_empty(), only_touched, "{at_once}");
        let left = format!(
            "(SELECT * FROM {held} EXCEPT ALL SELECT * FROM {held} {})",
            chosen.replaced()
        );
        let taken = format!("(SELECT * FROM {left} UNION ALL SELECT * FROM {})", chosen.next());
        assert_eq!(count(&connection, &taken)?, count(&connection, &all)?);
    }
    let first = ChosenRows::choose(&connection, &LATEST, &COLUMNS, (None, every), dir.path(), 1)?;
    assert_eq!(told(&connection, first.next())?, expected, "a first build");
    drop(first);
    assert_eq!(
        std::fs::read_dir(dir.path())?.count(),
        0,
        "the files go with the rows they hold"
    );
    Ok(())
}
