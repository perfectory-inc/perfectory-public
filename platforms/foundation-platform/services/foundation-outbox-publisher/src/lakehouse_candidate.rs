//! `lakehouse-candidate-publish` and `lakehouse-candidate-discard`: what a lane's contract step does with the rows its
//! run wrote where no reader sees them (lakehouse-infrastructure `iceberg_rest_catalog/{rebuild,candidate,release}.rs`).
//!
//! Once every blocking check of its tables passed they are published: the declared rebuilds the run wrote
//! (`lakehouse_rebuild_publish`), then its candidates (`table_release::publish`). When a check failed, or the run wrote
//! nothing to check, they are removed (`table_release::discard`). Either way readers move, of all tables of a set at once,
//! to what is published.
//!
//! The rebuilds and candidates are the run's `FOUNDATION_PLATFORM_LAKEHOUSE_{REBUILD,CANDIDATE}_BRANCHES`; the catalog
//! client is the lane's. stdout: one JSON line a table, `{"published": {...}}` or `{"discarded": "<table>"}`, and one a set,
//! `table_release::Settled`.

use anyhow::Context as _;
use foundation_publisher_core::{
    code_change, lakehouse_catalog::catalog_from_env,
    lakehouse_data_commit::LakehouseDataCommitter, table_release,
};

use crate::lakehouse_rebuild_publish;

/// What the run's loads say of its tables beside their rows.
#[derive(Clone, Debug, Default, Eq, PartialEq, clap::Args)]
pub(crate) struct Judged {
    /// A table whose every row a finished load judged under a code version: `<table>=<code version>`.
    #[arg(long = "finished", value_parser = finished)]
    finished: Vec<(String, String)>,
}

fn finished(text: &str) -> anyhow::Result<(String, String)> {
    let (table, version) = text
        .split_once('=')
        .context("no table with its code version")?;
    Ok((table.to_owned(), code_change::code_version(version)?))
}

pub(crate) async fn publish(judged: Judged) -> anyhow::Result<()> {
    let catalog = catalog_from_env().await?;
    lakehouse_rebuild_publish::publish(&catalog).await?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let finished = judged.finished.into_iter().collect();
    table_release::publish(&catalog, &finished, |table| {
        committer.follow_current_of(table)
    })
    .await
}

pub(crate) async fn discard(judged: Judged) -> anyhow::Result<()> {
    let catalog = catalog_from_env().await?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let finished = judged.finished.into_iter().collect();
    table_release::discard(&catalog, &finished, |table| {
        committer.follow_current_of(table)
    })
    .await
}
