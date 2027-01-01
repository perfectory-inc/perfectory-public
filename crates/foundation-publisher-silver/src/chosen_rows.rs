//! The current rows of a versioned table once rows were added to it, chosen on a stage's disk.
//!
//! What follows an append (`current_rows_follow`) and what reads a candidate before it is published
//! (`silver_load_pass::HeadRowsAt`: its checks, a run's next pass) choose here, so the rows a check
//! judged are the rows the current table takes.
//!
//! The contract's rule holds every row it ranks in memory or spill, so rows too many to rank at once
//! are ranked one part of the key at a time (as `kind_versions_stage::regional` chooses the 용도지역
//! rows: the rule over a whole table spilled past its ceiling). They are read from the lakehouse
//! once, onto the stage's disk split by the first part; each part is split again from there
//! (2026-12-18: a read of the whole history per 시도 read 17 times what the table holds, through the
//! NAT, about 21 USD for the first fills of January).

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::LakehouseCurrentRowLatest;

use crate::duckdb_parquet_stage::in_any_order;

/// The leading characters of the key's first column rows too many to rank at once are split
/// by, then each of those still too large (a 시도, then a 시군구 of a PNU key).
const PARTS: [usize; 2] = [2, 5];

/// The most rows ranked at once: 58.6 million rows of 52 columns took more than 20 GiB of
/// memory and spill together, so these take about a third of an xlarge task's `DuckDB` memory.
pub const ROWS_AT_ONCE: u64 = 4_000_000;

/// The rows the rule picks of the keys the added rows touch, as compressed files that last as long as
/// this does: a table would hold all of them uncompressed.
pub struct ChosenRows {
    next: String,
    /// The touched keys' relation; `None` when every key was chosen again.
    touched: Option<String>,
    keys: String,
    _dir: tempfile::TempDir,
}

impl ChosenRows {
    /// Chooses the current rows once `added` joins those of `held` (`None` for a table with none).
    ///
    /// Only the keys `added` touches are chosen again, every other row of `held` being current as it
    /// is; every key when `added` is more than is ranked at once and at least all `held` holds, for
    /// the touched keys are then as many as the rows.
    pub fn choose(
        connection: &Connection,
        latest: &LakehouseCurrentRowLatest,
        columns: &[&str],
        (held, added): (Option<&str>, &str),
        at: &Path,
        at_once: u64,
    ) -> anyhow::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("foundation-chosen-")
            .tempdir_in(at)?;
        let next = dir.path().join("next");
        std::fs::create_dir(&next)?;
        let choice = Choice {
            connection,
            latest,
            columns,
            dir: dir.path(),
            next: &next,
            at_once,
        };
        let (names, keys) = (columns.join(", "), latest.key.join(", "));
        let gained = count(connection, added)?;
        let many = gained > at_once;
        let mut touched = None;
        let rows = match held {
            None => added.to_owned(),
            Some(held) if many && gained >= count(connection, held)? => {
                format!("(SELECT {names} FROM {held} UNION ALL SELECT {names} FROM {added})")
            }
            Some(held) => {
                let file = dir.path().join("touched.parquet");
                choice.copy(&format!("SELECT DISTINCT {keys} FROM {added}"), &file, "")?;
                let file = format!("read_parquet('{}')", sql_path(&file)?);
                let rows = format!(
                    "(SELECT {names} FROM {held} SEMI JOIN {file} USING ({keys}) \
                     UNION ALL SELECT {names} FROM {added})"
                );
                touched = Some(file);
                rows
            }
        };
        choice.choose(&rows, "all", many.then_some(&PARTS[..]))?;
        Ok(Self {
            next: format!(
                "read_parquet('{}/*.parquet', hive_partitioning = false)",
                sql_path(&next)?
            ),
            touched,
            keys,
            _dir: dir,
        })
    }

    /// The rows chosen.
    pub fn next(&self) -> &str {
        &self.next
    }

    /// The filter of the held rows they take the place of.
    pub fn replaced(&self) -> String {
        self.touched.as_ref().map_or_else(String::new, |touched| {
            let keys = &self.keys;
            format!("WHERE ({keys}) IN (SELECT {keys} FROM {touched})")
        })
    }

    /// Every current row: the ones chosen, and those of `held` whose keys nothing touched.
    pub fn all(&self, columns: &[&str], held: Option<&str>) -> String {
        let (names, keys, next) = (columns.join(", "), &self.keys, &self.next);
        match (held, &self.touched) {
            (Some(held), Some(touched)) => format!(
                "(SELECT {names} FROM {held} ANTI JOIN {touched} USING ({keys}) \
                 UNION ALL SELECT {names} FROM {next})"
            ),
            _ => format!("(SELECT {names} FROM {next})"),
        }
    }
}

/// The rows of `relation`.
pub fn count(connection: &Connection, relation: &str) -> anyhow::Result<u64> {
    let rows: i64 =
        connection.query_row(&format!("SELECT count(*) FROM {relation}"), [], |row| {
            row.get(0)
        })?;
    Ok(u64::try_from(rows)?)
}

/// What a choice is made with.
struct Choice<'a> {
    connection: &'a Connection,
    latest: &'a LakehouseCurrentRowLatest,
    columns: &'a [&'a str],
    /// The stage's directory, for the copies.
    dir: &'a Path,
    /// Where the answer's files are kept.
    next: &'a Path,
    /// [`ROWS_AT_ONCE`].
    at_once: u64,
}

impl Choice<'_> {
    /// Keeps the current rows of `rows` (a relation holding every version of its keys) as files named
    /// from `name`. More rows than are ranked at once are copied to the disk once, split by the first
    /// of `leading` that divides them, and chosen split by split, each removed once it is; where no
    /// leading characters divide them, by the hash of the whole key: every
    /// `silver.real_transaction` key starts with the same ones, and its 58.6 million rows ranked
    /// at once filled the 15 GiB the task could spill (2026-12-22). `None` ranks them at once:
    /// a split of that hash, which nothing divides further, or rows known to be few.
    fn choose(&self, rows: &str, name: &str, leading: Option<&[usize]>) -> anyhow::Result<()> {
        let pieces = match leading {
            Some(_) => count(self.connection, rows)?.div_ceil(self.at_once),
            None => 1,
        };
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

/// `path` as `DuckDB` reads it: forward slashes, no quote.
pub fn sql_path(path: &Path) -> anyhow::Result<String> {
    let text = path
        .to_str()
        .context("a path is not UTF-8")?
        .replace('\\', "/");
    ensure!(!text.contains('\''), "the path {text:?} holds a quote");
    Ok(text)
}

#[cfg(test)]
mod tests;
