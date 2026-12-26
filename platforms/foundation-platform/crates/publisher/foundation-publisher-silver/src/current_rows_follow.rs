//! Keeps a versioned table's current table at its parent's head, after the publisher's commit.
//!
//! The current table is `<table>__current` (SSOT item 2): the keys the parent's
//! commit touched are chosen again by the contract's rule, every other current row stays as it is.
//!
//! - A commit while the current table stands at the commit's parent: the touched keys are those of
//!   the commit's staged files (still on the disk of the run that staged them). Their current rows
//!   are the rule over their rows in the current table and in those files, which is the rule over
//!   their whole history (every older version is outranked by a current row or by a removal). The
//!   current table drops those keys' rows and takes the new ones.
//! - A published candidate, or commits it missed that only appended: the same, their rows read from
//!   the files their batches name (`duckdb_parquet_stage::appended_rows`).
//! - Its first build, or any other commit it missed: every key, from the parent's rows at the head, one part
//!   of the key at a time when they are too many to rank at once (as `kind_versions_stage::regional` chooses the 용도지역 rows: the rule over
//!   a whole table spilled past its ceiling), then the same replacement. The history is read from
//!   the lakehouse once, onto the stage's disk split by the first part; each part is split again
//!   from there (2026-12-18: a read of the whole history per 시도 read 17 times what the table holds,
//!   through the NAT, about 21 USD for the first fills of January).
//!
//! The run's lane writes both tables, one run at a time (its Dagster pool), so the
//! current table has one writer.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use foundation_publisher_core::lakehouse_data_commit::{Answer, Appended, CurrentRows, TableShape};
use lakehouse_domain::{ComputedCurrentTable, LakehouseCurrentRowLatest, LakehouseTableContract};

use crate::duckdb_parquet_stage::{
    appended_rows, create_contract_table, in_any_order, table_at, DuckDbParquetStage,
    LakehouseRead, LAKEHOUSE_CATALOG,
};

/// The leading characters of the key's first column a first build splits a history too large to rank
/// at once by, then each of those still too large (a 시도, then a 시군구 of a PNU key).
const PARTS: [usize; 2] = [2, 5];

/// The most rows a first build ranks at once: 58.6 million rows of 52 columns took more than 20 GiB of
/// memory and spill together, so these take about a third of an xlarge task's `DuckDB` memory.
const ROWS_AT_ONCE: u64 = 4_000_000;

/// How many times the history's own size a first build needs free on the stage's disk: its rows
/// copied once, one part of them copied again to split it further, and the answer, which grows as the
/// copies it is chosen from are removed. The largest history of January's first fills
/// (`silver.land_use_plan`, 5.6 GB) takes a quarter of a 50 GiB task disk.
const ROOM_FACTOR: u64 = 2;

/// The `DuckDB` keeper of current tables the publisher registers.
pub struct DuckDbCurrentRows;

#[async_trait::async_trait]
impl CurrentRows for DuckDbCurrentRows {
    async fn follow(
        &self,
        parent: &LakehouseTableContract,
        current: &LakehouseTableContract,
        head: i64,
        appended: Option<&Appended>,
        history_bytes: Option<u64>,
    ) -> anyhow::Result<()> {
        let (parent, current) = (*parent, *current);
        let appended = appended.cloned();
        tokio::task::spawn_blocking(move || {
            follow(&parent, &current, head, appended.as_ref(), history_bytes)
        })
        .await?
    }

    async fn compute(
        &self,
        computed: &ComputedCurrentTable,
        pins: &[(String, i64)],
        today: &str,
        group: &str,
        shape: &TableShape,
        held: Option<i64>,
    ) -> anyhow::Result<Answer> {
        let (computed, pins, today, group, shape) = (
            *computed,
            pins.to_vec(),
            today.to_owned(),
            group.to_owned(),
            shape.clone(),
        );
        tokio::task::spawn_blocking(move || compute(&computed, &pins, &today, &group, &shape, held))
            .await?
    }
}

/// The batch of `gold.number_without_place`.
const NUMBER_WITHOUT_PLACE_SQL: &str = include_str!("number_without_place.sql");

/// The batch a computed current table is named by (`ComputedCurrentTable::compute`): the publisher
/// holds each, written by the stage that owns its meaning.
fn compute_batch(name: &str) -> anyhow::Result<String> {
    Ok(match name {
        "legal_dong_code_current" => crate::legal_dong_code_change_stage::code_current_compute(),
        "number_without_place" => NUMBER_WITHOUT_PLACE_SQL.to_owned(),
        other => bail!("no computed current table is named {other}"),
    })
}

/// [`CurrentRows::compute`]: the batch over its inputs read at `pins` and `today`, then its result
/// staged unless the table holds it already at `held`.
#[allow(clippy::literal_string_with_formatting_args)] // `{today}` and `{<input>}` are the batch's own placeholders.
fn compute(
    computed: &ComputedCurrentTable,
    pins: &[(String, i64)],
    today: &str,
    group: &str,
    shape: &TableShape,
    held: Option<i64>,
) -> anyhow::Result<Answer> {
    ensure!(
        today.len() == 8 && today.bytes().all(|byte| byte.is_ascii_digit()),
        "the day {today:?} is not YYYYMMDD"
    );
    let mut batch = compute_batch(computed.compute)?.replace("{today}", today);
    for (input, pin) in pins {
        // Each pin is the input's head this run resolved a moment before.
        let pin = lakehouse_infrastructure::SnapshotPin::head(*pin);
        batch = batch.replace(&format!("{{{input}}}"), &table_at(input, pin)?);
    }
    for input in computed.inputs {
        ensure!(
            !batch.contains(&format!("{{{input}}}")),
            "{input} was not pinned"
        );
    }
    let stage = DuckDbParquetStage::open_reading_lakehouse(
        &std::env::temp_dir(),
        &LakehouseRead::from_env()?,
    )?;
    let connection = stage.connection();
    let table = computed.contract.table_name;
    let columns: Vec<&str> = computed
        .contract
        .columns
        .iter()
        .map(|column| column.name)
        .collect();
    let projection = columns.join(", ");
    connection.execute_batch(&batch)?;
    create_contract_table(connection, computed.contract, "foundation_next")?;
    connection.execute_batch(&format!(
        "INSERT INTO foundation_next ({projection}) SELECT {projection} FROM {};",
        computed.result
    ))?;
    // An answer the table already holds is not written again: a reader pins the table's snapshot,
    // and a new snapshot of the same rows (each day the answer did not change) would rebuild every
    // reader (SSOT item 1: the place-id release rebuilds both units when its pin moves).
    let rows = rows_by_group(connection, "foundation_next", group)?;
    if let Some(column) = computed.counted_by {
        let counts = rows_by_group(
            connection,
            "foundation_next",
            &format!("{group} || ' ' || {column}"),
        )?;
        tracing::info!("current-table-count table={table} {counts:?}");
    }
    let answer = digest(connection, "foundation_next", &columns)?;
    let unchanged = match held {
        Some(held) => {
            let held = lakehouse_infrastructure::SnapshotPin::head(held);
            digest(connection, &table_at(table.as_str(), held)?, &columns)? == answer
        }
        None => false,
    };
    tracing::info!(
        "current-table-compute table={table} rows={} digest={} unchanged={unchanged}",
        answer.0,
        answer.1
    );
    let files = if unchanged {
        None
    } else if answer.0 == 0 {
        Some(Vec::new())
    } else {
        let query = format!(
            "SELECT * FROM foundation_next ORDER BY {}",
            computed.contract.sort_order.join(", ")
        );
        Some(vec![stage.write(shape, &query, "computed")?])
    };
    Ok(Answer {
        rows,
        files,
        stage: Box::new(stage),
    })
}

/// The rows of `relation` per `group` (the SQL of a row's group).
fn rows_by_group(
    connection: &Connection,
    relation: &str,
    group: &str,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {group}, count(*) FROM {relation} GROUP BY 1"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    rows.map(|row| {
        let (group, rows) = row?;
        Ok((group, u64::try_from(rows)?))
    })
    .collect()
}

/// The row count and content digest of `relation` over `columns` (the shadow's comparison).
fn digest(
    connection: &Connection,
    relation: &str,
    columns: &[&str],
) -> anyhow::Result<(i64, String)> {
    let values = columns
        .iter()
        .map(|column| format!("CAST({column} AS VARCHAR)"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(connection.query_row(
        &format!(
            "SELECT count(*), CAST(coalesce(sum(CAST(hash({values}) AS HUGEINT)), 0) AS VARCHAR) \
             FROM {relation}"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

/// [`CurrentRows::follow`], on a stage that attaches the catalog read-write.
fn follow(
    parent: &LakehouseTableContract,
    current: &LakehouseTableContract,
    head: i64,
    appended: Option<&Appended>,
    history_bytes: Option<u64>,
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
    let projection = columns.join(", ");
    let added = match appended {
        Some(Appended::Files(files)) => Some(format!("read_parquet({})", parquet_list(files)?)),
        Some(Appended::Commits { batches, rows }) => {
            let head = lakehouse_infrastructure::SnapshotPin::head(head);
            let added = appended_rows(parent.table_name.as_str(), head, batches)?;
            connection.execute_batch(&format!(
                "CREATE TEMP TABLE foundation_appended AS SELECT {projection} FROM {added};"
            ))?;
            let read: i64 =
                connection.query_row("SELECT count(*) FROM foundation_appended", [], |row| {
                    row.get(0)
                })?;
            // Fewer when a compaction since took the rows into other files: every key then.
            (u64::try_from(read)? == *rows).then(|| "foundation_appended".to_owned())
        }
        None => None,
    };
    let followed = if let Some(added) = added {
        let keys = latest.key.join(", ");
        connection.execute_batch(&format!(
                "CREATE TEMP TABLE foundation_touched AS SELECT DISTINCT {keys} FROM {added}; \
                 CREATE TEMP TABLE foundation_next AS {};",
                latest.current_rows_sql(
                    &format!(
                        "(SELECT {projection} FROM {target} WHERE ({keys}) IN (SELECT {keys} FROM foundation_touched) \
                         UNION ALL SELECT {projection} FROM {added})"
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
    } else {
        let history = table_at(
            parent.table_name.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(head),
        )?;
        ensure_room(stage.directory(), history_bytes)?;
        build_all(
            connection,
            latest,
            &history,
            &columns,
            stage.directory(),
            ROWS_AT_ONCE,
        )?;
        replace(connection, &target, "", &columns)
    };
    followed.with_context(|| format!("{target} did not follow {} at {head}", parent.table_name))
}

/// Replaces the rows of `target` that `filter` keeps with `foundation_next`'s, in one transaction,
/// then reads them back: their count and content digest must be the rule's answer's (the shadow's
/// comparison), and the run's log line says both.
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
    let expected = digest(connection, "foundation_next", columns)?;
    let found = digest(connection, &format!("{target} {filter}"), columns)?;
    tracing::info!(
        "current-table-follow table={target} rows={} digest={} found_rows={} found_digest={}",
        expected.0,
        expected.1,
        found.0,
        found.1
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

/// Refuses a first build whose history (`history_bytes`) the stage's disk cannot hold
/// [`ROOM_FACTOR`] times over. Measured where free space is (Unix, the ECS task); a history whose
/// size the snapshot does not record is not refused.
fn ensure_room(dir: &Path, history_bytes: Option<u64>) -> anyhow::Result<()> {
    let Some(bytes) = history_bytes.filter(|_| cfg!(unix)) else {
        return Ok(());
    };
    let free = foundation_publisher_core::free_space::free_bytes(dir)?;
    let needed = bytes.saturating_mul(ROOM_FACTOR);
    ensure!(
        free >= needed,
        "a first build copies the history ({bytes} bytes) to {} and needs {needed} bytes free there, \
         {free} are: give the lane's task more ephemeral storage",
        dir.display()
    );
    Ok(())
}

/// Leaves the view `foundation_next`, the current rows of every key of `history`, chosen by
/// [`FirstBuild::choose`] and kept as compressed files: a table would hold all of them uncompressed.
fn build_all(
    connection: &Connection,
    latest: LakehouseCurrentRowLatest,
    history: &str,
    columns: &[&str],
    dir: &Path,
    at_once: u64,
) -> anyhow::Result<()> {
    let next = fresh(dir.join("foundation_next"))?;
    std::fs::create_dir(&next)?;
    let build = FirstBuild {
        connection,
        latest,
        columns,
        dir,
        next: &next,
        at_once,
    };
    build.choose(history, "all", Some(&PARTS))?;
    connection.execute_batch(&format!(
        "CREATE TEMP VIEW foundation_next AS SELECT {} FROM \
         read_parquet('{}/*.parquet', hive_partitioning = false)",
        columns.join(", "),
        sql_path(&next)?
    ))?;
    Ok(())
}

/// What a first build ([`build_all`]) chooses with.
struct FirstBuild<'a> {
    connection: &'a Connection,
    latest: LakehouseCurrentRowLatest,
    columns: &'a [&'a str],
    /// The stage's directory, for the copies.
    dir: &'a Path,
    /// Where the answer's files are kept.
    next: &'a Path,
    /// [`ROWS_AT_ONCE`].
    at_once: u64,
}

impl FirstBuild<'_> {
    /// Keeps the current rows of `rows` (a relation holding every version of its keys) as files named
    /// from `name`. More rows than are ranked at once are copied to the disk once, split by the first
    /// of `leading` that divides them, and chosen split by split, each removed once it is; where no
    /// leading characters divide them, by the hash of the whole key: every
    /// `silver.real_transaction` key starts with the same ones, and its 58.6 million rows ranked
    /// at once filled the 15 GiB the task could spill (2026-12-22). `None` is a split of that hash,
    /// which nothing divides further.
    fn choose(&self, rows: &str, name: &str, leading: Option<&[usize]>) -> anyhow::Result<()> {
        let held: i64 =
            self.connection
                .query_row(&format!("SELECT count(*) FROM {rows}"), [], |row| {
                    row.get(0)
                })?;
        let pieces = u64::try_from(held)?.div_ceil(self.at_once);
        let Some(leading) = leading.filter(|_| pieces > 1) else {
            return self.copy(
                &self.latest.current_rows_sql(rows, self.columns, "TRUE"),
                &self.next.join(format!("{name}.parquet")),
                "",
            );
        };
        let first = self.latest.key.first().context("the rule names no key")?;
        let mut part = format!("hash({}) % {pieces}", self.latest.key.join(", "));
        let mut then = None;
        for (at, length) in leading.iter().enumerate() {
            let characters = format!("substr(CAST({first} AS VARCHAR), 1, {length})");
            if self.connection.query_row(
                &format!("SELECT min({characters}) < max({characters}) FROM {rows}"),
                [],
                |row| row.get(0),
            )? {
                part = characters;
                then = Some(&leading[at + 1..]);
                break;
            }
        }
        let split = fresh(self.dir.join(format!("foundation_split_{name}")))?;
        self.copy(
            &format!(
                "SELECT {}, {part} AS foundation_part FROM {rows}",
                self.columns.join(", ")
            ),
            &split,
            ", PARTITION_BY (foundation_part)",
        )?;
        for piece in part_names(&split)? {
            self.choose(
                &parquet_of(&split, &piece)?,
                &format!("{name}.{piece}"),
                then,
            )?;
            std::fs::remove_dir_all(split.join(&piece))?;
        }
        std::fs::remove_dir_all(&split)?;
        Ok(())
    }

    /// Writes the rows of `query` to `to` as compressed Parquet.
    fn copy(&self, query: &str, to: &Path, partition: &str) -> anyhow::Result<()> {
        let to = sql_path(to)?;
        in_any_order(self.connection, || {
            self.connection
                .execute_batch(&format!(
                    "COPY ({query}) TO '{to}' (FORMAT parquet, COMPRESSION zstd{partition})"
                ))
                .with_context(|| format!("copying rows to {to}"))
        })
    }
}

/// `path`, emptied when a run before left it.
fn fresh(path: PathBuf) -> anyhow::Result<PathBuf> {
    if path.exists() {
        std::fs::remove_dir_all(&path)?;
    }
    Ok(path)
}

/// The partition directories a split wrote under `dir`, in order.
fn part_names(dir: &Path) -> anyhow::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let name = name
            .to_str()
            .context("a split directory is not UTF-8")?
            .to_owned();
        ensure!(
            !name.contains('\''),
            "the split directory {name:?} holds a quote"
        );
        names.push(name);
    }
    names.sort();
    Ok(names)
}

/// The rows of one partition directory of a split, without its partition column.
fn parquet_of(dir: &Path, name: &str) -> anyhow::Result<String> {
    Ok(format!(
        "read_parquet('{}/{name}/*.parquet', hive_partitioning = false)",
        sql_path(dir)?
    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A first build picks, part by part from the copied history, what the rule picks over the
    /// whole history at once.
    #[test]
    fn a_first_build_from_the_copied_history_picks_what_the_rule_picks() -> anyhow::Result<()> {
        // Keys of two parts at the first cut (`aa`, `ab`) and several at the second; not PNUs, so
        // the reserved range's one 시도 does not hide a part.
        let latest = LakehouseCurrentRowLatest {
            key: &["code"],
            newest_first: &["seq"],
            removal_column: Some("marker"),
            not_content: &[],
            keep_ties: false,
        };
        let columns = ["code", "seq", "marker", "value"];
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE history (code VARCHAR, seq BIGINT, marker VARCHAR, value VARCHAR); \
             INSERT INTO history VALUES \
               ('aa101', 1, NULL, 'old'), ('aa101', 2, NULL, 'new'), ('aa102', 1, NULL, 'kept'), \
               ('ab201', 1, NULL, 'gone'), ('ab201', 2, 'removed', NULL), \
               ('ab301', 3, NULL, 'other part');",
        )?;
        let dir = tempfile::tempdir()?;
        let whole = latest.current_rows_sql("history", &columns, "TRUE");
        // A split past the most rows ranked at once is split by the key's hash, to the same answer.
        for at_once in [1, ROWS_AT_ONCE] {
            connection.execute_batch("DROP VIEW IF EXISTS foundation_next")?;
            build_all(
                &connection,
                latest,
                "history",
                &columns,
                dir.path(),
                at_once,
            )?;
            assert_eq!(
                digest(&connection, "foundation_next", &columns)?,
                digest(&connection, &format!("({whole})"), &columns)?
            );
        }
        let values: Vec<String> = connection
            .prepare("SELECT value FROM foundation_next ORDER BY code")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert_eq!(values, ["new", "kept", "other part"]);
        let left = std::fs::read_dir(dir.path())?
            .map(|entry| Ok(entry?.file_name()))
            .collect::<std::io::Result<Vec<_>>>()?;
        assert_eq!(
            left,
            ["foundation_next"],
            "the copies are removed, the answer is read from its files"
        );
        Ok(())
    }

    #[test]
    fn a_history_the_disk_cannot_hold_twice_is_refused() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(
            ensure_room(dir.path(), None).is_ok(),
            "an unrecorded size is not refused"
        );
        if cfg!(unix) {
            let refused = ensure_room(dir.path(), Some(u64::MAX / 2));
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|error| error.to_string().contains("ephemeral storage")),
                "{refused:?}"
            );
        }
        Ok(())
    }

    /// A number a place has held is in no row; of the rest the ledger's are missing from the map, and
    /// a building register's alone are in no ledger.
    #[test]
    #[allow(clippy::literal_string_with_formatting_args)] // The batch's own placeholder.
    fn a_table_follows_the_day_when_its_batch_reads_it() -> anyhow::Result<()> {
        for computed in lakehouse_domain::COMPUTED_CURRENT_TABLES {
            assert_eq!(
                computed.follows_day,
                compute_batch(computed.compute)?.contains("{today}"),
                "{}",
                computed.compute
            );
        }
        Ok(())
    }

    #[test]
    #[allow(clippy::literal_string_with_formatting_args)] // The batch's own placeholders.
    fn a_number_without_a_place_says_why() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE bridge (code VARCHAR, unit VARCHAR); CREATE TABLE ledger (pnu VARCHAR); \
             CREATE TABLE titles (pnu VARCHAR); CREATE TABLE units (pnu VARCHAR); \
             INSERT INTO bridge VALUES ('9999900000100010000', 'parcel'), ('9999900000100020000', 'admin'); \
             INSERT INTO ledger VALUES ('9999900000100010000'), ('9999900000100020000'), \
               ('9999900000100020000'), ('9999900000100030000'); \
             INSERT INTO titles VALUES ('9999900000100010000'), ('9999900000100030000'), (NULL), (''); \
             INSERT INTO units VALUES ('9999900000100040000'), ('9999900000100040000');",
        )?;
        let batch = [
            ("{gold.place_id_bridge__current}", "bridge"),
            ("{silver.land_forest_ledger__current}", "ledger"),
            ("{silver.building_register_title__current}", "titles"),
            ("{silver.building_register_unit__current}", "units"),
        ]
        .iter()
        .fold(
            compute_batch("number_without_place")?,
            |sql, (input, table)| sql.replace(input, table),
        );
        connection.execute_batch(&batch)?;
        let rows: Vec<(String, String, bool)> = connection
            .prepare("SELECT pnu, reason, has_building FROM number_without_place ORDER BY pnu")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        assert_eq!(
            rows,
            [
                ("9999900000100020000", "not_on_map", false),
                ("9999900000100030000", "not_on_map", true),
                ("9999900000100040000", "not_in_ledger", true),
            ]
            .map(|(pnu, reason, building)| (
                pnu.to_owned(),
                reason.to_owned(),
                building
            ))
        );
        Ok(())
    }
}
