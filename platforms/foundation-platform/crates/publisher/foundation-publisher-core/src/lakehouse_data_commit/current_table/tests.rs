use std::{collections::HashMap, sync::Mutex};

use iceberg::{
    memory::{MemoryCatalogBuilder, MEMORY_CATALOG_WAREHOUSE},
    spec::Operation,
    Catalog, CatalogBuilder,
};
use lakehouse_domain::PAST_EDITION_PROPERTY;

use super::*;
use crate::partition_states::{BuiltFrom, PARTITION_STATE_PROPERTY, VERSION_SEQ_PROPERTY};

/// A keeper that writes nothing and says what each follow was asked: how many files' keys, or
/// (`None`) every key.
#[derive(Default)]
struct Asked(Mutex<Vec<Option<usize>>>);

impl Asked {
    fn so_far(&self) -> Vec<Option<usize>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[async_trait::async_trait]
impl CurrentRows for Asked {
    async fn follow(
        &self,
        _: &LakehouseTableContract,
        _: &LakehouseTableContract,
        _: i64,
        appended: Option<&Appended>,
        _: Option<u64>,
    ) -> anyhow::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(appended.map(|appended| match appended {
                Appended::Files(files) => files.len(),
                Appended::Commits { batches, .. } => batches.len(),
            }));
        Ok(())
    }

    async fn compute(
        &self,
        _: &ComputedCurrentTable,
        _: &[(String, i64)],
        _: &str,
        _: &str,
        _: &TableShape,
        _: Option<i64>,
    ) -> anyhow::Result<Answer> {
        anyhow::bail!("no computed table is followed")
    }
}

/// A commit of `parent` that says it added `rows` rows and leaves two 시도 built by the code versions `codes`
/// ("": owed, not built yet): its snapshot.
async fn commit(
    committer: &LakehouseDataCommitter,
    parent: &LakehouseTableContract,
    codes: [&str; 2],
    rows: usize,
) -> anyhow::Result<i64> {
    let mut states = PartitionStates {
        owed: ["11", "28"].map(str::to_owned).into(),
        ..PartitionStates::default()
    };
    let built = ["11", "28"].into_iter().zip(codes);
    for (sido, code) in built.filter(|(_, code)| !code.is_empty()) {
        let from = BuiltFrom {
            pins: BTreeMap::new(),
            code_version: code.to_owned(),
            served_edition: "edition".to_owned(),
            editions: BTreeMap::new(),
        };
        states.record(sido, code, &from, 1, None);
    }
    let table = committer.load(parent.table_name).await?;
    let transaction = Transaction::new(&table);
    transaction
        .fast_append()
        .set_snapshot_properties(HashMap::from([
            (VERSION_SEQ_PROPERTY.to_owned(), "1".to_owned()),
            (PARTITION_STATE_PROPERTY.to_owned(), states.property()?),
            ("added-records".to_owned(), rows.to_string()),
        ]))
        .apply(transaction)?
        .commit(committer.catalog.as_ref())
        .await?
        .metadata()
        .current_snapshot_id()
        .context("the commit left no snapshot")
}

/// Every versioned table's current table is built once, after the last 시도 of a run that commits a
/// 시도 at a time, and stays where it stands after a commit that moved no row. A table rebuilt a 시도 at
/// a time is chosen anew once too, after its last 시도.
#[tokio::test]
async fn a_current_table_is_built_once_and_stays_after_a_commit_of_no_row() -> anyhow::Result<()> {
    let catalog = MemoryCatalogBuilder::default()
        .load(
            "memory",
            HashMap::from([(
                MEMORY_CATALOG_WAREHOUSE.to_owned(),
                "memory:///warehouse".to_owned(),
            )]),
        )
        .await?;
    for namespace in ["silver", "gold"] {
        catalog
            .create_namespace(
                &iceberg::NamespaceIdent::new(namespace.to_owned()),
                HashMap::new(),
            )
            .await?;
    }
    let committer = LakehouseDataCommitter::new(Arc::new(catalog));
    let versioned: Vec<_> = lakehouse_domain::industrial_complex_lakehouse_contracts()
        .iter()
        .filter_map(|parent| Some((parent, parent.current_table()?)))
        .collect();
    assert!(versioned
        .iter()
        .any(|(parent, _)| parent.table_name.as_str() == "gold.parcel_boundary"));
    for (parent, current) in versioned {
        let name = parent.table_name;
        committer.create_table_if_absent(parent).await?;
        committer.create_table_if_absent(current).await?;
        let asked = Asked::default();
        let file = [PathBuf::from("appended.parquet")];
        // (the 시도's code versions, the files appended, what the keeper was asked by then, whether
        // the current table stands at the commit)
        let steps: [([&str; 2], &[PathBuf], Vec<Option<usize>>, bool); 6] = [
            (["new", "old"], &file, vec![], false),
            (["new", "new"], &file, vec![None], true),
            (["new", "new"], &[], vec![None], false),
            (["newer", "new"], &file, vec![None, Some(1)], true),
            (["", "rebuilt"], &file, vec![None, Some(1)], false),
            (["rebuilt"; 2], &file, vec![None, Some(1), None], true),
        ];
        let (mut after, mut stands_at) = (None, None);
        for (codes, files, expected, stands) in steps {
            let head = commit(&committer, parent, codes, files.len()).await?;
            // A rebuild's commits are made on none the current table stands at.
            let after_rows = after.filter(|_| !codes.contains(&"rebuilt"));
            committer
                .follow(&asked, parent, current, after_rows, files)
                .await?;
            assert_eq!(asked.so_far(), expected, "{name} at {codes:?}");
            if stands {
                stands_at = Some(head.to_string());
            }
            let table = committer.load(current.table_name).await?;
            assert_eq!(
                table.metadata().properties().get(CURRENT_OF_PROPERTY),
                stands_at.as_ref(),
                "{name} at {codes:?}"
            );
            after = Some(head);
        }
    }
    Ok(())
}

/// A published candidate, or commits a current table missed: their batches are what it follows,
/// unless one did more than append.
#[test]
fn the_commits_since_are_followed_by_the_batches_they_appended() -> anyhow::Result<()> {
    use iceberg::spec::{
        Snapshot, SnapshotReference, SnapshotRetention, Summary, TableMetadataBuilder,
    };

    let (schema, partition, sort_order) =
        super::super::contract_layout(&lakehouse_domain::GOLD_PLACE_ID_REGISTRY)?;
    let creation = iceberg::TableCreation::builder()
        .name("fixture".to_owned())
        .location("memory://fixture/table".to_owned())
        .schema(schema)
        .partition_spec(partition)
        .sort_order(sort_order)
        .build();
    let mut metadata = TableMetadataBuilder::from_table_creation(creation)?;
    let now = chrono::Utc::now().timestamp_millis();
    let commits = [
        (1, Operation::Append, Some("a"), 5),
        (2, Operation::Append, Some("b"), 3),
        (3, Operation::Replace, None, 0),
        (4, Operation::Append, Some("c"), 4),
        (5, Operation::Overwrite, None, 1),
        // An edition set under the ones held, the next release after it, and one more set under that.
        (6, Operation::Append, Some("past"), 9),
        (7, Operation::Append, Some("d"), 2),
        (8, Operation::Append, Some("past again"), 1),
    ];
    for (id, operation, batch, added) in commits {
        let mut told = HashMap::from([("added-records".to_owned(), added.to_string())]);
        if let Some(batch) = batch {
            told.insert(INGEST_BATCH_TOKEN_KEY.to_owned(), batch.to_owned());
            if batch.starts_with("past") {
                told.insert(PAST_EDITION_PROPERTY.to_owned(), "209901".to_owned());
            }
        }
        let snapshot = Snapshot::builder()
            .with_snapshot_id(id)
            .with_parent_snapshot_id((id > 1).then(|| id - 1))
            .with_sequence_number(id)
            .with_timestamp_ms(now + id)
            .with_manifest_list(format!("memory://fixture/table/metadata/snap-{id}.avro"))
            .with_summary(Summary {
                operation,
                additional_properties: told,
            })
            .with_schema_id(0)
            .build();
        metadata = metadata.add_snapshot(snapshot)?.set_ref(
            "main",
            SnapshotReference::new(id, SnapshotRetention::branch(None, None, None)),
        )?;
    }
    let metadata = metadata.build()?.metadata;
    let commits = history(&metadata)?;
    // The table's history at `head`.
    let at = |head: i64| {
        let newer = commits
            .iter()
            .take_while(|commit| commit.snapshot_id != head);
        &commits[newer.count()..]
    };
    assert_eq!(
        appended_since(at(4), 1),
        Some(Appended::Commits {
            batches: vec!["c".to_owned(), "b".to_owned()],
            rows: 7
        })
    );
    assert_eq!(appended_since(at(5), 1), None, "it removed rows");
    assert_eq!(appended_since(at(2), 4), None, "not its ancestor");
    // The rows of an edition set under the ones held are no current ones: its commit is passed over like a compaction.
    assert!(same_rows(&commits, 6, 5));
    assert!(!same_rows(&commits, 7, 6));
    assert_eq!(
        appended_since(at(8), 5),
        Some(Appended::Commits {
            batches: vec!["d".to_owned()],
            rows: 2
        })
    );
    // The table stays at the version its rows came with, and the check that counted it at either finds it.
    assert_eq!(row_snapshots(&metadata)?, [8, 7]);
    // Once the snapshots between expired, nothing vouches for the rows: every key is chosen again.
    let expired = metadata
        .into_builder(None)
        .remove_snapshots(&[7])
        .build()?
        .metadata;
    let left = history(&expired)?;
    assert!(!same_rows(&left, 8, 5));
    assert_eq!(appended_since(&left, 5), None);
    Ok(())
}
