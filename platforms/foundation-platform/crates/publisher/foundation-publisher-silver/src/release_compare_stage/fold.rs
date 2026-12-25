//! A release's rows that are the same row, folded into one before the compare.
//!
//! A source hands some rows out twice, equal in every column (2026-12-16: 38 rows of the brokers'
//! roster; 2026-09-07: 11,767 of the land movements). Two such rows are one fact told twice, and
//! the key check refuses them. A row that differs in any column of the source is another row and is
//! kept; the columns the load writes tell where a row was read, not what it says.

use std::{collections::BTreeMap, path::Path};

use anyhow::Context as _;
use foundation_publisher_core::lakehouse_data_commit::{RowAccount, Unit};
use lakehouse_domain::LakehouseTableContract;

use super::{fingerprint, release_relation, Bucket, LOAD_COLUMNS};
use crate::{
    data_go_kr_file_data_stage::column_names,
    duckdb_parquet_stage::{sql_path, DuckDbParquetStage},
};

/// A row's place in its source file: two rows of a table that has it are never the same row.
const SOURCE_LINE_COLUMN: &str = "source_line_number";
/// How many times the source holds the row, null for once. A table has it when two equal rows can
/// be two things (two owners of units the source does not name), so a reader that counts them adds it.
pub const TIMES_COLUMN: &str = "source_row_count";

/// `release` with each set of equal rows as one row, and the rows folded away per 시도 (the row
/// account's groups).
///
/// `release` itself when no two of its rows are equal, else a copy written at `folded`. `buckets`
/// are the compare's, cut from the first `length` characters of `column`: equal rows share one.
///
/// # Errors
/// `DuckDB` fails, or the path is not one it can be given.
pub fn fold(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    release: String,
    buckets: &[Bucket],
    (column, length): (&str, u32),
    folded: &Path,
) -> anyhow::Result<(String, BTreeMap<String, u64>)> {
    let columns = column_names(contract);
    if columns.contains(&SOURCE_LINE_COLUMN) {
        return Ok((release, BTreeMap::new()));
    }
    let connection = stage.connection();
    let failed = || {
        format!(
            "DuckDB failed to fold the release of {}",
            contract.table_name
        )
    };
    let source: Vec<&str> = columns
        .iter()
        .copied()
        .filter(|column| !LOAD_COLUMNS.contains(column))
        .collect();
    let row = fingerprint(&source);
    connection.execute_batch("CREATE OR REPLACE TEMP TABLE rc_repeated (row_print UBIGINT)")?;
    // Bucket by bucket: one group per row of a national release does not fit in memory at once.
    for bucket in buckets {
        connection
            .execute_batch(&format!(
                "INSERT INTO rc_repeated SELECT {row} AS row_print FROM {release} WHERE {} \
                 GROUP BY 1 HAVING count(*) > 1",
                bucket.predicate(column, length)
            ))
            .with_context(failed)?;
    }
    // Rows that only share a fingerprint stay apart here: the grouping is by the columns.
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE rc_folded AS SELECT {}, count(*) AS rc_times \
             FROM {release} WHERE {row} IN (SELECT row_print FROM rc_repeated) GROUP BY {}",
            columns
                .iter()
                .map(|column| if LOAD_COLUMNS.contains(column) {
                    format!("min({column}) AS {column}")
                } else {
                    (*column).to_owned()
                })
                .collect::<Vec<_>>()
                .join(", "),
            source.join(", ")
        ))
        .with_context(failed)?;
    let group = RowAccount::changing_of(Unit::Rows, contract).group_sql();
    let away = connection
        .prepare(&format!(
            "SELECT {group}, CAST(sum(rc_times - 1) AS BIGINT) FROM rc_folded \
             WHERE rc_times > 1 GROUP BY 1"
        ))?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .map(|counted| {
            let (group, rows) = counted?;
            Ok((group, u64::try_from(rows)?))
        })
        .collect::<anyhow::Result<BTreeMap<_, _>>>()
        .with_context(failed)?;
    if away.is_empty() {
        return Ok((release, away));
    }
    let once = columns
        .iter()
        .map(|column| {
            if *column == TIMES_COLUMN {
                format!("CAST(CASE WHEN rc_times > 1 THEN rc_times END AS INTEGER) AS {column}")
            } else {
                (*column).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection
        .execute_batch(&format!(
            "COPY (SELECT {} FROM {release} WHERE {row} NOT IN (SELECT row_print FROM rc_repeated) \
             UNION ALL SELECT {once} FROM rc_folded) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
            columns.join(", "),
            sql_path(folded)?
        ))
        .with_context(failed)?;
    Ok((release_relation(folded)?, away))
}
