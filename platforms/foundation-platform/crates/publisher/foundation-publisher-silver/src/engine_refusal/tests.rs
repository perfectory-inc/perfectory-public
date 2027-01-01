//! Each kind as the bundled engine says it.

use anyhow::Context as _;
use duckdb::Connection;

use super::{is_one, short_of};
use foundation_publisher_core::refusal::Short;

/// The error `sql` fails with, as a stage hands it up.
fn failure(sql: &str) -> anyhow::Result<anyhow::Error> {
    let failed = Connection::open_in_memory()?
        .execute_batch(sql)
        .context("the stage failed");
    failed.err().context("the statement was to fail")
}

#[test]
fn what_the_data_or_the_statement_is_wrong_in_is_met_again() -> anyhow::Result<()> {
    for sql in ["SELEC 1", "SELECT 'x'::INTEGER", "SELECT 300::UTINYINT"] {
        let error = failure(sql)?;
        assert!(is_one(&error), "{sql}: {error:#}");
        assert_eq!(short_of(&error), None, "{sql}: {error:#}");
    }
    Ok(())
}

#[test]
fn a_task_too_small_for_the_run_is_told_by_what_it_lacks() -> anyhow::Result<()> {
    let sorted = "CREATE TABLE t AS SELECT range AS i, md5(range::VARCHAR) AS m FROM range(2000000) ORDER BY m";
    for (sql, lacks) in [
        (
            format!("SET memory_limit = '4MB'; SET max_temp_directory_size = '0B'; {sorted}"),
            Short::Disk,
        ),
        (
            // What the engine cannot spill: one value longer than its memory.
            "SET memory_limit = '4MB'; SELECT length(string_agg(range::VARCHAR, ',')) FROM range(4000000)"
                .to_owned(),
            Short::Memory,
        ),
    ] {
        let error = failure(&sql)?;
        assert_eq!(short_of(&error), Some(lacks), "{sql}: {error:#}");
        assert!(!is_one(&error), "{sql}: {error:#}");
    }
    let full = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::StorageFull));
    assert_eq!(
        short_of(&full.context("the spool failed")),
        Some(Short::Disk)
    );
    assert_eq!(
        short_of(&anyhow::anyhow!("Out of Memory Error: a provider's answer")),
        None
    );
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
