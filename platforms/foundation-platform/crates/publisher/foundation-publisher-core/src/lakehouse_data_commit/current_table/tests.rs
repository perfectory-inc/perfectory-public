use std::{collections::HashMap, sync::Mutex};

use iceberg::{
    memory::{MemoryCatalogBuilder, MEMORY_CATALOG_WAREHOUSE},
    Catalog, CatalogBuilder,
};

use super::*;
use crate::partition_states::BuiltFrom;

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
        appended: Option<&[PathBuf]>,
        _: Option<u64>,
    ) -> anyhow::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(appended.map(<[PathBuf]>::len));
        Ok(())
    }

    async fn compute(
        &self,
        _: &ComputedCurrentTable,
        _: &[(String, i64)],
        _: &str,
        _: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        anyhow::bail!("no computed table is followed")
    }
}

/// A commit of `parent` that leaves two 시도 built by the code versions `codes`: its snapshot.
async fn commit(
    committer: &LakehouseDataCommitter,
    parent: &LakehouseTableContract,
    codes: [&str; 2],
) -> anyhow::Result<i64> {
    let mut states = PartitionStates::default();
    for (sido, code) in ["11", "28"].into_iter().zip(codes) {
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
        ]))
        .apply(transaction)?
        .commit(committer.catalog.as_ref())
        .await?
        .metadata()
        .current_snapshot_id()
        .context("the commit left no snapshot")
}

/// Every versioned table's current table is built once, after the last 시도 of a run that commits a
/// 시도 at a time, and a commit that appended nothing moves its mark without choosing a key again.
#[tokio::test]
async fn a_current_table_is_built_once_and_a_commit_of_no_row_only_marks_it() -> anyhow::Result<()>
{
    let catalog = MemoryCatalogBuilder::default()
        .load(
            "memory",
            HashMap::from([(
                MEMORY_CATALOG_WAREHOUSE.to_owned(),
                "memory:///warehouse".to_owned(),
            )]),
        )
        .await?;
    for namespace in ["silver", "gold", "intelligence"] {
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
        // (the 시도's code versions, the files appended, what the keeper was asked by then)
        let steps: [([&str; 2], &[PathBuf], Vec<Option<usize>>); 4] = [
            (["new", "old"], &file, vec![]),
            (["new", "new"], &file, vec![None]),
            (["new", "new"], &[], vec![None]),
            (["newer", "new"], &file, vec![None, Some(1)]),
        ];
        let mut after = None;
        for (codes, files, expected) in steps {
            let head = commit(&committer, parent, codes).await?;
            committer
                .follow(&asked, parent, current, head, after, files)
                .await?;
            assert_eq!(asked.so_far(), expected, "{name} at {codes:?}");
            let table = committer.load(current.table_name).await?;
            assert_eq!(
                table.metadata().properties().get(CURRENT_OF_PROPERTY),
                (!expected.is_empty()).then(|| head.to_string()).as_ref(),
                "{name} at {codes:?}"
            );
            after = Some(head);
        }
    }
    Ok(())
}
