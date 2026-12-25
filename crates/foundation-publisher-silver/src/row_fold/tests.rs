use duckdb::Connection;

use super::{changed_keys_sql, content_columns, rows_on_one_side_sql};

fn sides() -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE a (k VARCHAR, j INTEGER, v VARCHAR, d DECIMAL(10, 2)); \
         CREATE TABLE b (k VARCHAR, j BIGINT, v VARCHAR, d DOUBLE); \
         INSERT INTO a VALUES ('x', 1, 'p', 1.5), ('x', 1, 'p', 1.5), ('y', 2, NULL, 2), \
           (NULL, 3, 'n', 3), ('z', 4, 'q', 4); \
         INSERT INTO b VALUES ('x', 1, 'p', 1.5), ('y', 2, NULL, 2), (NULL, 3, 'n', 3), \
           ('z', 4, 'Q', 4), ('w', 5, 'r', 5); \
         CREATE TABLE none_a (k VARCHAR); CREATE TABLE none_b (k VARCHAR);",
    )?;
    Ok(connection)
}

fn keys(connection: &Connection, sql: &str) -> anyhow::Result<Vec<Option<String>>> {
    let mut statement = connection.prepare(&format!("SELECT * FROM ({sql}) ORDER BY ALL"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, Option<String>>(0))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

#[test]
fn keeps_the_keys_whose_rows_differ_or_one_side_lacks() -> anyhow::Result<()> {
    let connection = sides()?;
    // x: a row twice against once; z: a value; w: only on the right. y and the null key hold the
    // same rows under other types (INTEGER/BIGINT, DECIMAL/DOUBLE) and are not named.
    assert_eq!(
        keys(&connection, &changed_keys_sql(&["k"], "a", "b"))?,
        [
            Some("w".to_owned()),
            Some("x".to_owned()),
            Some("z".to_owned())
        ]
    );
    Ok(())
}

#[test]
fn a_column_one_side_lacks_reads_as_null() -> anyhow::Result<()> {
    let connection = sides()?;
    let named = keys(
        &connection,
        &changed_keys_sql(&["k"], "(SELECT k, v FROM a)", "(SELECT k FROM b)"),
    )?;
    // y's v is null on the left too, so y alone reads the same.
    assert!(!named.contains(&Some("y".to_owned())));
    assert!(named.contains(&None) && named.contains(&Some("z".to_owned())));
    Ok(())
}

#[test]
fn without_keys_compares_the_sides_whole() -> anyhow::Result<()> {
    let connection = sides()?;
    let rows = |left: &str, right: &str| -> anyhow::Result<i64> {
        Ok(connection.query_row(
            &format!(
                "SELECT count(*) FROM ({})",
                changed_keys_sql(&[], left, right)
            ),
            [],
            |row| row.get(0),
        )?)
    };
    assert_eq!(rows("a", "b")?, 1);
    assert_eq!(rows("a", "a")?, 0);
    assert_eq!(rows("none_a", "none_b")?, 0);
    assert_eq!(rows("none_a", "(SELECT 'x' AS k)")?, 1);
    Ok(())
}

#[test]
fn counts_the_rows_of_each_side_as_except_all_does() -> anyhow::Result<()> {
    let connection = sides()?;
    let pair = |sql: &str| -> anyhow::Result<(i64, i64)> {
        Ok(connection.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?)
    };
    for (left, right) in [("a", "a"), ("a", "b"), ("b", "a"), ("none_a", "none_b")] {
        let row_wise = format!(
            "SELECT (SELECT count(*) FROM (FROM {left} EXCEPT ALL FROM {right})), \
                    (SELECT count(*) FROM (FROM {right} EXCEPT ALL FROM {left}))"
        );
        assert_eq!(
            pair(&rows_on_one_side_sql(left, right))?,
            pair(&row_wise)?,
            "{left} {right}"
        );
    }
    // x once too often and z's old value; z's new value and w.
    assert_eq!(pair(&rows_on_one_side_sql("a", "b"))?, (2, 2));
    Ok(())
}

#[test]
fn the_content_is_what_no_load_and_no_build_stamps() -> anyhow::Result<()> {
    let named = |table: &str| {
        lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
            .map(content_columns)
            .ok_or_else(|| anyhow::anyhow!("no contract of {table}"))
    };
    assert_eq!(
        named("gold.parcel_register_master")?,
        [
            "pnu",
            "register_masters_json",
            "register_master_total",
            "attached_via",
            "place_id",
            "place_unit",
            "place_code_until"
        ]
    );
    let silver = named("silver.building_register_master")?;
    assert!(silver.contains(&"mgmt_key") && !silver.contains(&"ingested_at_utc"));
    Ok(())
}
