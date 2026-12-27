//! What follows a commit of one table, and the commit of several tables as one.
//!
//! iceberg-rust 0.11 commits one table at a time. Tables a reader takes together (the place registry,
//! its bridge and its numbers) then show a new release of one beside the old release of another
//! whenever a run dies between two commits. Here each table's append is built as ever, its commit is
//! held instead of sent ([`HeldCommits`]), and the REST catalog lands all of them in one transaction.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

use anyhow::{anyhow, Context};
use async_trait::async_trait;
use iceberg::{table::Table, Catalog, Error, ErrorKind, TableCommit, TableIdent};
use lakehouse_domain::{LakehouseError, LakehouseTableContract, TableName};
use lakehouse_infrastructure::{
    iceberg_rest_catalog::TableChange, IcebergRestCatalog, IcebergSnapshotManifestList,
};

use super::{
    commit_line,
    current_table::row_snapshots,
    over_inner::catalog_over_inner,
    rebuild_view::{as_json, declared, with_metadata},
    row_account, AppendOutcome, DataAppend, LakehouseDataCommitter, RowAccount, StagedFile,
};

/// The catalog's commit of several tables as one.
#[async_trait]
pub trait CommitTables: Sync {
    /// Lands every change or none.
    ///
    /// # Errors
    /// The catalog refuses, or its answer is lost: the tables then say whether it landed.
    async fn commit_tables(&self, changes: Vec<TableChange>) -> Result<(), LakehouseError>;
}

#[async_trait]
impl CommitTables for IcebergRestCatalog {
    async fn commit_tables(&self, changes: Vec<TableChange>) -> Result<(), LakehouseError> {
        Self::commit_tables(self, changes).await
    }
}

/// An append whose files are uploaded and whose commit is made (or held).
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
        let rows_at = row_snapshots(written.committed.metadata())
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
            self.follow_append(
                written.contract,
                snapshot.snapshot_id(),
                written.parent_snapshot_id,
                written.files,
            )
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

    /// [`Self::append_at_head`] of several tables, landed by `catalog` as one commit: a run that
    /// stops before it, however many files it uploaded, leaves every table as it was. The current
    /// tables follow after it, one by one; one that stands behind is waited for, never misread.
    ///
    /// # Errors
    /// What [`Self::append_at_head`] refuses of any of them, before a commit is sent, and the
    /// catalog's refusal of the whole. The files uploaded then stay for the orphan cleanup: a
    /// commit whose answer was lost may still name them.
    pub async fn append_together(
        &self,
        catalog: &dyn CommitTables,
        requests: Vec<(DataAppend<'_>, Option<i64>)>,
    ) -> anyhow::Result<Vec<AppendOutcome>> {
        let held = Arc::new(HeldCommits {
            inner: Arc::clone(&self.catalog),
            changes: Mutex::default(),
        });
        let holding = Self::new(Arc::clone(&held) as Arc<dyn Catalog>);
        let mut appends = Vec::with_capacity(requests.len());
        for (request, head) in requests {
            appends.push(
                holding
                    .write_on(request, Some(head), BTreeMap::new(), false)
                    .await?,
            );
        }
        let changes = held.take();
        let landing = if changes.is_empty() {
            Ok(())
        } else {
            catalog.commit_tables(changes).await
        };
        let mut refused = landing.err();
        for written in appends.iter_mut().flatten() {
            let table = self.load(written.table_name).await?;
            if table
                .metadata()
                .snapshot_by_id(written.snapshot_id)
                .is_none()
            {
                return Err(refused.take().map_or_else(
                    || anyhow!("the catalog took the commit and its tables lack it"),
                    anyhow::Error::from,
                ))
                .with_context(|| format!("nothing was committed to {}", written.table_name));
            }
            written.committed = table;
        }
        let mut outcomes = Vec::with_capacity(appends.len());
        for written in appends {
            outcomes.push(match written {
                Some(written) => self.landed(written).await?,
                None => AppendOutcome::AlreadyIngested,
            });
        }
        Ok(outcomes)
    }
}

/// A catalog that keeps every table commit instead of sending it, and answers with the table as the
/// commit would leave it.
#[derive(Debug)]
struct HeldCommits {
    inner: Arc<dyn Catalog>,
    changes: Mutex<Vec<TableChange>>,
}

impl HeldCommits {
    fn take(&self) -> Vec<TableChange> {
        std::mem::take(&mut *self.changes.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

catalog_over_inner!(HeldCommits {
    async fn load_table(&self, table: &TableIdent) -> iceberg::Result<Table> {
        self.inner.load_table(table).await
    }

    async fn update_table(&self, mut commit: TableCommit) -> iceberg::Result<Table> {
        let ident = commit.identifier().clone();
        let table = self.inner.load_table(&ident).await?;
        let (requirements, updates) = (commit.take_requirements(), commit.take_updates());
        let change = TableChange {
            table: declared(&ident)?,
            requirements: as_json(&requirements)?,
            updates: as_json(&updates)?,
        };
        for requirement in requirements {
            requirement.check(Some(table.metadata()))?;
        }
        let mut metadata = table
            .metadata()
            .clone()
            .into_builder(table.metadata_location().map(str::to_owned));
        for update in updates {
            metadata = update.apply(metadata)?;
        }
        let left = with_metadata(&table, metadata.build()?.metadata)?;
        let mut changes = self.changes.lock().unwrap_or_else(PoisonError::into_inner);
        if changes.iter().any(|held| held.table == change.table) {
            return Err(Error::new(
                ErrorKind::DataInvalid,
                format!("{} is appended to once in a commit of several", change.table),
            ));
        }
        changes.push(change);
        drop(changes);
        Ok(left)
    }
});

#[cfg(test)]
mod tests;
