//! A handoff's files are one pass (root ADR-0631): each file is compared with the rows the files
//! before it added, and one commit records every file, one with no new row too.

use std::sync::Mutex;

use chrono::{DateTime, NaiveDate};
use foundation_publisher_silver::{
    duckdb_parquet_stage::DuckDbParquetStage,
    parcel_number_change_history_stage::{HandoffObject, HistoryRow, HistorySource, TABLE},
};

use super::load_objects;
use crate::{
    onbid_silver_load::contract,
    test_table_pass::{recorded, LocalTables},
};

fn link(old_pnu: &str, new_pnu: &str, line: i32) -> HistoryRow {
    HistoryRow {
        old_pnu: old_pnu.to_owned(),
        new_pnu: new_pnu.to_owned(),
        is_dong_level: false,
        reason_code: Some("10".to_owned()),
        changed_on: NaiveDate::from_ymd_opt(2099, 1, 1),
        changed_on_raw: Some("20990101".to_owned()),
        quarantine_reason: None,
        source_sigungu_code: Some("99999".to_owned()),
        source_line_number: line,
        duplicate_count: 1,
    }
}

fn file(name: &str, rows: Vec<HistoryRow>) -> anyhow::Result<HandoffObject> {
    Ok(HandoffObject {
        object_key: format!("bronze/source=vworldkr__parcel_number_change_history/{name}.zip"),
        member: "ABPD_UNQ_NO_CHG_HIST_99_209901.txt".to_owned(),
        source_snapshot_id: format!("{name}@2099-01-01"),
        provider_updated_on: NaiveDate::from_ymd_opt(2099, 1, 1)
            .ok_or_else(|| anyhow::anyhow!("a day"))?,
        rows,
    })
}

/// Root ADR-0318: a link two files of one handoff carry is appended once. With one commit per
/// pass, the second file sees the first file's rows in the pass, not at the head.
#[tokio::test(flavor = "multi_thread")]
async fn the_files_of_a_handoff_are_one_commit_and_a_link_two_carry_is_appended_once(
) -> anyhow::Result<()> {
    let warehouse = tempfile::tempdir()?;
    let tables = LocalTables::with(warehouse.path(), contract(TABLE)?).await?;
    let directory = tempfile::tempdir()?;
    let stage = Mutex::new(DuckDbParquetStage::open(&directory.path().join("stage"))?);
    let (first, both, last) = (
        "9999910100100010000",
        "9999910100100020000",
        "9999910100100030000",
    );
    let objects = [
        file("30527-1", vec![link(first, both, 2), link(both, last, 3)])?,
        file("30527-2", vec![link(both, last, 2), link(last, first, 3)])?,
        file("30527-3", vec![link(first, both, 2)])?,
    ];
    let at =
        DateTime::from_timestamp(4_071_006_245, 0).ok_or_else(|| anyhow::anyhow!("an instant"))?;

    let appended = load_objects(
        &tables.rest()?,
        &tables.committer(),
        &stage,
        &HistorySource::compiled()?,
        &objects,
        &[],
        at,
    )
    .await?;

    assert_eq!(
        appended,
        (3, 3),
        "three files recorded, three distinct links"
    );
    let commits = tables.commits(TABLE).await?;
    assert_eq!(commits.len(), 1, "one commit for the pass");
    let keys = objects
        .iter()
        .map(|object| object.object_key.as_str())
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(recorded(&commits[0]), (Some(keys.as_str()), Some("3")));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handoff_of_no_file_commits_nothing() -> anyhow::Result<()> {
    let warehouse = tempfile::tempdir()?;
    let tables = LocalTables::with(warehouse.path(), contract(TABLE)?).await?;
    let directory = tempfile::tempdir()?;
    let stage = Mutex::new(DuckDbParquetStage::open(&directory.path().join("stage"))?);
    let at =
        DateTime::from_timestamp(4_071_006_245, 0).ok_or_else(|| anyhow::anyhow!("an instant"))?;

    let appended = load_objects(
        &tables.rest()?,
        &tables.committer(),
        &stage,
        &HistorySource::compiled()?,
        &[],
        &[],
        at,
    )
    .await?;

    assert_eq!(appended, (0, 0));
    assert!(tables.commits(TABLE).await?.is_empty());
    Ok(())
}

/// The table definition beside the 시도 zips (`read_plan`'s references) is recorded with no row,
/// so the plan owes it no more (incident: the AWS lane's first full pass, 2026-12-03, refused it).
#[tokio::test(flavor = "multi_thread")]
async fn the_table_definition_is_recorded_with_no_row() -> anyhow::Result<()> {
    let warehouse = tempfile::tempdir()?;
    let tables = LocalTables::with(warehouse.path(), contract(TABLE)?).await?;
    let directory = tempfile::tempdir()?;
    let stage = Mutex::new(DuckDbParquetStage::open(&directory.path().join("stage"))?);
    let at =
        DateTime::from_timestamp(4_071_006_245, 0).ok_or_else(|| anyhow::anyhow!("an instant"))?;
    let objects = [file(
        "30527-1",
        vec![link("9999910100100010000", "9999910100100020000", 2)],
    )?];
    let reference = "bronze/source=vworldkr__parcel_number_change_history/30527-20.xlsx".to_owned();

    let appended = load_objects(
        &tables.rest()?,
        &tables.committer(),
        &stage,
        &HistorySource::compiled()?,
        &objects,
        std::slice::from_ref(&reference),
        at,
    )
    .await?;

    assert_eq!(
        appended,
        (2, 1),
        "both recorded, the zip's one link appended"
    );
    let commits = tables.commits(TABLE).await?;
    // The commit records its objects in key order.
    let keys = format!("{},{reference}", objects[0].object_key);
    assert_eq!(recorded(&commits[0]), (Some(keys.as_str()), Some("1")));
    Ok(())
}
