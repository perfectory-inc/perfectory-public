//! The commit of several versions tables as one: tables a reader takes together move together.

use std::collections::BTreeMap;

use anyhow::Context;
use foundation_publisher_core::lakehouse_data_commit::{
    AppendOutcome, DataAppend, LakehouseDataCommitter, StagedFile,
};
use lakehouse_infrastructure::IcebergRestCatalog;

use super::{head_holding, Commit, Diff};

/// One table's part of [`append_together`].
pub(crate) struct TogetherAppend<'a> {
    pub commit: &'a Commit<'a>,
    pub files: &'a [StagedFile],
    pub run: &'a str,
    pub summary: BTreeMap<String, String>,
    pub diff: &'a Diff,
}

/// [`append`] of several tables as one catalog commit
/// (`LakehouseDataCommitter::append_together`): their snapshots, in the order given.
pub(crate) async fn append_together(
    committer: &LakehouseDataCommitter,
    catalog: &IcebergRestCatalog,
    appends: Vec<TogetherAppend<'_>>,
) -> anyhow::Result<Vec<i64>> {
    let mut ingested = Vec::with_capacity(appends.len());
    for TogetherAppend { commit, .. } in &appends {
        ingested.push(
            catalog
                .load_ingested_batch_objects(commit.table)
                .await?
                .with_context(|| format!("{} does not exist", commit.table))?,
        );
    }
    let accounts: Vec<_> = appends
        .iter()
        .map(|append| append.diff.account(append.commit.versions))
        .collect();
    let batches: Vec<_> = appends
        .iter()
        .map(|append| [append.run.to_owned()])
        .collect();
    let requests = appends
        .iter()
        .zip(ingested.iter().zip(accounts.iter().zip(&batches)))
        .map(|(append, (already_ingested, (account, batch)))| {
            (
                DataAppend {
                    table_name: append.commit.table,
                    contract: append.commit.versions,
                    files: append.files,
                    batch,
                    already_ingested,
                    summary: append.summary.clone(),
                    account,
                },
                append.commit.head.map(|head| head.snapshot),
            )
        })
        .collect();
    let outcomes = committer.append_together(catalog, requests).await?;
    let mut snapshots = Vec::with_capacity(outcomes.len());
    for (append, outcome) in appends.iter().zip(outcomes) {
        snapshots.push(match outcome {
            AppendOutcome::Appended { snapshot, .. } => snapshot.snapshot_id,
            AppendOutcome::AlreadyIngested => {
                head_holding(catalog, append.commit.table, append.run).await?
            }
        });
    }
    Ok(snapshots)
}
