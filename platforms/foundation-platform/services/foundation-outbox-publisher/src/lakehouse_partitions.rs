//! Rows and files per partition of each table's `main` snapshot, read from its manifests with the
//! lakehouse read-only key (root ADR-0565): what Trino's `$partitions` answered, with no data file
//! opened. The parcel edition readiness reads Silver's rows per edition from it.
//!
//! The manifests are read by the publisher's `DuckDB` (its Iceberg extension's `iceberg_files` at the
//! snapshot, root ADR-0559 §1), on either catalog, not by the hand-written snapshot scan (audit row 3,
//! W121 2026-12-02). Each partition value is written as that scan wrote it: a date as its day number,
//! an instant as its microseconds, a number or flag as its text; a value of another type is left out.
//!
//! stdin: one table per line, `<namespace>.<name>`.
//! stdout: one JSON object per table, in the order asked:
//! `{"table", "snapshot_id", "partitions": [{"partition": {field: value or null}, "record_count", "files"}]}`,
//! partitions in the order of their values. A table with no snapshot has `snapshot_id` null and none.

use std::collections::BTreeMap;
use std::io::BufRead as _;

use anyhow::{bail, Context};
use foundation_publisher_core::lakehouse_catalog::CatalogSettings;
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_in, DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG,
};
use serde::Serialize;

type Partition = BTreeMap<String, Option<String>>;

#[derive(Debug, Eq, PartialEq, Serialize)]
struct PartitionRows {
    partition: Partition,
    record_count: u64,
    files: usize,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
struct TablePartitions {
    table: String,
    snapshot_id: Option<i64>,
    partitions: Vec<PartitionRows>,
}

fn table(line: &str) -> anyhow::Result<Option<String>> {
    let table = line.trim();
    if table.is_empty() {
        return Ok(None);
    }
    let valid = table.matches('.').count() == 1
        && table
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
    if !valid {
        bail!("expected `<namespace>.<name>`, got {line:?}");
    }
    Ok(Some(table.to_owned()))
}

/// The text of a partition field of `DuckDB` type `field_type` as the snapshot scan wrote it, as an
/// SQL expression over `partition`; `None` for a type it left out.
fn partition_text(field: &str, field_type: &str) -> Option<String> {
    let value = format!("partition.\"{}\"", field.replace('"', "\"\""));
    Some(match field_type {
        "VARCHAR" | "INTEGER" | "BIGINT" | "BOOLEAN" => format!("CAST({value} AS VARCHAR)"),
        "DATE" => format!("CAST(date_diff('day', DATE '1970-01-01', {value}) AS VARCHAR)"),
        timestamp if timestamp.starts_with("TIMESTAMP") => {
            format!("CAST(epoch_us({value}) AS VARCHAR)")
        }
        _ => return None,
    })
}

/// The live data files of `table` at `snapshot` summed by their partition values.
fn partitions(
    stage: &DuckDbParquetStage,
    table: &str,
    snapshot: i64,
) -> anyhow::Result<Vec<PartitionRows>> {
    let files = format!(
        "iceberg_files({}, snapshot_from_id => {snapshot})",
        table_in(LAKEHOUSE_CATALOG, table)?
    );
    let connection = stage.connection();
    // A table with no partition spec has no `partition` column at all (DuckDB 2.0), and one with no
    // file returns no row: the column's type comes from the relation's shape.
    let mut described = connection.prepare(&format!("DESCRIBE SELECT * FROM {files}"))?;
    let partition_type = described
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find_map(|(name, column_type)| (name == "partition").then_some(column_type))
        .unwrap_or_default();
    let mut fields = Vec::new();
    if partition_type.starts_with("STRUCT") {
        let mut described =
            connection.prepare(&format!("DESCRIBE SELECT partition.* FROM {files}"))?;
        let rows = described.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (name, field_type) = row?;
            if let Some(text) = partition_text(&name, &field_type) {
                fields.push((name, text));
            }
        }
    }
    let selected = fields
        .iter()
        .map(|(_, text)| format!("{text}, "))
        .collect::<String>();
    let mut statement = connection.prepare(&format!(
        "SELECT {selected}CAST(sum(record_count) AS BIGINT), count(*) FROM {files} \
         WHERE content = 0 GROUP BY ALL"
    ))?;
    let width = fields.len();
    let mut summed = statement
        .query_map([], |row| {
            let mut partition = Partition::new();
            for (index, (name, _)) in fields.iter().enumerate() {
                partition.insert(name.clone(), row.get::<_, Option<String>>(index)?);
            }
            let records: i64 = row.get(width)?;
            let files: i64 = row.get(width + 1)?;
            Ok((partition, records, files))
        })?
        .map(|row| {
            let (partition, records, files) = row?;
            Ok(PartitionRows {
                partition,
                record_count: u64::try_from(records)?,
                files: usize::try_from(files)?,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    summed.sort_by(|a, b| a.partition.cmp(&b.partition));
    Ok(summed)
}

pub(crate) async fn run() -> anyhow::Result<()> {
    // The read-only catalog token and the read-only key pair (or the lane's catalog client): this
    // command can change nothing.
    let catalog = CatalogSettings::reader_from_env()?.rest_catalog().await?;
    let work = tempfile::tempdir().context("no directory for the DuckDB stage")?;
    let stage =
        DuckDbParquetStage::open_reading_lakehouse(work.path(), &LakehouseRead::from_env()?)?;
    // Every line first: the lock on stdin is not held across a catalog call.
    let mut tables = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.context("failed to read the asked tables from stdin")?;
        tables.extend(table(&line)?);
    }
    for table in tables {
        let snapshot = catalog
            .load_current_snapshot_manifest_list(
                foundation_publisher_core::lakehouse_catalog::contract_table(&table)?,
            )
            .await
            .with_context(|| format!("failed to read the current snapshot of {table}"))?;
        let answer = match snapshot {
            None => TablePartitions {
                table,
                snapshot_id: None,
                partitions: Vec::new(),
            },
            Some(snapshot) => {
                let partitions = partitions(&stage, &table, snapshot.snapshot_id)
                    .with_context(|| format!("failed to read the manifests of {table}"))?;
                TablePartitions {
                    table,
                    snapshot_id: Some(snapshot.snapshot_id),
                    partitions,
                }
            }
        };
        println!("{}", serde_json::to_string(&answer)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use foundation_publisher_silver::duckdb_parquet_stage::DuckDbParquetStage;

    use super::{partition_text, table};

    #[test]
    fn a_line_names_one_table() -> anyhow::Result<()> {
        assert_eq!(
            table(" silver.parcel_boundary ")?,
            Some("silver.parcel_boundary".to_owned())
        );
        assert_eq!(table("")?, None);
        for bad in ["parcels", "a.b.c", "silver.P", "silver.p x"] {
            assert!(table(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    /// A partition value is written as the manifests' reader wrote it, whatever `DuckDB` types it as.
    #[test]
    fn partition_values_keep_the_snapshot_scans_text() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(root.path())?;
        let connection = stage.connection();
        let read = |field_type: &str, literal: &str| -> anyhow::Result<Option<String>> {
            let text = partition_text("v", field_type)
                .ok_or_else(|| anyhow::anyhow!("{field_type} has no text"))?;
            Ok(connection.query_row(
                &format!("SELECT {text} FROM (SELECT {{'v': {literal}}} AS partition)"),
                [],
                |row| row.get(0),
            )?)
        };
        assert_eq!(read("VARCHAR", "'202609'")?, Some("202609".to_owned()));
        assert_eq!(read("INTEGER", "7::INTEGER")?, Some("7".to_owned()));
        assert_eq!(read("BOOLEAN", "true")?, Some("true".to_owned()));
        assert_eq!(read("DATE", "DATE '1970-01-11'")?, Some("10".to_owned()));
        assert_eq!(
            read(
                "TIMESTAMP WITH TIME ZONE",
                "TIMESTAMPTZ '1970-01-01 00:00:01+00'"
            )?,
            Some("1000000".to_owned())
        );
        assert_eq!(read("VARCHAR", "NULL::VARCHAR")?, None);
        assert!(partition_text("v", "DECIMAL(10,2)").is_none());
        Ok(())
    }
}
