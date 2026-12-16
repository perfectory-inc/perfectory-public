//! Keeps a versioned table's current table (`<table>__current`, root ADR-0656, SSOT item 2) at its
//! parent's head, after the publisher's commit of the parent: the keys the commit touched are chosen
//! again by the contract's rule, every other current row stays as it is.
//!
//! - A commit while the current table stands at the commit's parent: the touched keys are those of
//!   the commit's staged files (still on the disk of the run that staged them). Their current rows
//!   are the rule over their rows in the current table and in those files, which is the rule over
//!   their whole history (every older version is outranked by a current row or by a removal). The
//!   current table drops those keys' rows and takes the new ones.
//! - Its first build, or a commit it missed: every key, from the parent's rows at the head, one part
//!   of the key at a time (as `kind_versions_stage::regional` chooses the 용도지역 rows: the rule over
//!   a whole table spilled past its ceiling), then the same replacement.
//!
//! The run's lane writes both tables, one run at a time (its Dagster pool, root ADR-0630 §3), so the
//! current table has one writer.

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use foundation_publisher_core::lakehouse_data_commit::CurrentRows;
use lakehouse_domain::{ComputedCurrentTable, LakehouseCurrentRowLatest, LakehouseTableContract};

use crate::duckdb_parquet_stage::{
    in_any_order, table_at, DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG,
};

/// The leading characters of the key's first column a first build splits the history by, then
/// splits each of those by (a 시도, then a 시군구 of a PNU key).
const PARTS: (usize, usize) = (2, 5);

/// The `DuckDB` keeper of current tables the publisher registers.
pub struct DuckDbCurrentRows;

#[async_trait::async_trait]
impl CurrentRows for DuckDbCurrentRows {
    async fn follow(
        &self,
        parent: &LakehouseTableContract,
        current: &LakehouseTableContract,
        head: i64,
        appended: Option<&[PathBuf]>,
    ) -> anyhow::Result<()> {
        let (parent, current) = (*parent, *current);
        let appended = appended.map(<[PathBuf]>::to_vec);
        tokio::task::spawn_blocking(move || follow(&parent, &current, head, appended.as_deref()))
            .await?
    }

    async fn compute(
        &self,
        computed: &ComputedCurrentTable,
        pins: &[(String, i64)],
        today: &str,
    ) -> anyhow::Result<()> {
        let (computed, pins, today) = (*computed, pins.to_vec(), today.to_owned());
        tokio::task::spawn_blocking(move || compute(&computed, &pins, &today)).await?
    }
}

/// The batch a computed current table is named by (`ComputedCurrentTable::compute`): the publisher
/// holds each, written by the stage that owns its meaning.
fn compute_batch(name: &str) -> anyhow::Result<String> {
    Ok(match name {
        "legal_dong_code_current" => crate::legal_dong_code_change_stage::code_current_compute(),
        other => bail!("no computed current table is named {other}"),
    })
}

/// [`CurrentRows::compute`]: the batch over its inputs read at `pins` and `today`, then its result
/// replaces the table's rows.
fn compute(
    computed: &ComputedCurrentTable,
    pins: &[(String, i64)],
    today: &str,
) -> anyhow::Result<()> {
    ensure!(
        today.len() == 8 && today.bytes().all(|byte| byte.is_ascii_digit()),
        "the day {today:?} is not YYYYMMDD"
    );
    let mut batch = compute_batch(computed.compute)?.replace("{today}", today);
    for (input, pin) in pins {
        // Each pin is the input's head this run resolved a moment before (root ADR-0656).
        let pin = lakehouse_infrastructure::SnapshotPin::head(*pin);
        batch = batch.replace(&format!("{{{input}}}"), &table_at(input, pin)?);
    }
    for input in computed.inputs {
        ensure!(
            !batch.contains(&format!("{{{input}}}")),
            "{input} was not pinned"
        );
    }
    let stage = DuckDbParquetStage::open_keeping_current_tables(
        &std::env::temp_dir(),
        &LakehouseRead::from_env()?,
    )?;
    let connection = stage.connection();
    let columns: Vec<&str> = computed
        .contract
        .columns
        .iter()
        .map(|column| column.name)
        .collect();
    let target = format!("{LAKEHOUSE_CATALOG}.{}", computed.contract.table_name);
    connection.execute_batch(&batch)?;
    connection.execute_batch(&format!(
        "CREATE TEMP TABLE foundation_next AS SELECT {} FROM {};",
        columns.join(", "),
        computed.result
    ))?;
    replace(connection, &target, "", &columns)
        .with_context(|| format!("{target} was not computed from {pins:?} as of {today}"))
}

/// [`CurrentRows::follow`], on a stage that attaches the catalog read-write.
fn follow(
    parent: &LakehouseTableContract,
    current: &LakehouseTableContract,
    head: i64,
    appended: Option<&[PathBuf]>,
) -> anyhow::Result<()> {
    let latest = parent
        .current_row_latest()
        .with_context(|| format!("{} keeps no versions per key", parent.table_name))?;
    let stage = DuckDbParquetStage::open_keeping_current_tables(
        &std::env::temp_dir(),
        &LakehouseRead::from_env()?,
    )?;
    let connection = stage.connection();
    let columns: Vec<&str> = parent.columns.iter().map(|column| column.name).collect();
    let target = format!("{LAKEHOUSE_CATALOG}.{}", current.table_name);
    match appended {
        Some(files) => {
            let files = parquet_list(files)?;
            let keys = latest.key.join(", ");
            let projection = columns.join(", ");
            connection.execute_batch(&format!(
                "CREATE TEMP TABLE foundation_touched AS SELECT DISTINCT {keys} FROM read_parquet({files}); \
                 CREATE TEMP TABLE foundation_next AS {};",
                latest.current_rows_sql(
                    &format!(
                        "(SELECT {projection} FROM {target} WHERE ({keys}) IN (SELECT {keys} FROM foundation_touched) \
                         UNION ALL SELECT {projection} FROM read_parquet({files}))"
                    ),
                    &columns,
                    "TRUE"
                )
            ))?;
            replace(
                connection,
                &target,
                &format!("WHERE ({keys}) IN (SELECT {keys} FROM foundation_touched)"),
                &columns,
            )
        }
        None => {
            let history = table_at(parent.table_name.as_str(), lakehouse_infrastructure::SnapshotPin::head(head))?;
            build_all(connection, latest, &history, &columns, stage_dir(&stage)?)?;
            replace(connection, &target, "", &columns)
        }
    }
    .with_context(|| format!("{target} did not follow {} at {head}", parent.table_name))
}

/// Replaces the rows of `target` that `filter` keeps with `foundation_next`'s, in one transaction,
/// then reads them back: their count and content digest must be the rule's answer's (the shadow's
/// comparison, root ADR-0656), and the run's log line says both.
fn replace(
    connection: &Connection,
    target: &str,
    filter: &str,
    columns: &[&str],
) -> anyhow::Result<()> {
    let projection = columns.join(", ");
    connection.execute_batch(&format!(
        "BEGIN TRANSACTION; \
         DELETE FROM {target} {filter}; \
         INSERT INTO {target} ({projection}) SELECT {projection} FROM foundation_next; \
         COMMIT;"
    ))?;
    let digest = format!(
        "SELECT count(*), CAST(coalesce(sum(CAST(hash({}) AS HUGEINT)), 0) AS VARCHAR)",
        columns
            .iter()
            .map(|column| format!("CAST({column} AS VARCHAR)"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let read = |relation: &str| -> anyhow::Result<(i64, String)> {
        Ok(
            connection.query_row(&format!("{digest} FROM {relation}"), [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?,
        )
    };
    let expected = read("foundation_next")?;
    let found = read(&format!("{target} {filter}"))?;
    println!(
        "current-table-follow table={target} rows={} digest={} found_rows={} found_digest={}",
        expected.0, expected.1, found.0, found.1
    );
    ensure!(
        found == expected,
        "{target} holds {} rows (digest {}) where the rule chose {} (digest {})",
        found.0,
        found.1,
        expected.0,
        expected.1
    );
    Ok(())
}

/// Leaves `foundation_next`, the current rows of every key of `history`, chosen one part of the
/// key at a time ([`PARTS`]): each first-level part is copied to the stage's disk split by the
/// second level in one streaming `COPY`, and the rule runs on one split at a time.
fn build_all(
    connection: &Connection,
    latest: LakehouseCurrentRowLatest,
    history: &str,
    columns: &[&str],
    dir: PathBuf,
) -> anyhow::Result<()> {
    let first = latest.key.first().context("the rule names no key")?;
    let projection = columns.join(", ");
    connection.execute_batch(&format!(
        "CREATE TEMP TABLE foundation_next AS SELECT {projection} FROM {history} WHERE FALSE"
    ))?;
    let outer: Vec<String> = {
        let mut statement = connection.prepare(&format!(
            "SELECT DISTINCT substr(CAST({first} AS VARCHAR), 1, {}) FROM {history} ORDER BY 1",
            PARTS.0
        ))?;
        let rows = statement.query_map([], |row| row.get::<_, Option<String>>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect()
    };
    for part in outer {
        ensure!(!part.contains('\''), "a part of {first} holds a quote");
        let split = dir.join(format!("foundation_part_{part}"));
        if split.exists() {
            std::fs::remove_dir_all(&split)?;
        }
        let split_text = sql_path(&split)?;
        in_any_order(connection, || {
            connection
                .execute_batch(&format!(
                    "COPY (SELECT {projection}, substr(CAST({first} AS VARCHAR), 1, {}) AS foundation_part \
                     FROM {history} WHERE substr(CAST({first} AS VARCHAR), 1, {}) = '{part}') \
                     TO '{split_text}' (FORMAT parquet, COMPRESSION zstd, PARTITION_BY (foundation_part))",
                    PARTS.1, PARTS.0
                ))
                .with_context(|| format!("splitting part {part} of {first}"))
        })?;
        let mut inner = Vec::new();
        for entry in std::fs::read_dir(&split)? {
            let name = entry?.file_name();
            let name = name
                .to_str()
                .context("a split directory is not UTF-8")?
                .to_owned();
            ensure!(
                !name.contains('\''),
                "the split directory {name:?} holds a quote"
            );
            inner.push(name);
        }
        inner.sort();
        for name in inner {
            let read =
                format!("read_parquet('{split_text}/{name}/*.parquet', hive_partitioning = false)");
            connection.execute_batch(&format!(
                "INSERT INTO foundation_next {}",
                latest.current_rows_sql(&read, columns, "TRUE")
            ))?;
        }
        std::fs::remove_dir_all(&split)?;
    }
    Ok(())
}

/// The stage's own directory, where a first build's splits go.
fn stage_dir(stage: &DuckDbParquetStage) -> anyhow::Result<PathBuf> {
    Ok(stage.directory().to_path_buf())
}

/// `files` as a `DuckDB` list of paths.
fn parquet_list(files: &[PathBuf]) -> anyhow::Result<String> {
    ensure!(!files.is_empty(), "a commit with no files touched no key");
    Ok(format!(
        "[{}]",
        files
            .iter()
            .map(|file| Ok(format!("'{}'", sql_path(file)?)))
            .collect::<anyhow::Result<Vec<_>>>()?
            .join(", ")
    ))
}

/// `path` as `DuckDB` reads it: forward slashes, no quote.
fn sql_path(path: &Path) -> anyhow::Result<String> {
    let text = path
        .to_str()
        .context("a path is not UTF-8")?
        .replace('\\', "/");
    ensure!(!text.contains('\''), "the path {text:?} holds a quote");
    Ok(text)
}
