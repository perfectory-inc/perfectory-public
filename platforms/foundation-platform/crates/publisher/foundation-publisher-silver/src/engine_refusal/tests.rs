//! Each kind as the bundled engine says it.

use anyhow::Context as _;
use duckdb::Connection;

use super::is_one;

/// The error `sql` fails with, as a stage hands it up.
fn failure(sql: &str) -> anyhow::Result<anyhow::Error> {
    let failed = Connection::open_in_memory()?
        .execute_batch(sql)
        .context("the stage failed");
    failed.err().context("the statement was to fail")
}

#[test]
fn what_the_data_or_the_statement_is_wrong_in_is_met_again() -> anyhow::Result<()> {
    for sql in [
        "SELEC 1",
        "SELECT 'x'::INTEGER",
        "SELECT 300::UTINYINT",
        "SET memory_limit = '4MB'; SET max_temp_directory_size = '0B'; \
         CREATE TABLE t AS SELECT range AS i, md5(range::VARCHAR) AS m FROM range(2000000) ORDER BY m",
    ] {
        let error = failure(sql)?;
        assert!(is_one(&error), "{sql}: {error:#}");
    }
    Ok(())
}

#[test]
fn what_may_pass_is_retried() -> anyhow::Result<()> {
    for sql in [
        "SELECT * FROM not_made_yet",
        "SELECT no_column_yet FROM range(1)",
        "SELECT * FROM read_parquet('no-such-file.parquet')",
    ] {
        let error = failure(sql)?;
        assert!(!is_one(&error), "{sql}: {error:#}");
    }
    // The kind is the engine's own word, never a message that quotes one.
    assert!(!is_one(&anyhow::anyhow!(
        "Conversion Error: a provider's answer"
    )));
    Ok(())
}
