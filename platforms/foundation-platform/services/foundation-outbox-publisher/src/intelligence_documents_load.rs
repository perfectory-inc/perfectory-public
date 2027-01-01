//! What the lanes that read documents share of the lakehouse: each table at the head it is read
//! at, and a run's rows appended in one commit.

use std::{path::Path, sync::Mutex};

use anyhow::Context;
use foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter;
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    intelligence_documents_stage::{relation, stage_run_rows},
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::Value;

use crate::silver_load_lane::{contract, head, locked, TablePass};

/// The store's prefix, read through the pointer the intelligence contract names into foundation's
/// (`platforms/foundation-platform/<file>#/<path>`).
pub(crate) fn media_prefix(platform: &Path, extraction: &Value) -> anyhow::Result<String> {
    let pointer = extraction["inputs"]["media_store"]["object_prefix_from"]
        .as_str()
        .context("the extraction contract names no inputs.media_store.object_prefix_from")?;
    let (relative, fragment) = pointer.split_once('#').unwrap_or((pointer, ""));
    let relative = relative
        .strip_prefix("platforms/foundation-platform/")
        .unwrap_or(relative);
    let path = platform.join(relative);
    let mut value: &Value = &serde_json::from_slice(
        &std::fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?,
    )?;
    let document = value.clone();
    value = &document;
    for part in fragment
        .trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
    {
        value = &value[part];
    }
    value
        .as_str()
        .map(str::to_owned)
        .with_context(|| format!("{pointer} names no text"))
}

pub(crate) struct Lakehouse {
    committer: LakehouseDataCommitter,
    pub(crate) catalog: IcebergRestCatalog,
    /// Locked for each use and never held across an await: a `DuckDB` connection is not `Sync`.
    stage: Mutex<DuckDbParquetStage>,
}

impl Lakehouse {
    /// `tables` are the ones the lane appends to, born on its first run.
    pub(crate) async fn open(directory: &Path, tables: &[&str]) -> anyhow::Result<Self> {
        let committer = LakehouseDataCommitter::from_env().await?;
        for table in tables {
            committer.create_table_if_absent(contract(table)?).await?;
        }
        let stage = DuckDbParquetStage::open_reading_lakehouse(
            &directory.join("stage"),
            &LakehouseRead::from_env()?,
        )?;
        Ok(Self {
            committer,
            catalog: foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?,
            stage: Mutex::new(stage),
        })
    }

    /// `table` at the snapshot its `main` is at now (no row for a table with no snapshot).
    pub(crate) async fn at_head(
        &self,
        table: lakehouse_domain::TableName,
    ) -> anyhow::Result<String> {
        let head = head(&self.catalog, table).await?;
        relation(&*locked(&self.stage)?, contract(table.as_str())?, head)
    }

    /// Makes `functions`, which the SQL of [`Self::rows`] calls.
    pub(crate) fn make(&self, functions: &str) -> anyhow::Result<()> {
        locked(&self.stage)?
            .connection()
            .execute_batch(functions)
            .context("DuckDB made no function")
    }

    /// The rows `sql` answers.
    pub(crate) fn rows<T: serde::de::DeserializeOwned>(&self, sql: &str) -> anyhow::Result<Vec<T>> {
        locked(&self.stage)?
            .json_rows(sql)?
            .iter()
            .map(|row| serde_json::from_str(row).context("DuckDB wrote a row of another shape"))
            .collect()
    }

    /// Appends the run's file of `table` in one commit. A run the table already records is not appended again.
    pub(crate) async fn append_run(
        &self,
        table: lakehouse_domain::TableName,
        path: &Path,
        run_id: &str,
    ) -> anyhow::Result<()> {
        let table = contract(table.as_str())?;
        if stage_run_rows(&*locked(&self.stage)?, table, path, run_id)? == 0 {
            return Ok(());
        }
        let mut pass = TablePass::open(
            &self.catalog,
            Some(&self.committer),
            &self.stage,
            table,
            false,
        )
        .await?;
        pass.add(&self.stage, &[run_id.to_owned()], Some("id_run_rows"))?;
        pass.commit(&self.committer, &self.stage).await?;
        Ok(())
    }
}
