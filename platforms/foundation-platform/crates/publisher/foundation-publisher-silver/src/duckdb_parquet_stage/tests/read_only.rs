//! A stage reads the lakehouse and never writes it: the catalog is attached read-only, with reader
//! credentials only, and the commit stays the publisher's.

use super::super::{
    attach_lakehouse, attach_lakehouse_glue, attach_lakehouse_vended, role_secret,
    LAKEHOUSE_ACCESS, LAKEHOUSE_CATALOG,
};

#[test]
fn the_lakehouse_is_attached_read_only() {
    assert_eq!(LAKEHOUSE_ACCESS, "READ_ONLY");
    let statement = attach_lakehouse("warehouse", "https://catalog.invalid", LAKEHOUSE_ACCESS);
    assert!(
        statement.ends_with(&format!(", {LAKEHOUSE_ACCESS})")),
        "the lakehouse must be attached read-only: {statement}"
    );
}

#[test]
fn the_lakekeeper_catalog_is_attached_read_only_with_its_vended_credentials() {
    // No access delegation 'none' and no storage key; the table's own read
    // credential comes from load-table (T9).
    let statement = attach_lakehouse_vended(
        "warehouse",
        "http://catalog.invalid:8181/catalog",
        LAKEHOUSE_ACCESS,
    );
    assert!(
        statement.ends_with(&format!(", {LAKEHOUSE_ACCESS})")),
        "the lakehouse must be attached read-only: {statement}"
    );
    assert!(!statement.contains("ACCESS_DELEGATION_MODE"), "{statement}");
    assert!(
        statement.contains("SECRET lakehouse_catalog"),
        "{statement}"
    );
}

#[test]
fn the_glue_catalog_is_attached_with_the_tasks_role_and_reads_the_files_it_names() {
    let secret = role_secret("ap-northeast-2");
    // No key of the run's, and no bucket: the lane's own objects keep the narrower secrets that name theirs.
    assert!(
        secret.contains("PROVIDER credential_chain")
            && secret.contains("REFRESH auto")
            && secret.contains("REGION 'ap-northeast-2'")
            && !secret.contains("KEY_ID")
            && !secret.contains("SCOPE"),
        "{secret}"
    );
    let statement = attach_lakehouse_glue("000000000000", LAKEHOUSE_ACCESS);
    assert!(
        statement.ends_with(&format!(", {LAKEHOUSE_ACCESS})")),
        "the lakehouse must be attached read-only: {statement}"
    );
    for option in [
        "ENDPOINT_TYPE 'glue'",
        "SECRET lakehouse_catalog",
        // Glue's answer holds metadata it rebuilds, which may lack the table's schema.
        "USE_METADATA_LOCATION true",
    ] {
        assert!(statement.contains(option), "{option}: {statement}");
    }
}

#[test]
fn duckdb_refuses_every_write_to_a_catalog_attached_that_way() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let file = directory.path().join("catalog.duckdb");
    duckdb::Connection::open(&file)?
        .execute_batch("CREATE SCHEMA silver; CREATE TABLE silver.rows AS SELECT 1 AS a")?;
    let connection = duckdb::Connection::open_in_memory()?;
    connection.execute_batch(&format!(
        "ATTACH '{}' AS {LAKEHOUSE_CATALOG} ({LAKEHOUSE_ACCESS})",
        super::super::sql_path(&file)?
    ))?;
    let rows: i64 = connection.query_row(
        &format!("SELECT count(*) FROM {LAKEHOUSE_CATALOG}.silver.rows"),
        [],
        |row| row.get(0),
    )?;
    assert_eq!(rows, 1, "a read-only catalog is still read");
    for write in [
        "INSERT INTO @.silver.rows VALUES (2)",
        "CREATE TABLE @.silver.more (a INTEGER)",
        "DELETE FROM @.silver.rows",
        "UPDATE @.silver.rows SET a = 3",
        "MERGE INTO @.silver.rows AS t USING (SELECT 4 AS a) AS s ON t.a = s.a \
         WHEN NOT MATCHED THEN INSERT VALUES (s.a)",
        "DROP TABLE @.silver.rows",
    ] {
        let statement = write.replace('@', LAKEHOUSE_CATALOG);
        let Err(error) = connection.execute_batch(&statement) else {
            anyhow::bail!("DuckDB wrote a catalog attached {LAKEHOUSE_ACCESS}: {statement}");
        };
        assert!(
            error.to_string().contains("read-only"),
            "{statement}: {error}"
        );
    }
    Ok(())
}
