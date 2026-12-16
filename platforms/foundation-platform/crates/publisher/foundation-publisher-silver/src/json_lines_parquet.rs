//! An export's rows written as Parquet by `DuckDB` (root ADR-0559 §1).
//!
//! The export hands over the JSON Lines its `jsonl` handoff holds, and one `COPY` per file makes
//! each file's Parquet.
//!
//! A file's lines are staged in a scratch directory beside the output, then read with the table's
//! own JSON Lines reader (`release_compare_stage::json_lines_relation`): the file has the table
//! contract's columns and types, a key the row does not hold a null, and the release copy reads it
//! back with that contract. There is no Parquet schema, row builder or row-group policy of ours:
//! `DuckDB` writes the file (zstd, its own row groups), as it writes every other staged file.
//!
//! One `COPY` per file, never one partitioned `COPY` for all: that did not keep the rows' order
//! inside its files (3,000,000 ordered rows in four partitions, 12 of 15 files out of order,
//! W143 2026-12-15), and a part's rows are the export's lines in their order.

use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use lakehouse_domain::LakehouseTableContract;
use tempfile::TempDir;

use crate::{
    duckdb_parquet_stage::{open_engine, sql_path},
    release_compare_stage::json_lines_relation,
};

/// Where the Parquet goes: one file, or files of `rows` rows each, `part-NNNNNN.parquet`.
enum Output {
    Single(PathBuf),
    Chunked { root: PathBuf, rows: usize },
}

/// The lines of the file being written.
struct Staged {
    writer: BufWriter<File>,
    path: PathBuf,
    rows: usize,
}

/// JSON Lines in, Parquet files of `contract`'s table out.
pub struct JsonLinesParquet {
    contract: &'static LakehouseTableContract,
    output: Output,
    /// The staged lines and the engine's spill; removed with the writer.
    scratch: TempDir,
    engine: Option<Connection>,
    staged: Option<Staged>,
    files: usize,
    failed: bool,
}

impl JsonLinesParquet {
    /// A writer of one Parquet file at `path`, or of files of `chunk_rows` rows each.
    ///
    /// With `chunk_rows`, `path` is a directory, emptied first.
    ///
    /// # Errors
    /// `chunk_rows` is zero, `path` is a file where a directory is asked for, or a directory
    /// cannot be made or emptied.
    pub fn new(
        contract: &'static LakehouseTableContract,
        path: PathBuf,
        chunk_rows: Option<usize>,
    ) -> anyhow::Result<Self> {
        ensure!(chunk_rows != Some(0), "Parquet chunk_rows must be positive");
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        fs::create_dir_all(&parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
        let output = match chunk_rows {
            Some(rows) => {
                empty_directory(&path)?;
                Output::Chunked { root: path, rows }
            }
            None => Output::Single(path),
        };
        Ok(Self {
            contract,
            output,
            scratch: tempfile::Builder::new()
                .prefix(".parquet-lines-")
                .tempdir_in(&parent)
                .with_context(|| {
                    format!("failed to make a scratch directory in {}", parent.display())
                })?,
            engine: None,
            staged: None,
            files: 0,
            failed: false,
        })
    }

    /// Adds one JSON object line; a chunk that is full is written at once.
    ///
    /// # Errors
    /// The writer failed before, a single file was already written, or the staging or the
    /// `COPY` fails.
    pub fn write_line(&mut self, line: &str) -> anyhow::Result<()> {
        ensure!(!self.failed, "the Parquet writer has already failed");
        let result = self.write_line_inner(line);
        self.failed = result.is_err();
        result
    }

    /// Writes the lines not yet written; nothing when there are none.
    ///
    /// # Errors
    /// The writer failed before, or the `COPY` fails.
    pub fn flush(&mut self) -> anyhow::Result<()> {
        ensure!(!self.failed, "the Parquet writer has already failed");
        let result = self.finish_file();
        self.failed = result.is_err();
        result
    }

    fn write_line_inner(&mut self, line: &str) -> anyhow::Result<()> {
        if self.staged.is_none() {
            if matches!(self.output, Output::Single(_)) && self.files > 0 {
                bail!("a single Parquet file is written once");
            }
            let path = self
                .scratch
                .path()
                .join(format!("{:06}.jsonl", self.files + 1));
            let file = File::create(&path)
                .with_context(|| format!("failed to create {}", path.display()))?;
            self.staged = Some(Staged {
                writer: BufWriter::new(file),
                path,
                rows: 0,
            });
        }
        let staged = self.staged.as_mut().context("no staged file")?;
        staged.writer.write_all(line.as_bytes())?;
        staged.writer.write_all(b"\n")?;
        staged.rows += 1;
        let full = matches!(self.output, Output::Chunked { rows, .. } if staged.rows >= rows);
        if full {
            self.finish_file()?;
        }
        Ok(())
    }

    fn finish_file(&mut self) -> anyhow::Result<()> {
        let Some(staged) = self.staged.take() else {
            return Ok(());
        };
        let Staged { writer, path, .. } = staged;
        writer
            .into_inner()
            .map_err(std::io::IntoInnerError::into_error)
            .with_context(|| format!("failed to write {}", path.display()))?;
        self.files += 1;
        let target = match &self.output {
            Output::Single(target) => target.clone(),
            Output::Chunked { root, .. } => root.join(format!("part-{:06}.parquet", self.files)),
        };
        if self.engine.is_none() {
            let spill = self.scratch.path().join("spill");
            fs::create_dir_all(&spill)?;
            self.engine = Some(open_engine(None, Some(&spill))?);
        }
        let engine = self.engine.as_ref().context("no engine")?;
        let lines = path
            .to_str()
            .context("the staged path must be UTF-8")?
            .to_owned();
        let relation = json_lines_relation(self.contract, &[lines])?;
        let partial = target.with_extension("partial");
        engine
            .execute_batch(&format!(
                "COPY ({relation}) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
                sql_path(&partial)?
            ))
            .with_context(|| {
                format!(
                    "DuckDB failed to write {} as Parquet of {}",
                    path.display(),
                    self.contract.table_name
                )
            })?;
        fs::rename(&partial, &target)
            .with_context(|| format!("cannot finish {}", target.display()))?;
        fs::remove_file(&path).with_context(|| format!("failed to remove {}", path.display()))?;
        Ok(())
    }
}

/// Empties the directory `path`, making it when it is not there.
fn empty_directory(path: &Path) -> anyhow::Result<()> {
    if path.exists() {
        ensure!(
            path.is_dir(),
            "chunked Parquet output path is not a directory: {}",
            path.display()
        );
        fs::remove_dir_all(path).with_context(|| format!("failed to clear {}", path.display()))?;
    }
    fs::create_dir_all(path).with_context(|| format!("failed to create {}", path.display()))
}

#[cfg(test)]
mod tests;
