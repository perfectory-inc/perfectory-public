//! What follows a commit of one table: its line in the run's log, its rows' account, and its current table.

use anyhow::Context;
use iceberg::table::Table;
use lakehouse_domain::{LakehouseTableContract, TableName};
use lakehouse_infrastructure::IcebergSnapshotManifestList;

use super::{
    commit_line, current_table::row_snapshots, row_account, AppendOutcome, LakehouseDataCommitter,
    RowAccount, StagedFile,
};

/// An append whose files are uploaded and whose commit is made.
pub(super) struct Written<'a> {
    pub(super) table_name: TableName,
    pub(super) contract: &'a LakehouseTableContract,
    pub(super) files: &'a [StagedFile],
    pub(super) account: &'a RowAccount,
    pub(super) parent_snapshot_id: Option<i64>,
    /// The snapshots that held the table's rows before it (`current_table::row_snapshots`).
    pub(super) rows_before: Vec<i64>,
    pub(super) added_records: u64,
    pub(super) data_files: Vec<String>,
    pub(super) snapshot_id: i64,
    /// The table with the append in it.
    pub(super) committed: Table,
}

impl LakehouseDataCommitter {
    /// Reports a landed append and brings its table's current table along; a candidate's follows once
    /// it is published ([`Self::follow_current_of`]).
    pub(super) async fn landed(&self, written: Written<'_>) -> anyhow::Result<AppendOutcome> {
        let table_name = written.table_name;
        let snapshot = written
            .committed
            .metadata()
            .snapshot_by_id(written.snapshot_id)
            .with_context(|| format!("{table_name} does not hold the snapshot just appended"))?;
        // An edition set under the ones held leaves the table at the version its rows came with.
        let rows_at = row_snapshots(written.committed.metadata())?
            .last()
            .copied()
            .unwrap_or_else(|| snapshot.snapshot_id());
        commit_line::report(
            table_name.as_str(),
            snapshot,
            rows_at,
            written.added_records,
        );
        row_account::record(table_name.as_str(), written.account, written.rows_before)?;
        if !self.is_candidate(&written.committed, written.snapshot_id) {
            self.follow_append(written.contract, written.parent_snapshot_id, written.files)
                .await?;
        }
        Ok(AppendOutcome::Appended {
            snapshot: IcebergSnapshotManifestList {
                table_name: table_name.to_string(),
                snapshot_id: snapshot.snapshot_id(),
                snapshot_timestamp_ms: snapshot.timestamp_ms(),
                manifest_list_location: snapshot.manifest_list().to_owned(),
                metadata_location: written
                    .committed
                    .metadata_location()
                    .map(str::to_owned)
                    .unwrap_or_default(),
            },
            parent_snapshot_id: written.parent_snapshot_id,
            added_records: written.added_records,
            data_files: written.data_files,
        })
    }
}
