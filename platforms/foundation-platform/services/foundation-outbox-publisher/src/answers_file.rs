//! Where a command a caller reads writes what it answers: the file the caller names with
//! `--answers <path>`, one JSON object a line, never stdout.
//!
//! The publisher's stdout is its log: its own tracing lines and, since `open_engine` turned on the
//! profiler (2026-12-16, #2484), `DuckDB`'s `Metrics` lines, one set a statement. A caller that read
//! its answers from stdout took a log line for one: from 09:44Z that day five lanes' contract steps
//! failed on `lakehouse-query` (`JSONDecodeError: Extra data`). `lakehouse-query` and
//! `lakehouse-file-shapes` answer here, and their callers read only this file.

use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;

use std::path::PathBuf;

use anyhow::Context;
use clap::Args;
use serde::Serialize;

/// The command-line argument that names the answers file, the one place its name is written.
#[derive(Args, Clone, Debug, Eq, PartialEq)]
pub(crate) struct AnswersFile {
    /// The file the answers go to, one JSON object a line, emptied first; stdout is the log.
    #[arg(long = "answers")]
    pub(crate) path: PathBuf,
}

/// The answers file the caller named, emptied when opened.
pub(crate) struct Answers {
    file: BufWriter<File>,
}

impl Answers {
    /// Opens the file `--answers` names, empty.
    ///
    /// # Errors
    /// The file cannot be created.
    pub(crate) fn open(file: &AnswersFile) -> anyhow::Result<Self> {
        Self::create(&file.path)
    }

    /// Opens `path` as the answers file, empty.
    ///
    /// # Errors
    /// The file cannot be created.
    fn create(path: &Path) -> anyhow::Result<Self> {
        let file = File::create(path)
            .with_context(|| format!("failed to create the answers file {}", path.display()))?;
        Ok(Self {
            file: BufWriter::new(file),
        })
    }

    /// One answer, as one line.
    ///
    /// # Errors
    /// The answer cannot be written.
    pub(crate) fn write(&mut self, answer: &impl Serialize) -> anyhow::Result<()> {
        serde_json::to_writer(&mut self.file, answer)?;
        self.file.write_all(b"\n")?;
        Ok(())
    }

    /// Every answer written through to the file.
    ///
    /// # Errors
    /// The file cannot be written.
    pub(crate) fn finish(mut self) -> anyhow::Result<()> {
        self.file
            .flush()
            .context("failed to write the answers file")
    }
}

#[cfg(test)]
mod tests {
    use super::Answers;

    #[derive(serde::Serialize)]
    struct Answer {
        table: &'static str,
        rows: usize,
    }

    #[test]
    fn each_answer_is_one_line_of_the_file_emptied_first() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("answers.jsonl");
        std::fs::write(&path, "left by an earlier attempt\n")?;
        let mut answers = Answers::create(&path)?;
        answers.write(&Answer {
            table: "silver.t",
            rows: 0,
        })?;
        answers.write(&Answer {
            table: "silver.u",
            rows: 2,
        })?;
        answers.finish()?;
        assert_eq!(
            std::fs::read_to_string(&path)?,
            "{\"table\":\"silver.t\",\"rows\":0}\n{\"table\":\"silver.u\",\"rows\":2}\n"
        );
        Ok(())
    }
}
