//! The publisher's one way to read lakehouse rows: the
//! catalog's REST history names `main`'s head, and the publisher's own `DuckDB`, attached with the
//! read-only catalog token and the read-only key pair, reads the table at that snapshot. On the
//! Lakekeeper catalog (a run that holds the lane's client) both go through that
//! client and the read credential the catalog vends: an AWS lane's contract checks (W109f). Nothing
//! it opens can write.

use std::path::Path;
use std::sync::Mutex;

use anyhow::Context;
use foundation_outbox::object_storage::WorkStoreSettings;
use foundation_publisher_core::lakehouse_catalog::CatalogSettings;
use foundation_publisher_silver::duckdb_parquet_stage::{
    DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG,
};
use lakehouse_application::ports::LakehouseCatalog as _;
use lakehouse_infrastructure::{iceberg_rest_catalog::CurrentRowsAt, IcebergRestCatalog};

/// The catalog and the `DuckDB` a command reads with. The connection is not shared between threads,
/// so it sits behind a lock taken for each query and never held across an await.
pub(crate) struct LakehouseReader {
    catalog: IcebergRestCatalog,
    stage: Mutex<DuckDbParquetStage>,
    /// What the stage calls of the catalog: its address, and where its client asks for a token.
    catalog_uri: String,
    token_uri: Option<String>,
}

impl LakehouseReader {
    /// A reader whose `DuckDB` keeps its database and spill under `work`; its memory is the
    /// share every stage takes of what the process may still hold (`open_engine`).
    pub(crate) async fn open(work: &Path) -> anyhow::Result<Self> {
        let settings = CatalogSettings::reader_from_env()
            .context("failed to configure the lakehouse catalog with its read-only token")?;
        let read = if settings.client.is_some() {
            LakehouseRead::from_env()?
        } else {
            LakehouseRead::with_catalog(&settings.config)?
        };
        let stage = DuckDbParquetStage::open_reading_lakehouse(work, &read)?;
        let token_uri = settings
            .client
            .as_ref()
            .map(|client| client.token_uri.clone());
        Ok(Self {
            catalog: settings
                .rest_catalog()
                .await
                .context("failed to build the Iceberg catalog client")?,
            stage: Mutex::new(stage),
            catalog_uri: read.catalog_uri,
            token_uri,
        })
    }

    /// `main`'s head of `table` (`<namespace>.<name>`), from the catalog's own history: `Ok(None)`
    /// when the catalog has no such table, `Ok(Some(None))` when it has no snapshot yet.
    pub(crate) async fn main_snapshot(
        &self,
        table: lakehouse_domain::TableName,
    ) -> anyhow::Result<Option<Option<i64>>> {
        let history = self
            .catalog
            .load_main_snapshot_history(table)
            .await
            .with_context(|| format!("failed to read the snapshot history of {table}"))?;
        Ok(history.map(|snapshots| {
            snapshots
                .first()
                .map(|snapshot| snapshot.snapshot_id)
                .filter(|snapshot| *snapshot > 0)
        }))
    }

    /// Gives up everything but `tables` for as long as the reader is open (`DuckDbParquetStage::lock_to`):
    /// each table's own folder in the lakehouse, the catalog, and the folder `kept` of the work store.
    ///
    /// # Errors
    /// The catalog has no such table or cannot be read, or `DuckDB` refuses the lock.
    pub(crate) async fn lock_to(
        &self,
        tables: &[lakehouse_domain::TableName],
        kept: (&WorkStoreSettings, &str),
    ) -> anyhow::Result<()> {
        let mut folders = Vec::with_capacity(tables.len());
        for table in tables {
            let held = self
                .catalog
                .get_table_metadata(*table)
                .await
                .with_context(|| format!("failed to read where {table} stands"))?
                .with_context(|| format!("the catalog has no table {table}"))?;
            let (folder, _) = held
                .metadata_location
                .rsplit_once("/metadata/")
                .with_context(|| format!("{table} keeps its metadata in no folder of its own"))?;
            folders.push((table.as_str(), folder.to_owned()));
        }
        self.with_stage(|stage| {
            stage.lock_to(&folders, kept, &self.catalog_uri, self.token_uri.as_deref())
        })
    }

    /// Where `table`'s current rows at `snapshot` stand (`IcebergRestCatalog::load_current_rows`):
    /// `None` when it keeps no current table or none stands there.
    pub(crate) async fn current_rows(
        &self,
        table: &lakehouse_domain::LakehouseTableContract,
        snapshot: i64,
    ) -> anyhow::Result<Option<CurrentRowsAt>> {
        self.catalog
            .load_current_rows(table, snapshot)
            .await
            .with_context(|| format!("failed to read the current table of {}", table.table_name))
    }

    /// The catalog the reader pins its tables in.
    pub(crate) const fn catalog(&self) -> &IcebergRestCatalog {
        &self.catalog
    }

    /// Runs `work` on the reader's `DuckDB` stage: the steps of a part that stages its own tables
    /// (`place_identity_stage`) beside the reads.
    pub(crate) fn with_stage<T>(
        &self,
        work: impl FnOnce(&DuckDbParquetStage) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let stage = self
            .stage
            .lock()
            .map_err(|_| anyhow::anyhow!("an earlier read panicked"))?;
        work(&stage)
    }

    /// Runs the statements `sql` on the reader's `DuckDB` (temporary tables of the run).
    pub(crate) fn execute(&self, sql: &str) -> anyhow::Result<()> {
        self.with_stage(|stage| {
            stage
                .connection()
                .execute_batch(sql)
                .context("DuckDB refused the statements")
        })
    }

    /// The rows `sql` answers, each one JSON object.
    pub(crate) fn json_rows(&self, sql: &str) -> anyhow::Result<Vec<serde_json::Value>> {
        let stage = self
            .stage
            .lock()
            .map_err(|_| anyhow::anyhow!("an earlier read panicked"))?;
        stage
            .json_rows(sql)?
            .iter()
            .map(|row| serde_json::from_str(row).context("DuckDB wrote a row that is not JSON"))
            .collect()
    }

    /// Each row `sql` answers, as one `T`, handed to `each` as it streams; the first error stops it.
    pub(crate) fn each_row<T: serde::de::DeserializeOwned>(
        &self,
        sql: &str,
        mut each: impl FnMut(T) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let stage = self
            .stage
            .lock()
            .map_err(|_| anyhow::anyhow!("an earlier read panicked"))?;
        stage.each_json_row(sql, |row| {
            each(serde_json::from_str(&row).context("a lakehouse row is not the expected shape")?)
        })
    }

    /// The rows `sql` answers, each one `T`.
    pub(crate) fn rows<T: serde::de::DeserializeOwned>(&self, sql: &str) -> anyhow::Result<Vec<T>> {
        self.json_rows(sql)?
            .into_iter()
            .map(|row| {
                serde_json::from_value(row).context("a lakehouse row is not the expected shape")
            })
            .collect()
    }
}

/// What a query names as `{source}`: `table` at `snapshot`, or as it is when it has none.
///
/// # Errors
/// A table outside the run's list (`duckdb_parquet_stage::table_in`).
pub(crate) fn source(table: &str, snapshot: Option<i64>) -> anyhow::Result<String> {
    match snapshot {
        Some(snapshot) => {
            foundation_publisher_silver::duckdb_parquet_stage::table_at(table, lakehouse_infrastructure::SnapshotPin::unkept(snapshot, "the broker lookup reads heads of the same run; an operator-named snapshot that expired fails the read and nothing is promoted"))
        }
        None => {
            foundation_publisher_silver::duckdb_parquet_stage::table_in(LAKEHOUSE_CATALOG, table)
        }
    }
}
