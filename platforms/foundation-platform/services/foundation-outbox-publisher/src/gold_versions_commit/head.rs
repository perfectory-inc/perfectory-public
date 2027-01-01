//! A versions table at `main`'s head: what a commit is appended on, and where the rows it is compared with are read.

use anyhow::Context;
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{table_at, with_contract_columns},
};
use lakehouse_domain::LakehouseTableContract;
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotSummary, SnapshotPin};

use super::VERSION_SEQ_PROPERTY;

/// The head of a versions table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Head {
    /// Its snapshot.
    pub snapshot: i64,
    /// The snapshot of the table's current table that holds the head's current rows; `None` while none is known to
    /// (before its first build, or behind a commit just made): the contract's rule over the history answers then.
    pub current: Option<i64>,
}

impl Head {
    /// The head of `history` (`main`'s lineage, newest first); `None` for a table with no snapshot.
    ///
    /// # Errors
    /// The catalog does not answer.
    pub(crate) async fn of(
        catalog: &IcebergRestCatalog,
        versions: &LakehouseTableContract,
        history: &[IcebergSnapshotSummary],
    ) -> anyhow::Result<Option<Self>> {
        let Some(head) = history.first() else {
            return Ok(None);
        };
        Ok(Some(Self {
            snapshot: head.snapshot_id,
            current: catalog.load_current_pin(versions, head.snapshot_id).await?,
        }))
    }

    /// The relation the head's current rows are among: the current table, which holds no other row, or the history.
    ///
    /// # Errors
    /// The table is outside the run's list.
    pub(crate) fn rows(self, versions: &LakehouseTableContract) -> anyhow::Result<String> {
        let (table, snapshot) = match self.current.zip(versions.current_table()) {
            Some((snapshot, current)) => (current.table_name, snapshot),
            None => (versions.table_name, self.snapshot),
        };
        table_at(table.as_str(), SnapshotPin::head(snapshot))
    }

    /// A query of `columns` of the head's current rows among those `range` keeps.
    ///
    /// # Errors
    /// The table keeps no versions per key, or `DuckDB` cannot describe it.
    pub(crate) fn current_rows_sql(
        self,
        connection: &Connection,
        versions: &LakehouseTableContract,
        columns: &[&str],
        range: &str,
    ) -> anyhow::Result<String> {
        let rows = self.rows(versions)?;
        current_rows_of(
            connection,
            versions,
            &rows,
            self.current.is_some(),
            (columns, range),
        )
    }
}

/// The version of a table its `snapshot` holds: the one the newest commit at or before it in `history` (`main`'s lineage,
/// newest first) records, 0 before the first. `None` when the snapshot is not in the lineage.
///
/// # Errors
/// A commit records no number.
pub(crate) fn version_at(
    history: &[IcebergSnapshotSummary],
    snapshot: i64,
) -> anyhow::Result<Option<i64>> {
    let mut until = history
        .iter()
        .skip_while(|found| found.snapshot_id != snapshot)
        .peekable();
    if until.peek().is_none() {
        return Ok(None);
    }
    until
        .find_map(|commit| commit.summary.get(VERSION_SEQ_PROPERTY))
        .map_or(Ok(0), |recorded| recorded.parse())
        .map(Some)
        .with_context(|| format!("a commit before {snapshot} records no version"))
}

/// [`Head::current_rows_sql`] over `rows`: the history, or the current table (`kept`), whose rows are not ranked again.
pub(super) fn current_rows_of(
    connection: &Connection,
    versions: &LakehouseTableContract,
    rows: &str,
    kept: bool,
    (columns, range): (&[&str], &str),
) -> anyhow::Result<String> {
    let rows = with_contract_columns(connection, versions, rows)?;
    if kept {
        return Ok(versions.current_table_rows_sql(&rows, columns, range));
    }
    Ok(versions
        .current_row_latest()
        .context("the versions table has no current-row rule")?
        .current_rows_sql(&rows, columns, range))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_s_version_is_the_newest_commit_s_at_or_before_it_past_compactions(
    ) -> anyhow::Result<()> {
        let snapshot = |snapshot_id, key: &str, value: &str| IcebergSnapshotSummary {
            snapshot_id,
            timestamp_ms: None,
            summary: [(key.to_owned(), value.to_owned())].into(),
        };
        let history = [
            snapshot(4, "operation", "replace"),
            snapshot(3, VERSION_SEQ_PROPERTY, "2"),
            snapshot(2, "operation", "replace"),
            snapshot(1, VERSION_SEQ_PROPERTY, "1"),
            snapshot(0, "operation", "append"),
        ];
        assert_eq!(version_at(&history, 4)?, Some(2));
        assert_eq!(version_at(&history, 2)?, Some(1));
        assert_eq!(version_at(&history, 0)?, Some(0));
        assert_eq!(version_at(&history, 7)?, None, "main no longer holds it");
        Ok(())
    }
}
