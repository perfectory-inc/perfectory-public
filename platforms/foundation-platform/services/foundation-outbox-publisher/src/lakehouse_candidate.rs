//! `lakehouse-candidate-publish` and `lakehouse-candidate-discard`: what a lane's contract step does
//! with the candidates its run wrote (lakehouse-infrastructure `iceberg_rest_catalog/candidate.rs`).
//! Once every blocking check of its tables passed, all of them become their tables' `main` in one
//! commit, and each table's current table follows. When one failed, their branches are removed and
//! readers keep reading what they read.
//!
//! The candidates are the run's `FOUNDATION_PLATFORM_LAKEHOUSE_CANDIDATE_BRANCHES`; the catalog client
//! is the lane's. stdout: one JSON line a table, `{"published": {...}}` or `{"discarded": "<table>"}`,
//! written before a current table follows, so a caller knows what readers read whatever comes after.

use anyhow::Context;
use foundation_publisher_core::{
    lakehouse_catalog::catalog_from_env, lakehouse_data_commit::LakehouseDataCommitter,
};
use serde_json::json;

pub(crate) async fn publish() -> anyhow::Result<()> {
    let published = catalog_from_env().await?.publish_candidates().await?;
    for table in &published {
        println!("{}", json!({ "published": table }));
    }
    if published.is_empty() {
        return Ok(());
    }
    let committer = LakehouseDataCommitter::from_env().await?;
    for published in published {
        let contract =
            lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(&published.table)
                .with_context(|| format!("no lakehouse contract for {}", published.table))?;
        // A run that ends before it: the lane's next run brings it along before it reads.
        committer.follow_current_of(contract).await?;
    }
    Ok(())
}

pub(crate) async fn discard() -> anyhow::Result<()> {
    for table in catalog_from_env().await?.discard_candidates().await? {
        println!("{}", json!({ "discarded": table }));
    }
    Ok(())
}
