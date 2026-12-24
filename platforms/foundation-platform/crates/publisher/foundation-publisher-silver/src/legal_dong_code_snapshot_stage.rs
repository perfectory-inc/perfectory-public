//! One snapshot of the official 법정동 code list for `silver.legal_dong_code`, on
//! `DuckDB`.
//!
//! The collector lands the code.go.kr 전체 표 in Bronze, `foundation_publisher_core::legal_dong_table` reads its rows,
//! and this stages them.
//!
//! The stage's table: `legal_dong_snapshot` (the snapshot as the table's columns).

use anyhow::{ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use foundation_publisher_core::legal_dong_table::CodeRow;
pub use foundation_publisher_core::legal_dong_table::{ABOLISHED, EXISTS};
use lakehouse_domain::LakehouseTableContract;

use crate::{
    data_go_kr_file_data_stage::{column_names, count, epoch, literal},
    duckdb_parquet_stage::{with_contract_columns, DuckDbParquetStage},
};

/// The table this load appends to.
pub const TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
/// The Bronze source of the collector's full-table objects.
pub const CODE_GO_KR_TABLE_SOURCE: &str = "codegokr__legal_dong_code";
/// The Bronze prefix of the collector's full-table objects. The shrink bound compares a
/// code.go.kr snapshot only with earlier code.go.kr snapshots: another source lists another set.
pub const CODE_GO_KR_TABLE_PREFIX: &str = "bronze/source=codegokr__legal_dong_code/";

/// The prefixes a code.go.kr snapshot's `source_record_id` starts with.
///
/// The source's own, and those of the ids it had before the Bronze epoch renamed it
/// (`codegokr__legal_dong_code_table`), which the rows loaded before the epoch
/// keep until the table is rebuilt from Bronze.
#[must_use]
pub fn code_go_kr_table_prefixes() -> Vec<String> {
    std::iter::once(CODE_GO_KR_TABLE_SOURCE)
        .chain(collection_domain::former_source_slugs(
            CODE_GO_KR_TABLE_SOURCE,
        ))
        .map(|slug| format!("bronze/source={slug}/"))
        .collect()
}

// --- staging -------------------------------------------------------------------------------------

/// `legal_dong_snapshot`: `rows` as the table's columns, sorted by code; an empty optional field
/// is null. Returns the rows per status.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn stage_snapshot(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rows: &[CodeRow],
    snapshot_date: NaiveDate,
    source_record_id: &str,
    ingested_at: DateTime<Utc>,
) -> anyhow::Result<std::collections::BTreeMap<String, u64>> {
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE legal_dong_read (region_cd VARCHAR NOT NULL, full_name VARCHAR NOT NULL, \
         status VARCHAR NOT NULL, parent_cd VARCHAR, created_date VARCHAR, abolished_date VARCHAR, \
         lowest_name VARCHAR, jumin_cd VARCHAR, jijuk_cd VARCHAR)",
    )?;
    let mut by_status = std::collections::BTreeMap::new();
    {
        let mut appender = connection.appender("legal_dong_read")?;
        let optional = |value: &str| (!value.is_empty()).then(|| value.to_owned());
        for row in rows {
            *by_status.entry(row.status.clone()).or_insert(0_u64) += 1;
            appender.append_row(duckdb::params![
                row.region_cd,
                row.full_name,
                row.status,
                optional(&row.parent_cd),
                optional(&row.created_date),
                optional(&row.abolished_date),
                optional(&row.lowest_name),
                optional(&row.jumin_cd),
                optional(&row.jijuk_cd)
            ])?;
        }
        appender.flush()?;
    }
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE legal_dong_snapshot AS SELECT {columns} FROM (\
             SELECT *, DATE '{date}' AS snapshot_date, {record} AS source_record_id, {at} AS ingested_at_utc \
             FROM legal_dong_read) ORDER BY region_cd",
            columns = column_names(contract).join(", "),
            date = snapshot_date.format("%Y-%m-%d"),
            record = literal(source_record_id),
            at = epoch(ingested_at),
        ))
        .context("DuckDB failed to stage the snapshot")?;
    ensure!(
        count(stage, "legal_dong_snapshot")? == u64::try_from(rows.len())?,
        "the staged snapshot lost rows"
    );
    Ok(by_status)
}

/// Rows of the latest code.go.kr snapshot the table holds at `head` that is earlier than
/// `snapshot_date`, or none.
///
/// One load is one table: two tables taken the same day are two snapshots, and counting every row
/// of that day would double the baseline. The latest is the newest date, then the newest load on
/// it, then the greatest record id (the collector's keys carry the second they were taken).
///
/// # Errors
/// `DuckDB` fails the read.
pub fn previous_code_go_kr_row_count(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    head: Option<i64>,
    snapshot_date: NaiveDate,
) -> anyhow::Result<Option<u64>> {
    let Some(head) = head else {
        return Ok(None);
    };
    let pinned = crate::duckdb_parquet_stage::table_at(
        contract.table_name.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(stage.connection(), contract, &pinned)?;
    previous_row_count_in(stage, &source, snapshot_date)
}

/// [`previous_code_go_kr_row_count`] over `source`, a relation of the table's columns.
fn previous_row_count_in(
    stage: &DuckDbParquetStage,
    source: &str,
    snapshot_date: NaiveDate,
) -> anyhow::Result<Option<u64>> {
    let of_the_source = code_go_kr_table_prefixes()
        .iter()
        .map(|prefix| format!("starts_with(source_record_id, {})", literal(prefix)))
        .collect::<Vec<_>>()
        .join(" OR ");
    let mut found = stage.connection().prepare(&format!(
        "SELECT count(*) FROM {source} WHERE ({of_the_source}) AND snapshot_date < DATE '{date}' \
         GROUP BY snapshot_date, source_record_id \
         ORDER BY snapshot_date DESC, max(ingested_at_utc) DESC, source_record_id DESC LIMIT 1",
        date = snapshot_date.format("%Y-%m-%d"),
    ))?;
    let rows = found
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()
        .context("DuckDB failed to read the earlier snapshots")?;
    rows.first()
        .map(|rows| u64::try_from(*rows).context("a row count"))
        .transpose()
}

/// Whether the table at `head` holds a table of `snapshot_date` with the staged `legal_dong_snapshot`'s rows.
///
/// That is the same code list collected twice on one day (two copies of the page differ only in
/// the time it was made). Its object is recorded with no rows: appended, every
/// reader of the newest day would read the list twice (incident: the 2026-12-03 rebuild from Bronze
/// held two equal tables on 2026-10-28, and the legal-dong pairing refused them).
///
/// # Errors
/// `DuckDB` cannot read the table at `head`.
pub fn same_day_table_held(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    head: Option<i64>,
    snapshot_date: NaiveDate,
) -> anyhow::Result<bool> {
    let Some(head) = head else {
        return Ok(false);
    };
    let pinned = crate::duckdb_parquet_stage::table_at(
        contract.table_name.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(stage.connection(), contract, &pinned)?;
    same_day_table_in(stage, contract, &source, snapshot_date)
}

/// [`same_day_table_held`] over `source`, a relation of the table's columns: a held table of the
/// day with as many rows and the same digest of their content (every column but the load's own).
fn same_day_table_in(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    source: &str,
    snapshot_date: NaiveDate,
) -> anyhow::Result<bool> {
    let content = column_names(contract)
        .into_iter()
        .filter(|name| !["snapshot_date", "source_record_id", "ingested_at_utc"].contains(name))
        .collect::<Vec<_>>()
        .join(", ");
    let digest = format!("count(*) AS n, sum(hash({content})) AS digest");
    let found: i64 = stage
        .connection()
        .query_row(
            &format!(
                "WITH held AS (SELECT {digest} FROM {source} WHERE snapshot_date = DATE '{date}' \
                 GROUP BY source_record_id), staged AS (SELECT {digest} FROM legal_dong_snapshot) \
                 SELECT count(*) FROM held JOIN staged USING (n, digest)",
                date = snapshot_date.format("%Y-%m-%d"),
            ),
            [],
            |row| row.get(0),
        )
        .context("DuckDB failed to compare the staged table with the day's held tables")?;
    Ok(found > 0)
}

#[cfg(test)]
mod tests;
