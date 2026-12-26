//! Where a file read puts its rows, and what it gives besides them.
//!
//! Besides the rows: the records it read and left out, for the table's row account.

use foundation_publisher_core::lakehouse_data_commit::{Reason, Unkept};

/// What [`read_file`] read of a file: its data rows, and the records of blank cells it left out.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FileRows {
    /// The data rows, in `file_rows`.
    pub rows: u64,
    /// The records whose every cell is blank: read, and no row.
    pub blank: u64,
}

impl FileRows {
    /// The records it left out, under their reason, for the table's row account.
    #[must_use]
    pub fn unkept(&self) -> Vec<Unkept> {
        (self.blank > 0)
            .then_some(Unkept {
                code: None,
                reason: Reason::BLANK_LINE,
                rows: self.blank,
            })
            .into_iter()
            .collect()
    }
}

/// The rows of one file going onto the stage as `file_rows(_row, source_line_number, cells)`:
/// `cells` is the row's cells as a JSON array of strings.
pub(super) struct RowSink<'a> {
    pub(super) appender: duckdb::Appender<'a>,
    pub(super) rows: i64,
    /// Records of blank cells only, left out (`push_csv`).
    pub(super) blank: u64,
    /// The last line of the zip members read before: a member's lines count on from it, so a line is one row of
    /// the file.
    pub(super) before: usize,
    pub(super) last: usize,
}

impl RowSink<'_> {
    pub(super) fn push(&mut self, line: usize, cells: &[impl AsRef<str>]) -> anyhow::Result<()> {
        let cells = serde_json::to_string(&cells.iter().map(AsRef::as_ref).collect::<Vec<_>>())?;
        self.rows += 1;
        self.last = self.before + line;
        self.appender
            .append_row(duckdb::params![self.rows, i32::try_from(self.last)?, cells])?;
        Ok(())
    }
}
