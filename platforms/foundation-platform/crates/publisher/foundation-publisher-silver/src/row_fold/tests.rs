use duckdb::Connection;

use super::changed_keys_sql;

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
