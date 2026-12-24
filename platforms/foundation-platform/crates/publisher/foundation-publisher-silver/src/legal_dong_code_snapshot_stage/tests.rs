//! What the load stages of the synthetic full table (`foundation-publisher-core`, `legal_dong_table/fixtures`).

use anyhow::Context as _;
use chrono::NaiveDate;
use foundation_publisher_core::legal_dong_table::FullTableContract;

use super::{previous_row_count_in, same_day_table_in, stage_snapshot, TABLE};
use crate::duckdb_parquet_stage::DuckDbParquetStage;

fn fixture(name: &str) -> anyhow::Result<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../foundation-publisher-core/src/legal_dong_table/fixtures")
        .join(name);
    std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))
}

#[test]
fn the_snapshot_is_staged_as_the_tables_columns_with_empty_fields_null() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let rows = FullTableContract::compiled()?.parse(&fixture("full_table.html")?)?;
    let contract =
        lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(TABLE.as_str())
            .context("the snapshot table has a contract")?;
    let at = chrono::DateTime::from_timestamp(4_070_000_000, 0).context("an instant")?;
    let by_status = stage_snapshot(
        &stage,
        contract,
        &rows,
        NaiveDate::from_ymd_opt(2099, 1, 2).context("a day")?,
        "bronze/source=codegokr__legal_dong_code/synthetic.html",
        at,
    )?;
    assert_eq!(
        by_status.into_iter().collect::<Vec<_>>(),
        [("존재".to_owned(), 4), ("폐지".to_owned(), 1)]
    );
    let found: Vec<(String, Option<String>, Option<String>, String)> = stage
        .connection()
        .prepare(
            "SELECT region_cd, parent_cd, abolished_date, CAST(snapshot_date AS VARCHAR) \
             FROM legal_dong_snapshot ORDER BY region_cd",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    let day = "2099-01-02".to_owned();
    assert_eq!(found.len(), 5);
    assert_eq!(
        found[3],
        (
            "9999910200".to_owned(),
            None,
            Some("20990117".to_owned()),
            day
        )
    );
    let columns: Vec<String> = stage
        .connection()
        .prepare("SELECT column_name FROM (DESCRIBE legal_dong_snapshot)")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        columns,
        contract
            .columns
            .iter()
            .map(|column| column.name.to_owned())
            .collect::<Vec<_>>()
    );
    Ok(())
}

/// A day that holds two loads (a retry) is one snapshot: counting every row of that day would
/// double the baseline and refuse every later table as shrunken. A load before the Bronze epoch
/// recorded the source's former id and is still the source's.
#[test]
fn the_shrink_baseline_is_the_latest_earlier_code_go_kr_load() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(
        "CREATE TABLE held AS
         SELECT 'c' || i AS region_cd, DATE '2099-01-01' AS snapshot_date,
                'bronze/source=codegokr__legal_dong_code_table/k-1' AS source_record_id, to_timestamp(4070000000) AS ingested_at_utc
         FROM range(5) t(i)
         UNION ALL SELECT 'c' || i, DATE '2099-01-02', 'bronze/source=codegokr__legal_dong_code/k-2a', to_timestamp(4070090000)
         FROM range(6) t(i)
         UNION ALL SELECT 'c' || i, DATE '2099-01-02', 'bronze/source=codegokr__legal_dong_code/k-2b', to_timestamp(4070095000)
         FROM range(7) t(i)
         UNION ALL SELECT 'c' || i, DATE '2099-01-02', 'another-source:full:2099-01-02', to_timestamp(4070099000)
         FROM range(9) t(i)",
    )?;
    let day = |day| NaiveDate::from_ymd_opt(2099, 1, day).context("a day");
    assert_eq!(previous_row_count_in(&stage, "held", day(3)?)?, Some(7));
    assert_eq!(previous_row_count_in(&stage, "held", day(2)?)?, Some(5));
    assert_eq!(previous_row_count_in(&stage, "held", day(1)?)?, None);
    Ok(())
}

/// The same code list collected twice on one day is one table: the second copy's object is
/// recorded with no rows (incident: the 2026-12-03 rebuild held two equal tables on 2026-10-28).
/// Another day, or a changed row, is a table of its own.
#[test]
fn a_second_copy_of_a_day_s_table_is_held_already() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let mut rows = FullTableContract::compiled()?.parse(&fixture("full_table.html")?)?;
    let contract =
        lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(TABLE.as_str())
            .context("the snapshot table has a contract")?;
    let day = |day| NaiveDate::from_ymd_opt(2099, 1, day).context("a day");
    let at = |seconds| chrono::DateTime::from_timestamp(seconds, 0).context("an instant");
    let record =
        "bronze/source=codegokr__legal_dong_code/operation=regCodeL/regcode--sha256-a.html";
    stage_snapshot(&stage, contract, &rows, day(2)?, record, at(4_070_000_000)?)?;
    stage
        .connection()
        .execute_batch("CREATE TABLE held AS SELECT * FROM legal_dong_snapshot")?;

    let copy = "bronze/source=codegokr__legal_dong_code/operation=regCodeL/regcode--sha256-b.html";
    stage_snapshot(&stage, contract, &rows, day(2)?, copy, at(4_070_003_600)?)?;
    assert!(same_day_table_in(&stage, contract, "held", day(2)?)?);

    stage_snapshot(&stage, contract, &rows, day(3)?, copy, at(4_070_090_000)?)?;
    assert!(!same_day_table_in(&stage, contract, "held", day(3)?)?);

    rows[0].full_name.push_str(" 변경");
    stage_snapshot(&stage, contract, &rows, day(2)?, copy, at(4_070_003_600)?)?;
    assert!(!same_day_table_in(&stage, contract, "held", day(2)?)?);
    Ok(())
}
