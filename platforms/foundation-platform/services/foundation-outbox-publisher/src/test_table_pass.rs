//! Tables on a local Iceberg memory catalog, read through `IcebergRestCatalog` as a lane reads its
//! catalog and committed through `LakehouseDataCommitter`: what a `silver_load_lane::TablePass` test
//! opens and commits on.

use std::{collections::HashMap, path::Path, sync::Arc};

use anyhow::Context;
use async_trait::async_trait;
use foundation_publisher_core::{
    lakehouse_catalog::{load_table_answer, table_ident},
    lakehouse_data_commit::LakehouseDataCommitter,
};
use iceberg::{
    io::LocalFsStorageFactory,
    memory::{MemoryCatalogBuilder, MEMORY_CATALOG_WAREHOUSE},
    transaction::{ApplyTransactionAction, Transaction},
    Catalog, CatalogBuilder, ErrorKind, NamespaceIdent,
};
use lakehouse_domain::{LakehouseError, LakehouseTableContract};
use lakehouse_infrastructure::{
    IcebergRestCatalog, IcebergSnapshotSummary, LakehouseCatalogConfig, LakehouseCatalogProvider,
    TableMetadataSource,
};

/// The local catalog's tables as load-table answers. With `expired`, no snapshot summary holds a
/// load record, as after `expire_snapshots` removed the snapshots that wrote them: only the
/// same-commit copies in the table properties are left.
#[derive(Debug)]
struct Answers {
    catalog: Arc<dyn Catalog>,
    expired: bool,
}

#[async_trait]
impl TableMetadataSource for Answers {
    async fn load_table(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<serde_json::Value>, LakehouseError> {
        let upstream = LakehouseError::Upstream;
        let ident = table_ident(table_name).map_err(|error| upstream(error.to_string()))?;
        let table = match self.catalog.load_table(&ident).await {
            Ok(table) => table,
            Err(error) if error.kind() == ErrorKind::TableNotFound => return Ok(None),
            Err(error) => return Err(upstream(error.to_string())),
        };
        let mut answer = load_table_answer(table.metadata_location(), table.metadata())
            .map_err(|error| upstream(error.to_string()))?;
        // `pointer_mut`, not indexing: an index inserts a null where a table with no snapshot has none.
        if self.expired {
            let snapshots = answer
                .pointer_mut("/metadata/snapshots")
                .and_then(serde_json::Value::as_array_mut);
            for snapshot in snapshots.into_iter().flatten() {
                if let Some(summary) = snapshot
                    .get_mut("summary")
                    .and_then(serde_json::Value::as_object_mut)
                {
                    summary.remove("foundation.ingest-batch-objects");
                }
            }
        }
        Ok(Some(answer))
    }

    async fn authorize(&self, request: &mut reqwest::Request) -> Result<(), LakehouseError> {
        request.headers_mut().insert(
            reqwest::header::AUTHORIZATION,
            reqwest::header::HeaderValue::from_static("Bearer fixture-session"),
        );
        Ok(())
    }
}

/// A local catalog holding `contract`'s table, created empty as a load creates it.
pub(crate) struct LocalTables {
    catalog: Arc<dyn Catalog>,
}

impl LocalTables {
    pub(crate) async fn with(
        warehouse: &Path,
        contract: &LakehouseTableContract,
    ) -> anyhow::Result<Self> {
        let catalog: Arc<dyn Catalog> = Arc::new(
            MemoryCatalogBuilder::default()
                .with_storage_factory(Arc::new(LocalFsStorageFactory))
                .load(
                    "memory",
                    HashMap::from([(
                        MEMORY_CATALOG_WAREHOUSE.to_owned(),
                        warehouse
                            .to_str()
                            .context("the warehouse path must be UTF-8")?
                            .to_owned(),
                    )]),
                )
                .await?,
        );
        let (namespace, _) = contract
            .table_name
            .split_once('.')
            .context("namespace.table")?;
        catalog
            .create_namespace(&NamespaceIdent::new(namespace.to_owned()), HashMap::new())
            .await?;
        LakehouseDataCommitter::new(Arc::clone(&catalog))
            .create_table_if_absent(contract)
            .await?;
        Ok(Self { catalog })
    }

    pub(crate) fn committer(&self) -> LakehouseDataCommitter {
        LakehouseDataCommitter::new(Arc::clone(&self.catalog))
    }

    /// A commit of `table` that adds no row: its snapshot.
    pub(crate) async fn commit_no_row(
        &self,
        table: lakehouse_domain::TableName,
    ) -> anyhow::Result<i64> {
        let table = self.catalog.load_table(&table_ident(table)?).await?;
        let transaction = Transaction::new(&table);
        transaction
            .fast_append()
            .set_snapshot_properties(HashMap::from([("rows".to_owned(), "none".to_owned())]))
            .apply(transaction)?
            .commit(self.catalog.as_ref())
            .await?
            .metadata()
            .current_snapshot_id()
            .context("the commit left no snapshot")
    }

    /// The property `key` of `table`.
    pub(crate) async fn property(
        &self,
        table: lakehouse_domain::TableName,
        key: &str,
    ) -> anyhow::Result<Option<String>> {
        let table = self.catalog.load_table(&table_ident(table)?).await?;
        Ok(table.metadata().properties().get(key).cloned())
    }

    /// The catalog as a lane reads it.
    pub(crate) fn rest(&self) -> anyhow::Result<IcebergRestCatalog> {
        self.reading(false)
    }

    /// [`Self::rest`] after expiry: the load records live in the table properties only.
    pub(crate) fn rest_after_expiry(&self) -> anyhow::Result<IcebergRestCatalog> {
        self.reading(true)
    }

    fn reading(&self, expired: bool) -> anyhow::Result<IcebergRestCatalog> {
        Ok(IcebergRestCatalog::with_table_source(
            LakehouseCatalogConfig {
                provider: LakehouseCatalogProvider::IcebergRest,
                catalog_uri: "http://catalog.invalid:8181/catalog".to_owned(),
                warehouse: "fixture-warehouse".to_owned(),
                catalog_token: None,
            },
            Arc::new(Answers {
                catalog: Arc::clone(&self.catalog),
                expired,
            }),
        )?)
    }

    /// `table`'s commits on `main`, newest first.
    pub(crate) async fn commits(
        &self,
        table: lakehouse_domain::TableName,
    ) -> anyhow::Result<Vec<IcebergSnapshotSummary>> {
        self.rest()?
            .load_main_snapshot_history(table)
            .await?
            .with_context(|| format!("{table} does not exist"))
    }
}

/// What one commit recorded and added: its `foundation.ingest-batch-objects` and `added-records`.
pub(crate) fn recorded(commit: &IcebergSnapshotSummary) -> (Option<&str>, Option<&str>) {
    let value = |key: &str| commit.summary.get(key).map(String::as_str);
    (
        value("foundation.ingest-batch-objects"),
        value("added-records"),
    )
}
