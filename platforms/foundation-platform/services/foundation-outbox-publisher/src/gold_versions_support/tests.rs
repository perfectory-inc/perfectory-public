use std::sync::Arc;

use foundation_publisher_core::lakehouse_data_commit::{
    register_current_rows, Answer, Appended, CurrentRows, TableShape,
};
use lakehouse_domain::{ComputedCurrentTable, CURRENT_OF_PROPERTY};

use super::*;
use crate::test_table_pass::LocalTables;

/// A keeper that writes no row: the mark a followed table is given says it was asked.
struct WritesNothing;

#[async_trait::async_trait]
impl CurrentRows for WritesNothing {
    async fn follow(
        &self,
        _: &LakehouseTableContract,
        _: &LakehouseTableContract,
        _: i64,
        _: Option<&Appended>,
        _: Option<u64>,
    ) -> anyhow::Result<()> {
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

/// The search names waited five days for the factories' current table, whose own lane was held
/// for the place ids' before it filled it.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_run_still_fills_the_current_table_of_what_it_already_built() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let factories = contract("gold.factory_industry")?;
    let current = factories.current_table().context("a versioned table")?;
    let tables = LocalTables::with(directory.path(), factories).await?;
    tables.committer().create_table_if_absent(current).await?;
    let head = tables.commit_no_row(factories.table_name).await?;
    register_current_rows(Arc::new(WritesNothing));
    let summary = directory.path().join("summary.json");
    let summary_path = summary.to_str().context("a UTF-8 path")?;
    let (table, why) = (factories.table_name, "current-table-unbuilt gold.another");

    held(None, &[table], summary_path, "job", table, why).await?;
    let mark = tables
        .property(current.table_name, CURRENT_OF_PROPERTY)
        .await?;
    assert_eq!(mark, None, "a rehearsal writes nothing");

    let committer = tables.committer();
    held(Some(&committer), &[table], summary_path, "job", table, why).await?;
    let mark = tables
        .property(current.table_name, CURRENT_OF_PROPERTY)
        .await?;
    assert_eq!(mark, Some(head.to_string()));
    let summary: Value = serde_json::from_slice(&std::fs::read(&summary)?)?;
    assert_eq!(summary["outcome"], HELD);
    assert_eq!(summary[CURRENT_TABLE_UNBUILT], why);
    Ok(())
}
