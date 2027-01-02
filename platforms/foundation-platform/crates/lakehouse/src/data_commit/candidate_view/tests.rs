//! A run's candidates from its first commit to their publication or removal, against a REST catalog
//! that checks and applies each commit with iceberg-rust's own requirements and updates.

use std::{collections::BTreeMap, path::Path};

use anyhow::Context;

use super::*;
use crate::{
    data_commit::served_lake::{append, Contract, Lake, MARK},
    data_commit::Answer,
    data_commit::Appended,
    data_commit::Computed,
    data_commit::CurrentRows,
    data_commit::StagedFile,
    data_commit::TableShape,
    data_commit::COMPUTED_FROM_PROPERTY,
};
use lakehouse_domain::LakehouseTableContract;

const REGISTRY: Contract = &lakehouse_domain::GOLD_PLACE_ID_REGISTRY;
const BRIDGE: Contract = &lakehouse_domain::GOLD_PLACE_ID_BRIDGE;
/// What [`CURRENT`] is computed from.
const CHANGES: Contract = &lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_CHANGE;
const CURRENT: Contract = &lakehouse_domain::SILVER_LEGAL_DONG_CODE_CURRENT;

async fn lake() -> anyhow::Result<Lake> {
    Lake::open(&[REGISTRY, BRIDGE, CURRENT], &[CHANGES]).await
}

#[tokio::test]
async fn a_runs_commits_are_read_by_it_alone_until_all_its_tables_are_published(
) -> anyhow::Result<()> {
    let lake = lake().await?;
    let (writer, _) = lake.run(None).await?;
    // One table has rows, the other none: its candidate is made before it has a `main`.
    let main = append(&writer, REGISTRY, "old", None).await?;

    let (committer, rest) = lake.run(Some("1")).await?;
    let first = append(&committer, REGISTRY, "new-1", Some(main)).await?;
    let second = append(&committer, REGISTRY, "new-2", Some(first)).await?;
    let born = append(&committer, BRIDGE, "new-1", None).await?;
    assert_eq!(lake.served.head(REGISTRY, "main"), Some(main));
    assert_eq!(lake.served.head(BRIDGE, "main"), None);
    assert_eq!(lake.served.head(BRIDGE, "candidate-1"), Some(born));
    assert_eq!(lake.served.properties(REGISTRY)[MARK], "old");
    assert!(!lake.served.properties(BRIDGE).contains_key(MARK));

    // The run reads what it wrote; what a current table follows is still what readers read.
    let table = committer.load(REGISTRY.table_name).await?;
    assert_eq!(table.metadata().current_snapshot_id(), Some(second));
    assert_eq!(table.metadata().properties()[MARK], "new-2");
    let published = committer.load_published(REGISTRY.table_name).await?;
    assert_eq!(published.metadata().current_snapshot_id(), Some(main));
    let recorded = rest
        .load_ingested_batch_objects(REGISTRY.table_name)
        .await?
        .unwrap_or_default();
    assert!(recorded.contains("new-1") && recorded.contains("old"));

    let done = rest.publish_candidates().await?;
    assert_eq!(done.len(), 2);
    assert_eq!(lake.served.head(REGISTRY, "main"), Some(second));
    assert_eq!(lake.served.head(BRIDGE, "main"), Some(born));
    for contract in [REGISTRY, BRIDGE] {
        assert_eq!(lake.served.head(contract, "candidate-1"), None);
        let properties = lake.served.properties(contract);
        assert!(properties.keys().all(|key| !key.starts_with("candidate-")));
        assert!(properties.contains_key(MARK));
    }
    assert!(rest.publish_candidates().await?.is_empty(), "asked again");
    Ok(())
}

#[tokio::test]
async fn a_table_another_writer_moved_keeps_every_table_of_the_run_as_it_was() -> anyhow::Result<()>
{
    let lake = lake().await?;
    let (committer, rest) = lake.run(Some("1")).await?;
    append(&committer, REGISTRY, "new", None).await?;
    append(&committer, BRIDGE, "new", None).await?;
    let (writer, _) = lake.run(None).await?;
    let other = append(&writer, BRIDGE, "other", None).await?;

    assert!(rest.publish_candidates().await.is_err());
    assert_eq!(lake.served.head(REGISTRY, "main"), None);
    assert_eq!(lake.served.head(BRIDGE, "main"), Some(other));
    Ok(())
}

#[tokio::test]
async fn a_refused_load_leaves_no_trace_the_next_run_would_take_for_loaded() -> anyhow::Result<()> {
    let lake = lake().await?;
    let (writer, _) = lake.run(None).await?;
    let main = append(&writer, REGISTRY, "old", None).await?;
    let (committer, rest) = lake.run(Some("1")).await?;
    append(&committer, REGISTRY, "refused", Some(main)).await?;
    assert_eq!(
        rest.discard_candidates().await?,
        vec![REGISTRY.table_name.to_string()]
    );
    assert_eq!(lake.served.head(REGISTRY, "main"), Some(main));
    assert_eq!(lake.served.properties(REGISTRY)[MARK], "old");

    // A run that died without a verdict: the next run's first commit starts on main again.
    let (dead, _) = lake.run(Some("2")).await?;
    append(&dead, REGISTRY, "refused", Some(main)).await?;
    let (next, rest) = lake.run(Some("3")).await?;
    let again = append(&next, REGISTRY, "refused", Some(main)).await?;
    assert_eq!(lake.served.head(REGISTRY, "candidate-2"), None);
    assert_eq!(rest.publish_candidates().await?.len(), 1);
    assert_eq!(lake.served.head(REGISTRY, "main"), Some(again));
    Ok(())
}

/// A keeper whose batch answers these codes, `None` for the ones the table holds already.
struct Codes(Option<&'static [&'static str]>);

#[async_trait::async_trait]
impl CurrentRows for Codes {
    async fn follow(
        &self,
        _: &LakehouseTableContract,
        _: &LakehouseTableContract,
        _: i64,
        _: Option<&Appended>,
        _: Option<u64>,
    ) -> anyhow::Result<()> {
        anyhow::bail!("a computed table follows no other")
    }

    async fn compute(
        &self,
        _: &lakehouse_domain::ComputedCurrentTable,
        _: &[(String, i64)],
        _: &str,
        _: &str,
        _: &TableShape,
        _: Option<i64>,
    ) -> anyhow::Result<Answer> {
        let stage = tempfile::tempdir()?;
        let files = match self.0 {
            Some(codes) => Some(vec![staged(stage.path(), codes)?]),
            None => None,
        };
        Ok(Answer {
            rows: BTreeMap::new(),
            files,
            stage: Box::new(stage),
        })
    }
}

/// A row of [`CURRENT`] for each of `codes`, as a stage writes them.
fn staged(directory: &Path, codes: &[&str]) -> anyhow::Result<StagedFile> {
    use parquet::{
        column::writer::ColumnWriter, data_type::ByteArray, file::writer::SerializedFileWriter,
        schema::parser::parse_message_type,
    };

    let schema = parse_message_type(
        "message staged { required binary code (UTF8) = 1; optional binary level (UTF8) = 2; \
         optional binary current_code (UTF8) = 3; required binary status (UTF8) = 4; \
         required int64 hops = 5; optional binary last_hop_effective (UTF8) = 6; }",
    )?;
    let local_path = directory.join("computed.parquet");
    let mut file = SerializedFileWriter::new(
        std::fs::File::create(&local_path)?,
        Arc::new(schema),
        Arc::default(),
    )?;
    let mut rows = file.next_row_group()?;
    let texts: Vec<ByteArray> = codes.iter().map(|code| ByteArray::from(*code)).collect();
    let present = vec![1; codes.len()];
    while let Some(mut column) = rows.next_column()? {
        match column.untyped() {
            ColumnWriter::ByteArrayColumnWriter(texts_of) => {
                texts_of.write_batch(&texts, Some(&present), None)?
            }
            ColumnWriter::Int64ColumnWriter(hops) => {
                hops.write_batch(&vec![0; codes.len()], None, None)?
            }
            _ => anyhow::bail!("a column of another type"),
        };
        column.close()?;
    }
    rows.close()?;
    file.close()?;
    Ok(StagedFile {
        local_path,
        name: "computed".to_owned(),
    })
}

#[tokio::test]
async fn a_computed_table_takes_its_new_rows_whole_once_its_candidate_is_published(
) -> anyhow::Result<()> {
    let computed = lakehouse_domain::COMPUTED_CURRENT_TABLES
        .iter()
        .find(|computed| computed.contract.table_name == CURRENT.table_name)
        .context("the codes are computed")?;
    let lake = lake().await?;
    let (writer, _) = lake.run(None).await?;
    let rows = |branch: &str| {
        let head = lake.served.table(CURRENT).snapshot_for_ref(branch)?.clone();
        head.summary()
            .additional_properties
            .get("total-records")
            .cloned()
    };
    let mark = || {
        lake.served
            .properties(CURRENT)
            .get(COMPUTED_FROM_PROPERTY)
            .cloned()
    };

    let mut changes = append(&writer, CHANGES, "first", None).await?;
    let keeper = Codes(Some(&["9999900000"]));
    let refused = writer.compute_current(&keeper, computed, false);
    assert!(refused.await.is_err(), "no candidate to replace them on");
    assert_eq!(lake.served.head(CURRENT, "main"), None);

    let answers: [(&str, &'static [&'static str]); 2] = [
        ("1", &["9999900000", "9999910000"]),
        ("2", &["9999900000", "9999910000", "9999920000"]),
    ];
    for (run, codes) in answers {
        let (before, marked) = (rows("main"), mark());
        let (committer, rest) = lake.run(Some(run)).await?;
        let keeper = Codes(Some(codes));
        let done = committer.compute_current(&keeper, computed, false);
        assert_eq!(done.await?, Computed::Changed);
        let again = committer.compute_current(&keeper, computed, false);
        assert_eq!(again.await?, Computed::Unchanged, "asked again in the run");
        assert_eq!((rows("main"), mark()), (before, marked.clone()));
        assert_eq!(rest.publish_candidates().await?.len(), 1);
        assert_eq!(rows("main"), Some(codes.len().to_string()));
        assert_ne!(mark(), marked);
        changes = append(&writer, CHANGES, &format!("after-{run}"), Some(changes)).await?;
    }

    // The same rows from newer inputs: nothing to check, so nothing to publish.
    let (head, marked) = (lake.served.head(CURRENT, "main"), mark());
    let (committer, rest) = lake.run(Some("3")).await?;
    let same = committer
        .compute_current(&Codes(None), computed, false)
        .await?;
    assert_eq!(same, Computed::Changed);
    assert!(rest.publish_candidates().await?.is_empty());
    assert_eq!(lake.served.head(CURRENT, "main"), head);
    assert_ne!(mark(), marked);
    Ok(())
}
