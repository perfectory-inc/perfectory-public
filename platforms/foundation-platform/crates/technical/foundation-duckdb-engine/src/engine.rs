//! The one way the lanes and the data API open a `DuckDB`.
//!
//! [`open_engine`] gives it [`MEMORY_SHARE`] of the memory the process may still take, read from whatever runs it
//! (`process_memory::available_bytes`), `DuckDB`'s own thread count but no more than one per [`MEMORY_PER_THREAD`] of that
//! memory, a spill directory the call owns, capped at [`DISK_SHARE`] of what its filesystem has free, and no extension
//! installed or loaded at run time.

use std::path::Path;

use anyhow::{ensure, Context as _};
use duckdb::{Config, Connection};
use foundation_shared_kernel::settings;

/// What a `DuckDB` may hold before it spills, as a share of the memory its process may still take.
///
/// `numerator / denominator`: the one value every `DuckDB` of the publisher uses. The rest is for
/// what the buffer manager does not count: `DuckDB`'s own structures, the allocator's arenas, a
/// commit that reads a staged file whole to upload it. W81b measured a 5.01 GiB
/// peak at a 5 GB limit, so the limit is not the peak.
pub const MEMORY_SHARE: (u64, u64) = (3, 5);

/// What a `DuckDB` may spill, as a share of what the filesystem of its spill directory has free
/// when it opens.
///
/// `numerator / denominator`: the one value every `DuckDB` of the publisher uses on a shared disk. A
/// third, so two stages that open on one disk and both reach their caps still leave a third of it:
/// on ai-server the stages' disk is the runtime Postgres's (`/`, the Bronze ledger beside the
/// collectors). `DuckDB`'s own default would be 90% (v2.0.0 `TemporaryFileManager::GetDefaultMax`).
///
/// An ECS task's disk is its own ephemeral storage, which nothing else writes: there the spill takes
/// what is free past the files the job declares it holds ([`DISK_MAX_ENV`]), or `DuckDB`'s own 90%
/// when it declares none. On 2026-12-10 the ownership build's national stage hit a third of a 50 GiB
/// task disk (16.52 GB, run b7130359, attempts 1-2) with two thirds of it unused.
pub const DISK_SHARE: (u64, u64) = (1, 3);

/// What a `DuckDB` of the publisher holds per thread: it runs at most one thread per this many
/// bytes of its memory limit, and at least one.
///
/// `DuckDB`'s own sizing, v2.0 "Environment" guide
/// (<https://duckdb.org/docs/2.0/guides/performance/environment>): "Aim for 1-4 GB memory per
/// thread", 125 MB being its minimum. Its own thread count follows the CPUs only, so the lower
/// end: a `DuckDB` that holds 16 GB still runs 16 threads. Prevents: a unit with no CPU quota ran 20 threads
/// under a 1.4 GiB limit, and the court auction Silver load ran out of memory on a 52 MiB
/// 매각공고 object (2026-11-26 21:35Z) that one thread reads at that limit.
pub const MEMORY_PER_THREAD: u64 = 1_000_000_000;

/// The rows a thread gathers a directory of a `COPY … PARTITION_BY` before it writes them out: half a
/// Parquet row group, so a flush writes about one row group a directory.
///
/// `DuckDB` flushes once the rows held pass twice this for every directory (v2.0.1
/// `PartitionedCopyState::ShouldInitiateFlush`). Its default, 524,288, held about 18 million rows of
/// a spool by 시도 before the first write, beside the joins that make them: on 2026-12-12 nine runs
/// of the building profile ran out of 9.4 GiB so (a tenth of it, 2026-12-22: out of memory at the
/// default, 0.9 GB held at this).
const PARTITION_FLUSH_ROWS: &str = "61440";

/// The environment variable a job's unit sets to its definition's `disk_max`, in bytes.
///
/// The most its `DuckDB` stage measured holding on disk, its database and staged files
/// (`disk_measured` says where from). Rendered by `scripts/ci/unit_memory.py` beside the unit's
/// memory lines.
pub const DISK_MAX_ENV: &str = foundation_shared_kernel::settings::names::DUCKDB_DISK_MAX_BYTES;

/// Opens a `DuckDB` — the file `database`, or in memory — spilling into `spill` when given.
///
/// `memory_limit` is [`MEMORY_SHARE`] of `process_memory::available_bytes`, taken when the
/// connection opens; a platform that publishes no limit (not Linux) keeps `DuckDB`'s own default.
/// `threads` is `DuckDB`'s own count, no more than an ECS task's vCPUs
/// (`process_memory::ecs_task_cpus`), at most one per [`MEMORY_PER_THREAD`] of that limit
/// (`held_threads`): `DuckDB` reads its own cgroup's CPU quota (`cpu.max`, or v1's CFS quota) and
/// takes the hardware threads when there is none (v2.0.0 `DBConfig::GetSystemMaxThreads`,
/// `CGroups::GetCPULimit`). On ECS Fargate the task's quota is on the cgroup above the container,
/// so `DuckDB` sees the micro VM's threads, which can pass the task's vCPUs; the task metadata's
/// `Limits.CPU` bounds them as its `Limits.Memory` bounds the memory. `max_temp_directory_size` is [`DISK_SHARE`] of what the filesystem of `spill` has
/// free (on a task's own disk, what is free past the files its job declares, or 90%), set on the live
/// buffer manager: `DuckDB` bounds the spill by it and fails the query that would pass it. A cap
/// given before the database starts went unenforced (duckdb#28211, fixed by #28333); one `SET` on
/// the live engine is enforced. No check of ours measures the disk again (a second measure raced
/// the first, run 6db916b9); that a task's disk holds what its job declares is the contract's
/// (`test_aws_collect_lane`). This is the only place a memory limit, a thread count or a spill
/// ceiling is written (`tools/semgrep/rules/duckdb-settings.yml`).
///
/// What the memory limit does not bound. `DuckDB` spills every blocking operator (`GROUP BY`,
/// `JOIN`, `ORDER BY`, a window) to `spill`, but not all of them (v2.0 "How to Tune Workloads",
/// §Limitations, <https://duckdb.org/docs/2.0/guides/performance/how_to_tune_workloads>): an
/// aggregate that sorts (`list(… ORDER BY …)`, `string_agg(… ORDER BY …)`, any aggregate with its
/// own `ORDER BY`) holds its whole input, `string_agg` never spills, and a
/// statement of several blocking operators can still run out together. Such a statement is run
/// over one part (a 시군구, `kind_versions_parts`), never over a 시도 or the nation: the limit is the
/// largest part's, not the country's (W143; the building profile's national ordered list,
/// 2026-12-12, #2386). A comparison of two whole reads is a count and a hash sum per key, never
/// `EXCEPT ALL` of both sides, which spills every row twice (2026-12-15, #2402; the
/// crate's one fold of two sides, `row_fold`, #2415).
///
/// # Errors
/// The free space of `spill` cannot be measured, or `DuckDB` refuses a setting.
pub fn open_engine(database: Option<&Path>, spill: Option<&Path>) -> anyhow::Result<Connection> {
    let config = engine_config(spill)?;
    let connection = match database {
        Some(database) => Connection::open_with_flags(database, config)?,
        None => Connection::open_in_memory_with_flags(config)?,
    };
    let memory_limit = reported_memory_limit(&connection)?;
    let own: i64 =
        connection.query_row("SELECT current_setting('threads')::BIGINT", [], |row| {
            row.get(0)
        })?;
    let task_cpus = crate::process_memory::ecs_task_cpus();
    let threads = held_threads(memory_limit, task_cpus.map_or(own, |cpus| own.min(cpus)));
    connection.execute("SET threads = ?", [threads])?;
    let ceiling = spill.map(spill_ceiling).transpose()?.flatten();
    if let Some(bytes) = ceiling {
        connection.execute("SET max_temp_directory_size = ?", [format!("{bytes}B")])?;
    }
    connection.execute_batch(&session_sql())?;
    // What the engine was given and from what, once per engine: the evidence of a run that is
    // killed for memory (W129: no line said what `DuckDB` had planned for).
    tracing::info!(
        memory_limit_bytes = memory_limit,
        threads,
        ecs_task_cpus = ?task_cpus,
        spill_ceiling_bytes = ?ceiling,
        ecs_task_headroom_bytes = ?crate::process_memory::ecs_task_headroom(),
        "duckdb engine opened"
    );
    Ok(connection)
}

/// What every connection of an engine holds: [`STATEMENT_METRICS`] and `is_pnu(v)`, the canonical PNU
/// form of `pnu.contract.json` (SSOT item 3) as the one test every statement asks, never a pattern of
/// its own.
fn session_sql() -> String {
    format!(
        "{STATEMENT_METRICS} CREATE OR REPLACE TEMP MACRO is_pnu(v) AS coalesce(regexp_full_match(v, '{}'), false);",
        foundation_shared_kernel::pnu::pattern()
    )
}

/// Every statement's own measure, by `DuckDB`: one `Metrics` log line per metric on stdout when
/// the statement ends — its time, the most memory its buffer manager held, the most it spilled,
/// and what it allocated in all (four lines a statement; the rest of the metrics stay off).
///
/// `DuckDB` 2.0's profiler and log (`enable_profiling = 'no_output'` keeps the profile for the
/// log alone, `profiling_coverage = 'ALL'` takes a `COPY` or `CREATE TABLE … AS` as well as a
/// `SELECT`; metrics <https://duckdb.org/docs/2.0/dev/metrics>, the `Metrics` log type
/// <https://duckdb.org/docs/2.0/operations_manual/logging/overview>). It is the measure the
/// memory work had no line for: which statement held how much (W129, W143), where the process's
/// own peak (`process_memory::cgroup_peak_bytes`) says only how much in all. The statement's
/// text is not a metric here: a `CREATE SECRET` is profiled too, and its line must not hold the
/// key. The profiler's settings are a connection's own, so a second connection to the same
/// engine is opened by [`clone_engine`].
const STATEMENT_METRICS: &str = "SET enable_profiling = 'no_output'; \
     SET profiling_coverage = 'ALL'; \
     SET tracked_metrics = ['query.total_time', 'system.peak_buffer_memory', \
     'system.peak_temp_dir_size', 'system.total_memory_allocated']; \
     CALL enable_logging('Metrics', storage = 'stdout');";

/// A second connection to the engine `connection` is on, measuring its statements too.
///
/// The profiler's settings and the temporary `is_pnu` macro are a connection's own, unlike the
/// engine's memory, threads, spill and log, so the clone sets them as [`open_engine`] does.
///
/// # Errors
/// `DuckDB` refuses the connection or a setting.
pub fn clone_engine(connection: &Connection) -> anyhow::Result<Connection> {
    let clone = connection.try_clone()?;
    clone.execute_batch(&session_sql())?;
    Ok(clone)
}

/// `work` with `DuckDB` handing rows to tables and files in any order
/// (`preserve_insertion_order = false`).
///
/// `connection` then holds the order setting it held before, also when `work` fails. For work that writes tables and files. `DuckDB`'s first remedy for an import or export larger
/// than memory (v2.0 "How to Tune Workloads", §The `preserve_insertion_order` Option): a
/// `CREATE TABLE … AS` or a `COPY` that keeps the order holds the batches that come early until the
/// ones before them arrive. A `COPY` split into a directory per value keeps no order either way.
///
/// `work` must not read many rows through the client in an order it relies on: under this setting
/// even an `ORDER BY` result of a million rows arrives with its chunks out of order
/// (duckdb/duckdb#30665, 2.0.0 and 2.0.1). So there is no way to leave the setting on for a
/// session, and this is the only place it is written (`tools/semgrep/rules/duckdb-settings.yml`).
///
/// # Errors
/// `work`'s error, or `DuckDB` refuses the setting.
pub fn in_any_order<T>(
    connection: &Connection,
    work: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let held: bool = connection.query_row(
        "SELECT current_setting('preserve_insertion_order')::BOOLEAN",
        [],
        |row| row.get(0),
    )?;
    connection.execute_batch("SET preserve_insertion_order = false")?;
    let done = work();
    connection.execute(
        "SET preserve_insertion_order = ?",
        [if held { "true" } else { "false" }],
    )?;
    done
}

/// The configuration [`open_engine`] opens with.
fn engine_config(spill: Option<&Path>) -> anyhow::Result<Config> {
    let mut config = Config::default()
        .with("autoload_known_extensions", "false")?
        .with("autoinstall_known_extensions", "false")?
        .with("partitioned_write_flush_threshold", PARTITION_FLUSH_ROWS)?;
    if let Some(bytes) = memory_limit(crate::process_memory::available_bytes()) {
        config = config.max_memory(&format!("{bytes}B"))?;
    }
    if let Some(spill) = spill {
        config = config.with("temp_directory", sql_path(spill)?)?;
    }
    Ok(config)
}

/// The threads a `DuckDB` of `memory_limit` bytes runs: its own count `threads` (the CPUs it may
/// use), at most one per [`MEMORY_PER_THREAD`], at least one.
fn held_threads(memory_limit: u64, threads: i64) -> i64 {
    let held = i64::try_from(memory_limit / MEMORY_PER_THREAD).unwrap_or(i64::MAX);
    threads.min(held).max(1)
}

/// [`MEMORY_SHARE`] of `available` bytes; `None` when the platform publishes no limit.
const fn memory_limit(available: Option<u64>) -> Option<u64> {
    match available {
        Some(available) => Some(available / MEMORY_SHARE.1 * MEMORY_SHARE.0),
        None => None,
    }
}

/// What `DuckDB` may spill of what the filesystem of `spill` has free ([`ceiling_of`]); the directory
/// need not exist yet (`DuckDB` makes it at its first spill), so its nearest existing parent is
/// measured. `None` where free space is not measured (not Unix), which keeps `DuckDB`'s own default.
fn spill_ceiling(spill: &Path) -> anyhow::Result<Option<u64>> {
    if !cfg!(unix) {
        return Ok(None);
    }
    let free = crate::free_space::free_bytes(existing_ancestor(spill)?)?;
    let own_disk = settings::one(crate::process_memory::ECS_METADATA_ENV)?.is_some();
    Ok(Some(ceiling_of(free, own_disk, declared_disk()?)))
}

/// The bytes the job declares its stage holds on disk ([`DISK_MAX_ENV`]), if it declares them.
fn declared_disk() -> anyhow::Result<Option<u64>> {
    settings::one(DISK_MAX_ENV)?
        .map(|declared| {
            declared
                .parse()
                .ok()
                .with_context(|| format!("{DISK_MAX_ENV} is not a byte count"))
        })
        .transpose()
}

/// The spill ceiling of `free` bytes: on a disk the process's task owns (`own_disk`, an ECS task's
/// ephemeral storage), what is free past what its job declares it holds, or `DuckDB`'s own 90% when it
/// declares nothing; on a shared disk, [`DISK_SHARE`] of it.
const fn ceiling_of(free: u64, own_disk: bool, declared: Option<u64>) -> u64 {
    match (own_disk, declared) {
        (true, Some(declared)) => free.saturating_sub(declared),
        (true, None) => free / 10 * 9,
        (false, _) => disk_share(free),
    }
}

/// [`DISK_SHARE`] of `free` bytes.
const fn disk_share(free: u64) -> u64 {
    free / DISK_SHARE.1 * DISK_SHARE.0
}

/// The nearest part of `path` that exists: a spill directory is made at the first spill.
fn existing_ancestor(path: &Path) -> anyhow::Result<&Path> {
    path.ancestors()
        .find(|path| path.exists())
        .with_context(|| format!("no part of {} exists", path.display()))
}

/// A path as `DuckDB` SQL text: forward slashes, and no quote that would end the literal.
///
/// # Errors
/// Returns an error when the path is not UTF-8 or holds a quote.
pub fn sql_path(path: &Path) -> anyhow::Result<String> {
    let text = path
        .to_str()
        .context("the stage path must be UTF-8")?
        .replace('\\', "/");
    ensure!(
        !text.contains('\''),
        "the stage path must not contain a quote"
    );
    Ok(text)
}

/// The memory the `DuckDB` of `connection` may hold before it spills, as it reports it.
///
/// # Errors
/// Returns an error when `DuckDB` reports it in a form this does not read.
pub fn reported_memory_limit(connection: &Connection) -> anyhow::Result<u64> {
    let text: String =
        connection.query_row("SELECT current_setting('memory_limit')", [], |row| {
            row.get(0)
        })?;
    human_bytes(&text).with_context(|| format!("DuckDB reports its memory limit as {text:?}"))
}

/// `DuckDB`'s human form of a byte count (`StringUtil::BytesToHumanReadableString`): a number and
/// a unit of 1000 or 1024.
fn human_bytes(text: &str) -> Option<u64> {
    let (number, unit) = text.trim().split_once(' ')?;
    let number: f64 = number.parse().ok()?;
    let scale: u64 = match unit {
        "bytes" | "byte" => 1,
        "KB" => 1_000,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        "TB" => 1_000_000_000_000,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        "TiB" => 1 << 40,
        _ => return None,
    };
    // A memory limit is far below 2^53 bytes, where an f64 holds every integer.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let bytes = (number * scale as f64) as u64;
    (number >= 0.0).then_some(bytes)
}

#[cfg(test)]
mod tests;
