//! The committer's view of a declared rebuild's branch (root ADR-0124, 2026-12-15 addendum 5;
//! lakehouse-infrastructure `iceberg_rest_catalog/rebuild.rs`): the lane that rebuilds a table
//! loads it as iceberg-rust's `main`, and its commits land on the branch.
//!
//! iceberg-rust 0.11 builds every append for `main` (`SetSnapshotRef` and `AssertRefSnapshotId` name
//! `MAIN_BRANCH`) and keeps the `TableCommit` builder crate-private. So the view loads the table with
//! the branch's head as `main` and takes the commit's requirements and updates apart
//! (`TableCommit::take_requirements`, `take_updates`), and the one REST path for what iceberg-rust
//! lacks sends them for the branch (`IcebergRestCatalog::commit_to_rebuild_branch`).

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use iceberg::spec::TableMetadata;
use iceberg::table::Table;
use iceberg::{
    Catalog, Error, ErrorKind, Namespace, NamespaceIdent, TableCommit, TableCreation, TableIdent,
};
use lakehouse_infrastructure::iceberg_rest_catalog::{
    stale_durable_copies, IcebergRestCatalog, REBUILD_MARK,
};
use serde_json::{json, Value};

use super::INGEST_BATCH_TOKEN_KEY;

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
        let mut shown = serde_json::to_value(metadata).map_err(invalid)?;
        shown["refs"]["main"] = json!({"snapshot-id": head, "type": "branch"});
        shown["current-snapshot-id"] = json!(head);
        if let Some(properties) = shown.get_mut("properties").and_then(Value::as_object_mut) {
            for key in &stale {
                properties.remove(key);
            }
        }
        let shown: TableMetadata = serde_json::from_value(shown).map_err(invalid)?;
        let mut view = Table::builder()
            .identifier(table.identifier().clone())
            .metadata(shown)
            .file_io(table.file_io().clone());
        if let Some(location) = table.metadata_location() {
            view = view.metadata_location(location);
        }
        view.build()
    }
}

fn table_name(table: &TableIdent) -> String {
    format!("{}.{}", table.namespace().join("."), table.name())
}

/// The table's name as a contract (or smoke copy) declares it; any other table is no rebuild's.
fn declared(table: &TableIdent) -> iceberg::Result<lakehouse_domain::TableName> {
    let name = table_name(table);
    lakehouse_domain::TableName::declared(&name).ok_or_else(|| {
        Error::new(
            ErrorKind::DataInvalid,
            format!("{name} is no contract's table nor a smoke copy"),
        )
    })
}

fn invalid(error: serde_json::Error) -> Error {
    Error::new(
        ErrorKind::DataInvalid,
        format!("the view of a rebuild's branch: {error}"),
    )
}

#[async_trait]
impl Catalog for RebuildBranchView {
    async fn list_namespaces(
        &self,
        parent: Option<&NamespaceIdent>,
    ) -> iceberg::Result<Vec<NamespaceIdent>> {
        self.inner.list_namespaces(parent).await
    }

    async fn create_namespace(
        &self,
        namespace: &NamespaceIdent,
        properties: HashMap<String, String>,
    ) -> iceberg::Result<Namespace> {
        self.inner.create_namespace(namespace, properties).await
    }

    async fn get_namespace(&self, namespace: &NamespaceIdent) -> iceberg::Result<Namespace> {
        self.inner.get_namespace(namespace).await
    }

    async fn namespace_exists(&self, namespace: &NamespaceIdent) -> iceberg::Result<bool> {
        self.inner.namespace_exists(namespace).await
    }

    async fn update_namespace(
        &self,
        namespace: &NamespaceIdent,
        properties: HashMap<String, String>,
    ) -> iceberg::Result<()> {
        self.inner.update_namespace(namespace, properties).await
    }

    async fn drop_namespace(&self, namespace: &NamespaceIdent) -> iceberg::Result<()> {
        self.inner.drop_namespace(namespace).await
    }

    async fn list_tables(&self, namespace: &NamespaceIdent) -> iceberg::Result<Vec<TableIdent>> {
        self.inner.list_tables(namespace).await
    }

    async fn create_table(
        &self,
        namespace: &NamespaceIdent,
        creation: TableCreation,
    ) -> iceberg::Result<Table> {
        self.inner.create_table(namespace, creation).await
    }

    async fn load_table(&self, table: &TableIdent) -> iceberg::Result<Table> {
        self.viewed(self.inner.load_table(table).await?)
    }

    async fn drop_table(&self, table: &TableIdent) -> iceberg::Result<()> {
        self.inner.drop_table(table).await
    }

    async fn purge_table(&self, table: &TableIdent) -> iceberg::Result<()> {
        self.inner.purge_table(table).await
    }

    async fn table_exists(&self, table: &TableIdent) -> iceberg::Result<bool> {
        self.inner.table_exists(table).await
    }

    async fn rename_table(&self, src: &TableIdent, dest: &TableIdent) -> iceberg::Result<()> {
        self.inner.rename_table(src, dest).await
    }

    async fn register_table(
        &self,
        table: &TableIdent,
        metadata_location: String,
    ) -> iceberg::Result<Table> {
        self.inner.register_table(table, metadata_location).await
    }

    /// A commit to a table with no rebuild branch goes to the catalog as it is; one built over the
    /// view of a branch goes to the branch.
    async fn update_table(&self, mut commit: TableCommit) -> iceberg::Result<Table> {
        let ident = commit.identifier().clone();
        let stored = self.inner.load_table(&ident).await?;
        if self.branch(&stored).is_none() {
            return self.inner.update_table(commit).await;
        }
        let requirements = commit
            .take_requirements()
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(invalid)?;
        let updates = commit
            .take_updates()
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(invalid)?;
        self.rest
            .commit_to_rebuild_branch(declared(&ident)?, requirements, updates)
            .await
            .map_err(|error| {
                let message = error.to_string();
                // A requirement that no longer holds: iceberg-rust's transaction loads the view again
                // and retries, as it does on the catalog's own conflict.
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
            })?;
        self.load_table(&ident).await
    }
}
