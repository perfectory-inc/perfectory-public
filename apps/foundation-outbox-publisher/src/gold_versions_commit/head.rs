//! A versions table at `main`'s head: what a commit is appended on, and where the rows it is compared with are read.

use anyhow::Context;
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{table_at, with_contract_columns},
};
use lakehouse_domain::LakehouseTableContract;
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotSummary, SnapshotPin};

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
