//! What the lanes that read documents share: a table at its head, the key a document's file is
//! stored at, and the lines a run wrote as rows of its table.

use std::path::Path;

use anyhow::{bail, ensure, Context};
use foundation_shared_kernel::{source_key, MediaFormat, ObjectKeyPrefix, Sha256Hex};
use lakehouse_domain::LakehouseTableContract;

use crate::duckdb_parquet_stage::{literal, no_rows_of, with_contract_columns, DuckDbParquetStage};

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "1";

/// The files attached to the industrial complexes' notices.
pub const ATTACHMENT_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT.table_name;
/// The notices the attachments belong to.
pub const DETAIL_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_COMPLEX_NOTICE_DETAIL.table_name;
/// The facts a complex's panel may state, one row per complex and run.
pub const COMPLEX_FACTS: lakehouse_domain::TableName =
    lakehouse_domain::GOLD_COMPLEX_DOCUMENT_FACTS.table_name;

/// `contract`'s table at `head` with every contract column, or a relation of no row for a table
/// with no snapshot.
///
/// # Errors
/// `DuckDB` cannot describe the table at that snapshot.
pub fn relation(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    head: Option<i64>,
) -> anyhow::Result<String> {
    match head {
        Some(head) => with_contract_columns(
            stage.connection(),
            contract,
            &crate::duckdb_parquet_stage::table_at(
                contract.table_name.as_str(),
                lakehouse_infrastructure::SnapshotPin::head(head),
            )?,
        ),
        None => no_rows_of(contract),
    }
}

/// Where the shared content-addressed store keeps a notice's attachment: the key the collectors store it at.
///
/// # Errors
/// `sha256` is not a SHA-256 hex digest or `media_format` no format the store holds.
pub fn media_key(prefix: &str, sha256: &str, media_format: &str) -> anyhow::Result<String> {
    let hash =
        Sha256Hex::parse(sha256).with_context(|| format!("not a SHA-256 digest: {sha256:?}"))?;
    let format = MediaFormat::from_extension(media_format)
        .with_context(|| format!("not a media format: {media_format:?}"))?;
    let key = source_key(&ObjectKeyPrefix::parse(prefix)?, &hash, format)?;
    Ok(key.as_str().to_owned())
}

/// Loads a run's file of `contract`'s table as the temp table `id_run_rows`, stamped with
/// `run_id`, in the table's columns and types; returns how many rows (0 for a file not there).
///
/// `columns` are the table's. Every line's keys must be exactly those but `run_id`, in any order
/// (they are read by name), so a run cannot write what the table does not hold.
///
/// # Errors
/// `columns` are not the table's, a line has other keys, an instant is not
/// `yyyy-MM-ddTHH:mm:ssZ`, or `DuckDB` fails.
pub fn stage_run_rows(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    columns: &[String],
    path: &Path,
    run_id: &str,
) -> anyhow::Result<u64> {
    let table = contract.table_name.as_str();
    let held: Vec<&str> = contract.columns.iter().map(|column| column.name).collect();
    ensure!(
        columns.iter().map(String::as_str).eq(held.iter().copied()),
        "{table}: the lines hold {columns:?}, the lakehouse contract {held:?}"
    );
    stage
        .connection()
        .execute_batch("DROP TABLE IF EXISTS id_run_rows; DROP TABLE IF EXISTS id_run_lines")?;
    if !path.exists() {
        return Ok(0);
    }
    stage.load_lines(path, "id_run_lines")?;
    let written: Vec<String> = columns
        .iter()
        .filter(|name| *name != "run_id")
        .cloned()
        .collect();
    let declared = written
        .iter()
        .map(|name| literal(name))
        .collect::<Vec<_>>()
        .join(", ");
    let unlike: i64 = stage.connection().query_row(
        &format!(
            "SELECT count(*) FROM id_run_lines WHERE length(trim(line)) > 0 \
             AND list_sort(json_keys(line)) IS DISTINCT FROM list_sort([{declared}])"
        ),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        unlike == 0,
        "{}: {unlike} lines have other columns than the contract's {:?}",
        path.display(),
        written
    );
    let selected = contract
        .columns
        .iter()
        .map(|column| {
            let name = column.name;
            if name == "run_id" {
                return Ok(format!("{} AS run_id", literal(run_id)));
            }
            let raw = format!("json_extract_string(line, '$.{name}')");
            // Quoted: a column may be a word SQL keeps (`check`).
            let quoted = format!("\"{name}\"");
            Ok(match column.logical_type {
                "string" => format!("{raw} AS {quoted}"),
                "int" => format!("CAST({raw} AS INTEGER) AS {quoted}"),
                "long" => format!("CAST({raw} AS BIGINT) AS {quoted}"),
                // No time zone database is loaded: the instant is UTC text, counted in microseconds.
                "timestamp" => format!(
                    "CASE WHEN {raw} IS NULL THEN NULL \
                     WHEN regexp_full_match({raw}, '[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}T[0-9]{{2}}:[0-9]{{2}}:[0-9]{{2}}Z') \
                     THEN to_timestamp(epoch_us(CAST(replace(replace({raw}, 'T', ' '), 'Z', '') AS TIMESTAMP)) // 1000000) \
                     ELSE error('{name} is not an instant like 2099-01-01T00:00:00Z: ' || {raw}) END AS {quoted}"
                ),
                other => bail!("{table}.{name}: a run file column of type {other} has no reader"),
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(", ");
    stage.connection().execute_batch(&format!(
        "CREATE TEMP TABLE id_run_rows AS SELECT {selected} FROM id_run_lines \
         WHERE length(trim(line)) > 0 ORDER BY line_number"
    ))?;
    let rows: i64 =
        stage
            .connection()
            .query_row("SELECT count(*) FROM id_run_rows", [], |row| row.get(0))?;
    Ok(u64::try_from(rows)?)
}

#[cfg(test)]
mod tests;
