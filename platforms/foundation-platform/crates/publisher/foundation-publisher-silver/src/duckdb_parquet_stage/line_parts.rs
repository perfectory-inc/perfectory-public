//! A JSON Lines file a Silver load reads, streamed into the stage whole, and the stage's memory limit.

use std::{
    io::{BufRead, BufReader, Read},
    path::Path,
};

use anyhow::{ensure, Context};
use foundation_duckdb_engine::engine::reported_memory_limit;

use super::DuckDbParquetStage;

impl DuckDbParquetStage {
    /// A gzip JSON Lines object as `table(line_number BIGINT, line VARCHAR)`, whole: the non-blank
    /// lines, numbered from 1, as Python's text reader split them (a `\r\n` ends a line like `\n`).
    /// The file is streamed a line at a time, never held whole as text.
    ///
    /// # Errors
    /// Returns an error when the file is neither gzip nor plain UTF-8 text, `table` is not a plain
    /// identifier, or `DuckDB` refuses a row.
    pub fn load_lines(&self, path: &Path, table: &str) -> anyhow::Result<u64> {
        ensure!(
            !table.is_empty()
                && table
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
            "{table:?} is not a plain table name"
        );
        self.connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {table} (line_number BIGINT NOT NULL, line VARCHAR NOT NULL)"
        ))?;
        let mut lines = 0;
        {
            let mut appender = self.connection.appender(table)?;
            for_each_line(path, |number, line| {
                lines = number;
                appender.append_row(duckdb::params![i64::try_from(number)?, line])?;
                Ok(())
            })?;
            appender.flush()?;
        }
        Ok(u64::try_from(lines)?)
    }

    /// The memory `DuckDB` may hold before it spills, as it reports it (`'2.0 GiB'`).
    ///
    /// # Errors
    /// Returns an error when `DuckDB` reports it in a form this does not read.
    pub fn memory_limit_bytes(&self) -> anyhow::Result<u64> {
        reported_memory_limit(&self.connection)
    }
}

/// The text of a gzip (by its magic bytes) or plain file, and whether it is gzip.
fn open_text(path: &Path) -> anyhow::Result<(Box<dyn BufRead>, bool)> {
    let mut opened =
        std::fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut magic = [0_u8; 2];
    // gzip by its magic bytes, plain text otherwise (a run file an image wrote).
    let gzip = opened.read(&mut magic)? == 2 && magic == [0x1f, 0x8b];
    let opened =
        std::fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let reader: Box<dyn BufRead> = if gzip {
        Box::new(BufReader::new(flate2::read::MultiGzDecoder::new(opened)))
    } else {
        Box::new(BufReader::new(opened))
    };
    Ok((reader, gzip))
}

/// Calls `line` with each non-blank line of the gzip or plain text file and its number from 1.
fn for_each_line(
    path: &Path,
    mut line: impl FnMut(usize, &str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let (mut reader, gzip) = open_text(path)?;
    let what = if gzip { "gzip UTF-8" } else { "UTF-8" };
    let (mut text, mut number) = (String::new(), 0);
    loop {
        text.clear();
        if reader
            .read_line(&mut text)
            .with_context(|| format!("{} is not {what} text", path.display()))?
            == 0
        {
            return Ok(());
        }
        let read = text.strip_suffix('\n').unwrap_or(&text);
        let read = read.strip_suffix('\r').unwrap_or(read);
        if read.trim().is_empty() {
            continue;
        }
        number += 1;
        line(number, read)?;
    }
}
