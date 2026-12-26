//! The committer's view of a declared rebuild's branch
//! (lakehouse-infrastructure `iceberg_rest_catalog/rebuild.rs`): the lane that rebuilds a table
//! loads it as iceberg-rust's `main`, and its commits land on the branch.
//!
//! iceberg-rust 0.11 builds every append for `main` (`SetSnapshotRef` and `AssertRefSnapshotId` name
//! `MAIN_BRANCH`) and keeps the `TableCommit` builder crate-private. So the view loads the table with
//! the branch's head as `main` and takes the commit's requirements and updates apart
//! (`TableCommit::take_requirements`, `take_updates`), and the one REST path for what iceberg-rust
//! lacks sends them for the branch (`IcebergRestCatalog::commit_to_rebuild_branch`).

use std::sync::Arc;

use iceberg::spec::TableMetadata;
use iceberg::table::Table;
use iceberg::{Catalog, Error, ErrorKind, TableCommit, TableIdent};
use lakehouse_domain::LakehouseError;
use lakehouse_infrastructure::iceberg_rest_catalog::{
    stale_durable_copies, IcebergRestCatalog, REBUILD_MARK,
};
use serde_json::{json, Map, Value};

use super::{over_inner::catalog_over_inner, INGEST_BATCH_TOKEN_KEY};

/// A catalog that shows each table whose rebuild the run writes (`IcebergRestCatalog::rebuild_branches`)
/// as its rebuild's branch, and commits to that branch.
#[derive(Debug)]
pub(super) struct RebuildBranchView {
    inner: Arc<dyn Catalog>,
    rest: IcebergRestCatalog,
}

impl RebuildBranchView {
    pub(super) const fn new(inner: Arc<dyn Catalog>, rest: IcebergRestCatalog) -> Self {
        Self { inner, rest }
    }

    /// The branch of `table`'s rebuild, when the run writes one and the table has it.
    fn branch<'a>(&'a self, table: &'a Table) -> Option<(&'a str, i64)> {
        let branch = self
            .rest
            .rebuild_branches()
            .branch_of(&table_name(table.identifier()))?;
        let head = table.metadata().snapshot_for_ref(branch)?.snapshot_id();
        Some((branch, head))
    }

    /// `table` with its rebuild's branch head as `main` and without the durable copies of the commits
    /// before the rebuild's mark, as the infrastructure's view shows it; as it is otherwise.
    fn viewed(&self, table: Table) -> iceberg::Result<Table> {
        let Some((_, head)) = self.branch(&table) else {
            return Ok(table);
        };
        let metadata = table.metadata();
        let mut commits = Vec::new();
        let mut marked = false;
        let mut at = metadata.snapshot_by_id(head);
        while let Some(snapshot) = at {
            if commits.len() > metadata.snapshots().len() {
                break;
            }
            let summary = &snapshot.summary().additional_properties;
            commits.push((
                snapshot.snapshot_id(),
                summary.get(INGEST_BATCH_TOKEN_KEY).map(String::as_str),
            ));
            if summary.contains_key(REBUILD_MARK) {
                marked = true;
                break;
            }
            at = snapshot
                .parent_snapshot_id()
                .and_then(|parent| metadata.snapshot_by_id(parent));
        }
        let stale = if marked {
            stale_durable_copies(
                commits,
                metadata
                    .properties()
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str())),
            )
        } else {
            Vec::new()
        };
        with_branch_as_main(&table, head, |properties| {
            for key in &stale {
                properties.remove(key);
            }
        })
    }
}

/// `table` with `head`, a branch's, as its `main`, and its properties as `properties` leaves them.
pub(super) fn with_branch_as_main(
    table: &Table,
    head: i64,
    properties: impl FnOnce(&mut Map<String, Value>),
) -> iceberg::Result<Table> {
    let mut shown = serde_json::to_value(table.metadata()).map_err(invalid)?;
    shown["refs"]["main"] = json!({"snapshot-id": head, "type": "branch"});
    shown["current-snapshot-id"] = json!(head);
    if let Some(held) = shown.get_mut("properties").and_then(Value::as_object_mut) {
        properties(held);
    }
    let shown: TableMetadata = serde_json::from_value(shown).map_err(invalid)?;
    with_metadata(table, shown)
}

/// The answer of a commit this repository sent for a branch, as iceberg-rust's own.
///
/// A requirement that no longer holds: iceberg-rust's transaction loads the view again and retries, as
/// it does on the catalog's own conflict.
pub(super) fn landed_on_branch(outcome: Result<(), LakehouseError>) -> iceberg::Result<()> {
    outcome.map_err(|error| {
        let message = error.to_string();
        let conflict = message.contains("conflicted");
        Error::new(
            if conflict {
                ErrorKind::CatalogCommitConflicts
            } else {
                ErrorKind::Unexpected
            },
            message,
        )
        .with_retryable(conflict)
    })
}

/// `table` as it would be with `metadata`: what a catalog that changes what a run sees hands on.
pub(super) fn with_metadata(table: &Table, metadata: TableMetadata) -> iceberg::Result<Table> {
    let mut shown = Table::builder()
        .identifier(table.identifier().clone())
        .metadata(metadata)
        .file_io(table.file_io().clone())
        // iceberg-rust 0.11 builds no table without one, and keeps the table's own to itself.
        .runtime(iceberg::Runtime::try_current()?);
    if let Some(location) = table.metadata_location() {
        shown = shown.metadata_location(location);
    }
    shown.build()
}

pub(super) fn table_name(table: &TableIdent) -> String {
    format!("{}.{}", table.namespace().join("."), table.name())
}

/// The table's name as a contract (or smoke copy) declares it; any other table is no rebuild's.
pub(super) fn declared(table: &TableIdent) -> iceberg::Result<lakehouse_domain::TableName> {
    let name = table_name(table);
    lakehouse_domain::TableName::declared(&name).ok_or_else(|| {
        Error::new(
            ErrorKind::DataInvalid,
            format!("{name} is no contract's table nor a smoke copy"),
        )
    })
}

/// A commit's requirements or updates as the REST catalog takes them.
pub(super) fn as_json<T: serde::Serialize>(parts: &[T]) -> iceberg::Result<Vec<Value>> {
    parts
        .iter()
        .map(|part| serde_json::to_value(part).map_err(invalid))
        .collect()
}

fn invalid(error: serde_json::Error) -> Error {
    Error::new(
        ErrorKind::DataInvalid,
        format!("a table's metadata or commit as JSON: {error}"),
    )
}

catalog_over_inner!(RebuildBranchView {
    async fn load_table(&self, table: &TableIdent) -> iceberg::Result<Table> {
        self.viewed(self.inner.load_table(table).await?)
    }

    /// A commit to a table with no rebuild branch goes to the catalog as it is; one built over the
    /// view of a branch goes to the branch.
    async fn update_table(&self, mut commit: TableCommit) -> iceberg::Result<Table> {
        let ident = commit.identifier().clone();
        let stored = self.inner.load_table(&ident).await?;
        if self.branch(&stored).is_none() {
            return self.inner.update_table(commit).await;
        }
        let requirements = as_json(&commit.take_requirements())?;
        let updates = as_json(&commit.take_updates())?;
        landed_on_branch(
            self.rest
                .commit_to_rebuild_branch(declared(&ident)?, requirements, updates)
                .await,
        )?;
        self.load_table(&ident).await
    }
});
