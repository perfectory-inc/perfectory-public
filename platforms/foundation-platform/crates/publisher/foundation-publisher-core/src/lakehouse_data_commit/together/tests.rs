use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use iceberg::{
    memory::{MemoryCatalogBuilder, MEMORY_CATALOG_WAREHOUSE},
    CatalogBuilder, NamespaceIdent, TableUpdate,
};

use super::*;
use crate::lakehouse_data_commit::Unit;

const TABLES: [&LakehouseTableContract; 3] = [
    &lakehouse_domain::GOLD_PLACE_ID_REGISTRY,
    &lakehouse_domain::GOLD_PLACE_ID_BRIDGE,
    &lakehouse_domain::GOLD_PLACE_NUMBER,
];

/// The REST catalog's commit over a catalog in memory: every change it is sent, or none while it is
/// `down`; `silent` lands them and loses the answer.
struct Landing {
    catalog: Arc<dyn Catalog>,
    down: AtomicBool,
    silent: AtomicBool,
    calls: AtomicUsize,
}

#[async_trait]
impl CommitTables for Landing {
    async fn commit_tables(&self, changes: Vec<TableChange>) -> Result<(), LakehouseError> {
        let told = |error: String| LakehouseError::Upstream(error);
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if self.down.load(Ordering::SeqCst) {
            return Err(told("the run was stopped".to_owned()));
        }
        for change in changes {
            land(self.catalog.as_ref(), change, call)
                .await
                .map_err(|error| told(format!("{error:#}")))?;
        }
        if self.silent.load(Ordering::SeqCst) {
            return Err(told("the answer was lost".to_owned()));
        }
        Ok(())
    }
}

/// Applies `change` as the catalog does: a new metadata file, and the table at it.
async fn land(catalog: &dyn Catalog, change: TableChange, call: usize) -> anyhow::Result<()> {
    let ident = crate::lakehouse_catalog::table_ident(change.table)?;
    let table = catalog.load_table(&ident).await?;
    let mut metadata = table.metadata().clone().into_builder(None);
    for update in change.updates {
        metadata = serde_json::from_value::<TableUpdate>(update)?.apply(metadata)?;
    }
    let location = format!(
        "{}/metadata/landed-{call}.metadata.json",
        table.metadata().location()
    );
    table
        .file_io()
        .new_output(&location)?
        .write(serde_json::to_vec(&metadata.build()?.metadata)?.into())
        .await?;
    catalog.drop_table(&ident).await?;
    catalog.register_table(&ident, location).await?;
    Ok(())
}

async fn setup() -> anyhow::Result<(LakehouseDataCommitter, Landing)> {
    let catalog: Arc<dyn Catalog> = Arc::new(
        MemoryCatalogBuilder::default()
            .load(
                "memory",
                HashMap::from([(
                    MEMORY_CATALOG_WAREHOUSE.to_owned(),
                    "memory:///warehouse".to_owned(),
                )]),
            )
            .await?,
    );
    catalog
        .create_namespace(&NamespaceIdent::new("gold".to_owned()), HashMap::new())
        .await?;
    let committer = LakehouseDataCommitter::new(Arc::clone(&catalog));
    for contract in TABLES {
        committer.create_table_if_absent(contract).await?;
    }
    Ok((
        committer,
        Landing {
            catalog,
            down: AtomicBool::new(false),
            silent: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        },
    ))
}

/// What `main` of each table names now.
async fn heads(committer: &LakehouseDataCommitter) -> anyhow::Result<Vec<Option<i64>>> {
    let mut heads = Vec::new();
    for contract in TABLES {
        let table = committer.load(contract.table_name).await?;
        heads.push(table.metadata().current_snapshot_id());
    }
    Ok(heads)
}

/// Appends `run` to the three tables, each computed against `expected`.
async fn release(
    committer: &LakehouseDataCommitter,
    landing: &Landing,
    run: &str,
    expected: &[Option<i64>],
) -> anyhow::Result<Vec<AppendOutcome>> {
    let batch = [run.to_owned()];
    let ingested = std::collections::BTreeSet::new();
    let accounts = TABLES.map(|contract| RowAccount::changing_of(Unit::Keys, contract));
    let requests = TABLES
        .iter()
        .zip(accounts.iter().zip(expected))
        .map(|(contract, (account, head))| {
            (
                DataAppend {
                    table_name: contract.table_name,
                    contract,
                    files: &[],
                    batch: &batch,
                    already_ingested: &ingested,
                    summary: BTreeMap::from([("release".to_owned(), run.to_owned())]),
                    account,
                },
                *head,
            )
        })
        .collect();
    committer.append_together(landing, requests).await
}

#[tokio::test]
async fn a_run_stopped_before_the_commit_leaves_every_table_and_the_next_run_moves_them_all(
) -> anyhow::Result<()> {
    let (committer, landing) = setup().await?;
    release(&committer, &landing, "first", &[None; 3]).await?;
    let first = heads(&committer).await?;
    assert!(first.iter().all(Option::is_some), "{first:?}");

    landing.down.store(true, Ordering::SeqCst);
    assert!(release(&committer, &landing, "second", &first)
        .await
        .is_err());
    assert_eq!(heads(&committer).await?, first);

    landing.down.store(false, Ordering::SeqCst);
    let outcomes = release(&committer, &landing, "second", &first).await?;
    let second = heads(&committer).await?;
    assert!(
        first.iter().zip(&second).all(|(old, new)| old != new),
        "{second:?}"
    );
    let told: Vec<_> = outcomes
        .iter()
        .map(|outcome| match outcome {
            AppendOutcome::Appended { snapshot, .. } => Some(snapshot.snapshot_id),
            AppendOutcome::AlreadyIngested => None,
        })
        .collect();
    assert_eq!(told, second);
    // One commit a release, not one a table.
    assert_eq!(landing.calls.load(Ordering::SeqCst), 3);
    Ok(())
}

#[tokio::test]
async fn a_table_that_moved_since_its_rows_were_computed_stops_the_whole_release(
) -> anyhow::Result<()> {
    let (committer, landing) = setup().await?;
    release(&committer, &landing, "first", &[None; 3]).await?;
    let first = heads(&committer).await?;
    // The second table's rows were computed against no snapshot.
    let refused = release(&committer, &landing, "second", &[first[0], None, first[2]]).await;
    assert!(refused.is_err());
    assert_eq!(heads(&committer).await?, first);
    assert_eq!(landing.calls.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn a_commit_whose_answer_was_lost_is_judged_by_the_tables() -> anyhow::Result<()> {
    let (committer, landing) = setup().await?;
    landing.silent.store(true, Ordering::SeqCst);
    let outcomes = release(&committer, &landing, "first", &[None; 3]).await?;
    assert_eq!(outcomes.len(), 3);
    assert!(heads(&committer).await?.iter().all(Option::is_some));
    Ok(())
}
