//! Every `DuckDB` the publisher opens holds the one share of what its process may still take,
//! spills at most the one share of what its disk has free, and counts its threads itself, no more
//! than its memory holds at `DuckDB`'s own sizing.

use std::path::Path;

use super::{
    ceiling_of, clone_engine, disk_share, held_threads, human_bytes, in_any_order, memory_limit,
    open_engine, reported_memory_limit, sql_path, DISK_SHARE, MEMORY_PER_THREAD, MEMORY_SHARE,
};

const GIB: u64 = 1024 * 1024 * 1024;

/// An engine as a stage of `directory` opens it.
fn engine_in(directory: &Path) -> anyhow::Result<duckdb::Connection> {
    open_engine(None, Some(&directory.join("spill")))
}

#[test]
fn the_limit_is_the_share_of_what_the_process_may_still_take() {
    assert_eq!(MEMORY_SHARE, (3, 5));
    assert_eq!(memory_limit(Some(5 * GIB)), Some(3 * GIB));
    // A platform that publishes no limit keeps DuckDB's own default.
    assert_eq!(memory_limit(None), None);
}

#[test]
fn an_engine_runs_at_most_one_thread_per_gigabyte_of_its_limit() {
    assert_eq!(MEMORY_PER_THREAD, 1_000_000_000);
    // 2026-11-26 21:35Z: 1.4 GiB under a unit with no CPU quota on a host of 20 threads.
    assert_eq!(held_threads(1_503_238_553, 20), 1);
    // The CPUs bound it where the memory holds more.
    assert_eq!(held_threads(16 * GIB, 4), 4);
    assert_eq!(held_threads(8 * GIB, 20), 8);
    // Never none: a limit below one gigabyte still runs one thread.
    assert_eq!(held_threads(256 << 20, 8), 1);
    assert_eq!(held_threads(0, 0), 1);
}

#[test]
fn an_engine_holds_the_share_and_takes_duckdbs_own_thread_count_within_it() -> anyhow::Result<()> {
    let before = crate::process_memory::available_bytes();
    let directory = tempfile::tempdir()?;
    let engine = engine_in(directory.path())?;
    let after = crate::process_memory::available_bytes();
    let limit = reported_memory_limit(&engine)?;
    if let (Some(before), Some(after)) = (before, after) {
        // What the process may still take moves while other processes run; the limit lies within
        // the share of the two readings, give or take DuckDB's rounding of the figure it reports.
        let low = memory_limit(Some(before.min(after))).unwrap_or(0) / 10 * 9;
        let high = memory_limit(Some(before.max(after))).unwrap_or(0) / 10 * 11;
        assert!(
            (low..=high).contains(&limit),
            "the engine holds {limit} bytes, not the share of {before}..{after}"
        );
    }
    let threads = |connection: &duckdb::Connection| -> anyhow::Result<i64> {
        Ok(
            connection.query_row("SELECT current_setting('threads')::BIGINT", [], |row| {
                row.get(0)
            })?,
        )
    };
    assert_eq!(
        threads(&engine)?,
        held_threads(limit, threads(&duckdb::Connection::open_in_memory()?)?),
        "an engine takes the thread count DuckDB reads from the cgroup, at most one per gigabyte"
    );
    Ok(())
}

#[test]
fn the_spill_cap_is_the_share_of_what_the_disk_has_free() -> anyhow::Result<()> {
    assert_eq!(DISK_SHARE, (1, 3));
    assert_eq!(disk_share(9 * GIB), 3 * GIB);
    if !cfg!(unix) {
        return Ok(());
    }
    let directory = tempfile::tempdir()?;
    let before = crate::free_space::free_bytes(directory.path())?;
    let engine = engine_in(directory.path())?;
    let after = crate::free_space::free_bytes(directory.path())?;
    let text: String = engine.query_row(
        "SELECT current_setting('max_temp_directory_size')",
        [],
        |row| row.get(0),
    )?;
    let cap = human_bytes(&text).ok_or_else(|| anyhow::anyhow!("{text:?} is no byte count"))?;
    // What the disk has free moves while other processes write; DuckDB reports the cap rounded.
    let low = disk_share(before.min(after)) / 10 * 9;
    let high = disk_share(before.max(after)) / 10 * 11;
    assert!(
        (low..=high).contains(&cap),
        "the engine may spill {text}, not the share of {before}..{after} bytes free"
    );
    Ok(())
}

/// W143: a national read runs in any order and hands the session back as it found it, also when it
/// fails, so a read that needs its source's order (`provider_csv`) on the same session keeps it.
#[test]
fn a_read_in_any_order_gives_back_the_order_it_found() -> anyhow::Result<()> {
    let connection = duckdb::Connection::open_in_memory()?;
    let ordered = |connection: &duckdb::Connection| -> anyhow::Result<bool> {
        Ok(connection.query_row(
            "SELECT current_setting('preserve_insertion_order')::BOOLEAN",
            [],
            |row| row.get(0),
        )?)
    };
    assert!(ordered(&connection)?, "DuckDB's default keeps the order");
    assert!(!in_any_order(&connection, || ordered(&connection))?);
    assert!(ordered(&connection)?);
    let refused: anyhow::Result<()> = in_any_order(&connection, || anyhow::bail!("refused"));
    assert!(refused.is_err());
    assert!(
        ordered(&connection)?,
        "a failed read gives the order back too"
    );
    Ok(())
}

/// duckdb/duckdb#30665: in any order, a million rows of an `ORDER BY` result reach the client with
/// their chunks out of order. What this repository does in any order holds at that size: files split
/// by a value (`chosen_rows`, the national kind reads) and tables keep every row, a sorted file keeps
/// its order, and a read after the scope is sorted.
#[test]
fn a_million_rows_written_in_any_order_are_whole_and_read_back_sorted() -> anyhow::Result<()> {
    const ROWS: u64 = 1_000_000;
    let root = tempfile::tempdir()?;
    let dir = sql_path(root.path())?;
    let connection = duckdb::Connection::open_in_memory()?;
    connection.execute_batch("SET threads = 4")?;
    in_any_order(&connection, || {
        Ok(connection.execute_batch(&format!(
            "CREATE TABLE keys AS SELECT (range * 7919) % {ROWS} AS key FROM range({ROWS}); \
             COPY (SELECT key FROM keys ORDER BY key) TO '{dir}/sorted.parquet' (FORMAT parquet); \
             COPY (SELECT key, key % 17 AS part FROM keys) TO '{dir}/split' \
               (FORMAT parquet, PARTITION_BY (part));"
        ))?)
    })?;
    for rows in [
        "keys".to_owned(),
        format!("read_parquet('{dir}/sorted.parquet')"),
        format!("read_parquet('{dir}/split/*/*.parquet')"),
    ] {
        let read = connection
            .prepare(&format!("SELECT key::UBIGINT FROM {rows} ORDER BY key"))?
            .query_map([], |row| row.get::<_, u64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert!(read.into_iter().eq(0..ROWS), "{rows}");
    }
    let written = connection
        .prepare(&format!(
            "SELECT key::UBIGINT FROM read_parquet('{dir}/sorted.parquet')"
        ))?
        .query_map([], |row| row.get::<_, u64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert!(
        written.into_iter().eq(0..ROWS),
        "the sorted file's own order"
    );
    Ok(())
}

/// Every statement of an engine, and of a second connection to it, is measured by `DuckDB`: its
/// profiler keeps the statement's time, peak buffer memory, spill and allocation for the `Metrics`
/// log on stdout, and never the statement's text. What `DuckDB` prints from these settings was
/// measured with `DuckDB` 2.0.0 (#2484); the test holds the settings on both connections.
#[test]
fn every_statement_is_measured_by_duckdb_without_its_text() -> anyhow::Result<()> {
    let connection = open_engine(None, None)?;
    let settings = |connection: &duckdb::Connection| -> anyhow::Result<Vec<(String, String)>> {
        let mut statement = connection.prepare(
            "SELECT name, value FROM duckdb_settings() WHERE name IN ('enable_profiling', \
             'profiling_coverage', 'tracked_metrics', 'enable_logging', 'enabled_log_types', \
             'logging_storage') ORDER BY name",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                ))
            })?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        Ok(rows)
    };
    for found in [
        settings(&connection)?,
        settings(&clone_engine(&connection)?)?,
    ] {
        let value = |name: &str| {
            found
                .iter()
                .find(|(setting, _)| setting == name)
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
        };
        assert_eq!(value("enable_profiling"), "no_output", "{found:?}");
        assert_eq!(value("profiling_coverage"), "ALL", "{found:?}");
        assert_eq!(value("enable_logging"), "1", "{found:?}");
        assert_eq!(value("enabled_log_types"), "Metrics", "{found:?}");
        assert_eq!(value("logging_storage"), "stdout", "{found:?}");
        let metrics = value("tracked_metrics");
        for wanted in [
            "query.total_time",
            "system.peak_buffer_memory",
            "system.peak_temp_dir_size",
            "system.total_memory_allocated",
        ] {
            assert!(
                metrics.contains(wanted),
                "{wanted} is not tracked: {metrics}"
            );
        }
        assert!(
            !metrics.contains("query.sql"),
            "a profiled statement's text would carry a secret's key: {metrics}"
        );
    }
    Ok(())
}

#[test]
fn a_task_that_owns_its_disk_never_spills_by_the_share_of_a_shared_one() {
    // Run b7130359 (2026-12-10): a 50 GiB task disk, a third the ceiling, the national stage full at
    // it. The task's own disk, its job declaring 8 GiB: the rest is the spill's, and the declared
    // files still fit.
    assert_eq!(ceiling_of(48 * GIB, true, Some(8 * GIB)), 40 * GIB);
    // A job that declares nothing takes DuckDB's own share: one bucket of the apartment prices' compare (118 million
    // rows) spills 19.5 GiB, past a third of the disk.
    assert_eq!(ceiling_of(40 * GIB, true, None), 36 * GIB);
    // A shared disk: a third, whatever the job declares.
    assert_eq!(ceiling_of(48 * GIB, false, Some(8 * GIB)), 16 * GIB);
    assert_eq!(ceiling_of(48 * GIB, false, None), 16 * GIB);
    // A task disk smaller than the declared files: no spill (the contract's test keeps every
    // lane's disk above what its job declares).
    assert_eq!(ceiling_of(4 * GIB, true, Some(8 * GIB)), 0);
}

#[test]
fn duckdb_s_human_limit_is_read_as_bytes() {
    assert_eq!(human_bytes("2.0 GiB"), Some(2 << 30));
    assert_eq!(human_bytes("512.0 MiB"), Some(512 << 20));
    assert_eq!(human_bytes("1.5 GB"), Some(1_500_000_000));
    assert_eq!(human_bytes("900 bytes"), Some(900));
    assert_eq!(human_bytes("lots"), None);
}
