//! The change table's load units are one pass (root ADR-0631): one commit records every unit, a unit
//! an earlier run committed refuses the run, also once expiry left only the same-commit record, and
//! a run with no unit commits nothing.

use std::sync::Mutex;

use foundation_publisher_silver::{
    duckdb_parquet_stage::{create_contract_table, DuckDbParquetStage},
    legal_dong_pairing_stage::{AppendUnit, CHANGE_TABLE},
};
use lakehouse_domain::LakehouseTableContract;

use super::append_units;
use crate::{
    onbid_silver_load::contract,
    test_table_pass::{recorded, LocalTables},
};

const STEWARD: &str = "pair-steward-99999";
const RUN: &str = "pair-run-99999";

fn unit(name: &str, steward: bool, rows: u64) -> AppendUnit {
    AppendUnit {
        unit: name.to_owned(),
        steward,
        rows,
    }
}

/// One synthetic row of the change table under `unit`, every column filled by its type.
fn synthetic(contract: &LakehouseTableContract, unit: &str) -> anyhow::Result<String> {
    let columns = contract
        .columns
        .iter()
        .map(|column| {
            let value = match (column.name, column.logical_type) {
                ("derivation_run_id", _) => format!("'{unit}'"),
                (_, "string") => "'99999'".to_owned(),
                (_, "timestamp") => "to_timestamp(4071006245)".to_owned(),
                (_, other) => anyhow::bail!("this test has no value for {other}"),
            };
            Ok(format!("{value} AS {}", column.name))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(columns.join(", "))
}

/// `pair_append` as `stage_append` leaves it: each unit's rows, in the rules' order.
fn staged(units: &[AppendUnit]) -> anyhow::Result<(tempfile::TempDir, Mutex<DuckDbParquetStage>)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&directory.path().join("stage"))?;
    let changes = contract(CHANGE_TABLE.as_str())?;
    create_contract_table(stage.connection(), changes, "pair_append")?;
    stage
        .connection()
        .execute_batch("ALTER TABLE pair_append ADD COLUMN seq BIGINT")?;
    let mut seq = 0;
    for unit in units {
        for _ in 0..unit.rows {
            seq += 1;
            stage.connection().execute_batch(&format!(
                "INSERT INTO pair_append BY NAME SELECT {}, {seq} AS seq",
                synthetic(changes, &unit.unit)?
            ))?;
        }
    }
    Ok((directory, Mutex::new(stage)))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_units_of_a_run_are_one_commit_that_records_each() -> anyhow::Result<()> {
    let warehouse = tempfile::tempdir()?;
    let tables = LocalTables::with(warehouse.path(), contract(CHANGE_TABLE.as_str())?).await?;
    let units = [unit(STEWARD, true, 1), unit(RUN, false, 2)];
    let (_directory, stage) = staged(&units)?;

    let appended = append_units(&tables.rest()?, &tables.committer(), &stage, &units).await?;

    assert_eq!(appended, (true, true));
    let commits = tables.commits(CHANGE_TABLE).await?;
    assert_eq!(commits.len(), 1, "one commit for the pass");
    assert_eq!(
        recorded(&commits[0]),
        (Some("pair-run-99999,pair-steward-99999"), Some("3")),
        "the commit records the pass's units, sorted"
    );
    Ok(())
}

/// The re-run guard reads the same-commit record (root ADR-0624 P3): a unit an earlier run
/// committed is refused, not dropped, after expiry removed the summary that named it too.
#[tokio::test(flavor = "multi_thread")]
async fn a_unit_an_earlier_run_committed_refuses_the_run_after_expiry_too() -> anyhow::Result<()> {
    let warehouse = tempfile::tempdir()?;
    let tables = LocalTables::with(warehouse.path(), contract(CHANGE_TABLE.as_str())?).await?;
    let first = [unit(RUN, false, 1)];
    let (_first_directory, first_stage) = staged(&first)?;
    append_units(&tables.rest()?, &tables.committer(), &first_stage, &first).await?;

    let again = [unit(STEWARD, true, 1), unit(RUN, false, 1)];
    let (_directory, stage) = staged(&again)?;
    let Err(refused) = append_units(
        &tables.rest_after_expiry()?,
        &tables.committer(),
        &stage,
        &again,
    )
    .await
    else {
        anyhow::bail!("the run loaded a unit an earlier run committed");
    };
    let refused = refused.to_string();

    assert!(
        refused.contains("already holds the load unit pair-run-99999"),
        "{refused}"
    );
    assert_eq!(
        tables.commits(CHANGE_TABLE).await?.len(),
        1,
        "the refused pass commits nothing"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_with_no_unit_commits_nothing() -> anyhow::Result<()> {
    let warehouse = tempfile::tempdir()?;
    let tables = LocalTables::with(warehouse.path(), contract(CHANGE_TABLE.as_str())?).await?;
    let (_directory, stage) = staged(&[])?;

    let appended = append_units(&tables.rest()?, &tables.committer(), &stage, &[]).await?;

    assert_eq!(appended, (false, false));
    assert!(tables.commits(CHANGE_TABLE).await?.is_empty());
    Ok(())
}
