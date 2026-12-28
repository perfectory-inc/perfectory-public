use super::*;

/// The breaches `input_pnus_check` counts and names on `entries` and `built`.
fn judged(entries: &[&str], built: &[(&str, &str)]) -> anyhow::Result<(i64, Vec<String>)> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE entries (pnu VARCHAR); CREATE TABLE built (pnu VARCHAR, doc_json VARCHAR);",
    )?;
    for pnu in entries {
        connection.execute("INSERT INTO entries VALUES (?)", [pnu])?;
    }
    for (pnu, doc) in built {
        connection.execute("INSERT INTO built VALUES (?, ?)", [pnu, doc])?;
    }
    let check = input_pnus_check("entries", "pnu", "doc_json");
    let count = connection.query_row(&check.sql, [], |row| row.get(0))?;
    let samples = check.samples_sql.as_deref().unwrap_or_default();
    let mut statement = connection.prepare(&format!("{samples} ORDER BY 1"))?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((count, names))
}

#[test]
fn every_input_pnu_built_and_no_other_passes_whatever_left_the_input() -> anyhow::Result<()> {
    // A PNU whose rounds closed is in neither: no count of the PNUs it left judges it.
    let first = "9999910100100010001";
    let second = "9999910100100020001";
    assert_eq!(
        judged(
            &[first, first, second],
            &[(first, "{\"a\":1}"), (second, "[1]")]
        )?,
        (0, Vec::new())
    );
    Ok(())
}

#[test]
fn an_input_pnu_not_built_or_a_built_pnu_with_no_input_is_named() -> anyhow::Result<()> {
    let first = "9999910100100010001";
    let second = "9999910100100020001";
    let third = "9999910100100030001";
    // The second is built empty, which serves nothing; the third has no input.
    let (count, names) = judged(
        &[first, second],
        &[(first, "[1]"), (second, "[]"), (third, "[1]")],
    )?;
    assert_eq!(count, 2);
    assert_eq!(
        names,
        vec![format!("no input: {third}"), format!("not built: {second}")]
    );
    assert!(input_pnus_check("entries", "pnu", "doc_json").blocking);
    Ok(())
}
