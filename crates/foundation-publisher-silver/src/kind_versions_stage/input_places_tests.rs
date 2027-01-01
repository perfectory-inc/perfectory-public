use super::*;

/// The breaches `input_places_check` counts and names on `entries` and `built`.
fn judged(entries: &[&str], built: &[(&str, &str)]) -> anyhow::Result<(i64, Vec<String>)> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE entries (place_id VARCHAR); \
         CREATE TABLE built (place_id VARCHAR, doc_json VARCHAR);",
    )?;
    for place in entries {
        connection.execute("INSERT INTO entries VALUES (?)", [place])?;
    }
    for (place, doc) in built {
        connection.execute("INSERT INTO built VALUES (?, ?)", [place, doc])?;
    }
    let check = input_places_check("entries", "doc_json");
    assert!(check.blocking);
    let count = connection.query_row(&check.sql, [], |row| row.get(0))?;
    let samples = check.samples_sql.as_deref().unwrap_or_default();
    let mut statement = connection.prepare(&format!("{samples} ORDER BY 1"))?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((count, names))
}

#[test]
fn every_input_place_built_and_no_other_passes_whatever_left_the_input() -> anyhow::Result<()> {
    // A place whose rounds closed is in neither: no count of the places it left judges it.
    assert_eq!(
        judged(
            &["P-1", "P-1", "P-2"],
            &[("P-1", "{\"a\":1}"), ("P-2", "[1]")]
        )?,
        (0, Vec::new())
    );
    Ok(())
}

#[test]
fn an_input_place_not_built_or_a_built_place_with_no_input_is_named() -> anyhow::Result<()> {
    // The second is built empty, which serves nothing; the third has no input.
    assert_eq!(
        judged(
            &["P-1", "P-2"],
            &[("P-1", "[1]"), ("P-2", "[]"), ("P-3", "[1]")]
        )?,
        (
            2,
            vec!["no input: P-3".to_owned(), "not built: P-2".to_owned()]
        )
    );
    Ok(())
}
