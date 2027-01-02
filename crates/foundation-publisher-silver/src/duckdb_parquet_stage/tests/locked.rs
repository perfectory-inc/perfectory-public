//! A stage that runs a question a person sent reads the folders it was held to and nothing else, and no
//! statement of the question can widen it.

use super::super::{
    keep, lock_connection, name_kept, name_served, only_selects, open_engine, sql_path,
};

#[test]
fn a_locked_stage_reads_its_folders_and_nothing_else() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let (named, other) = (
        directory.path().join("named"),
        directory.path().join("other"),
    );
    let connection = open_engine(
        Some(&directory.path().join("stage.duckdb")),
        Some(&directory.path().join("spill")),
    )?;
    for folder in [&named, &other] {
        std::fs::create_dir(folder)?;
        std::fs::write(folder.join("rows.csv"), "n\n7\n")?;
    }
    let (named, other) = (sql_path(&named)?, sql_path(&other)?);
    name_kept(&connection, &format!("{named}/"))?;
    // What customers read is two files of a folder that is not named.
    let served = [1, 2].map(|n| format!("{other}/served-{n}"));
    for file in &served {
        keep(&connection, "SELECT 7 AS n", file)?;
    }
    name_served(&connection, "parcel/36", &served)?;
    lock_connection(&connection, &[&named], &[&served[0], &served[1]])?;

    let read: i64 = connection.query_row(
        &format!("SELECT n FROM read_csv('{named}/rows.csv')"),
        [],
        |row| row.get(0),
    )?;
    assert_eq!(read, 7);
    // An answer kept there is a table of the next question, by its name.
    let target = format!("{named}/before-1.parquet");
    assert_eq!(
        keep(&connection, "SELECT 7 AS n FROM range(3)", &target)?,
        3
    );
    let question = "SELECT CAST(sum(n) AS BIGINT) FROM kept('before-*')";
    only_selects(&connection, question)?;
    let read: i64 = connection.query_row(question, [], |row| row.get(0))?;
    assert_eq!(read, 21);
    let question = "SELECT CAST(sum(n) AS BIGINT) FROM served.\"parcel/36\"";
    only_selects(&connection, question)?;
    let read: i64 = connection.query_row(question, [], |row| row.get(0))?;
    assert_eq!(read, 14);
    let elsewhere = format!("{other}/before-1.parquet");
    assert!(keep(&connection, "SELECT 7 AS n", &elsewhere).is_err());
    for refused in [
        format!("FROM read_csv('{other}/rows.csv')"),
        format!("FROM read_text('{named}/../other/rows.csv')"),
        "FROM read_text('/proc/self/environ')".to_owned(),
        "FROM glob('/*')".to_owned(),
        format!("COPY (SELECT 1) TO '{other}/out.csv'"),
        format!("ATTACH '{other}/new.duckdb'"),
        "FROM read_csv('https://example.invalid/rows.csv')".to_owned(),
        "LOAD httpfs".to_owned(),
        "SET enable_external_access = true".to_owned(),
        "SET allowed_directories = ['/']".to_owned(),
        "SET threads = 1".to_owned(),
        "RESET lock_configuration".to_owned(),
    ] {
        assert!(
            connection.execute_batch(&refused).is_err(),
            "a locked stage ran {refused}"
        );
    }
    // What it computes still spills to its own disk.
    connection.execute_batch(
        "CREATE TABLE spilled AS SELECT range AS n, repeat('x', 100) AS wide FROM range(200000) ORDER BY hash(n)",
    )?;
    Ok(())
}

#[test]
fn a_question_is_selects_alone() -> anyhow::Result<()> {
    let connection = open_engine(None, None)?;
    for asked in [
        "WITH a AS MATERIALIZED (SELECT 1 AS n) SELECT n, count(*) FILTER (WHERE n > 1) FROM a GROUP BY ALL",
        "SELECT count(*) AS n FROM lakehouse.gold.rows AT (VERSION => 7) -- the snapshot before\n",
    ] {
        only_selects(&connection, asked)?;
    }
    for refused in [
        "CREATE TABLE kept AS SELECT 1",
        "SELECT 1) AS q; CREATE SECRET s (TYPE s3, ENDPOINT 'example.invalid'); SELECT 1 FROM (SELECT 1",
        "SELECT 1) AS q; COPY (SELECT 1) TO 'out.csv'; SELECT 1 FROM (SELECT 1",
        "SELEC 1",
    ] {
        assert!(
            only_selects(&connection, refused).is_err(),
            "taken for a question: {refused}"
        );
    }
    Ok(())
}
