//! `lakehouse-candidate-publish` and `lakehouse-candidate-discard`: what a lane's contract step does with the rows its
//! run wrote where no reader sees them (lakehouse-infrastructure `iceberg_rest_catalog/{rebuild,candidate,release}.rs`).
//!
//! Once every blocking check of its tables passed they are published: the declared rebuilds the run wrote
//! (`lakehouse_rebuild_publish`), then its candidates, with which readers move at once (`table_release::publish`). When a
//! check failed, the candidates are removed.
//!
//! The rebuilds and candidates are the run's `FOUNDATION_PLATFORM_LAKEHOUSE_{REBUILD,CANDIDATE}_BRANCHES`; the catalog
//! client is the lane's. stdout: one JSON line a table, `{"published": {...}}` or `{"discarded": "<table>"}`, and one a set,
//! `table_release::Settled`.

use foundation_publisher_core::{
    lakehouse_catalog::catalog_from_env, lakehouse_data_commit::LakehouseDataCommitter,
    table_release,
};
use serde_json::json;

use crate::lakehouse_rebuild_publish;

pub(crate) async fn publish() -> anyhow::Result<()> {
    let catalog = catalog_from_env().await?;
    lakehouse_rebuild_publish::publish(&catalog).await?;
    let committer = LakehouseDataCommitter::from_env().await?;
    table_release::publish(&catalog, async |table| {
        committer.follow_current_of(table).await
    })
    .await
}

pub(crate) async fn discard() -> anyhow::Result<()> {
    for table in catalog_from_env().await?.discard_candidates().await? {
        println!("{}", json!({ "discarded": table }));
    }
    Ok(())
}
