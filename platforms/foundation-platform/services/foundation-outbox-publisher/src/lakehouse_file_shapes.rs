//! What the production shape ledger asks of each table's live data files, read from the table's
//! manifests with the lakehouse read-only key (root ADR-0259, ADR-0314, ADR-0565): the sets of field
//! ids the files were written with, and, for a table read by a cluster key, each file's bounds of it.
//! No data file is opened; it answers what `$files` answered through Trino.
//!
//! The manifests are read by the publisher's `DuckDB` (its Iceberg extension's `iceberg_files` and
//! `iceberg_column_stats` at the snapshot, root ADR-0559 §1), on either catalog, not by the
//! hand-written snapshot scan (audit row 3, W121 2026-12-02).
//!
//! stdin: one table per line, `<namespace>.<name>` and optionally its cluster key column.
//! Answers, in the file `--answers` names (`answers_file`; stdout is the process's log): one JSON
//! object per table, in the order asked:
//! `{"table", "snapshot_id", "files", "shapes": [[field id, ...], ...], "bounds": [[lower, upper], ...]}`.
//! A table with no snapshot has `snapshot_id` null and no file; `bounds` is present only when a key
//! was asked, sorted, and leaves out a file the manifest recorded no text bound of the key for.

use std::io::BufRead as _;

use anyhow::{bail, Context};
use foundation_publisher_core::lakehouse_catalog::CatalogSettings;
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_in, DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG,
};
use serde::Serialize;

use crate::answers_file::{Answers, AnswersFile};

/// One line of stdin: the table and the cluster key whose bounds are wanted.
#[derive(Debug, Eq, PartialEq)]
struct Asked {
    table: String,
    key: Option<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
struct TableFiles {
    table: String,
    snapshot_id: Option<i64>,
    files: usize,
    shapes: Vec<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bounds: Option<Vec<[String; 2]>>,
}

fn asked(line: &str) -> anyhow::Result<Option<Asked>> {
    let mut words = line.split_whitespace();
    let Some(table) = words.next() else {
        return Ok(None);
    };
    let valid = |word: &str| {
        !word.is_empty()
            && word
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
    };
    let key = words.next().map(str::to_owned);
    if words.next().is_some()
        || table.matches('.').count() != 1
        || !valid(table)
        || key
            .as_deref()
            .is_some_and(|key| !valid(key) || key.contains('.'))
    {
        bail!("expected `<namespace>.<name> [<key column>]`, got {line:?}");
    }
    Ok(Some(Asked {
        table: table.to_owned(),
        key,
    }))
}

/// A file's field ids as the query lists them (`1,2,3`; empty for none).
fn shape(listed: Option<&str>) -> anyhow::Result<Vec<i64>> {
    listed
        .filter(|text| !text.is_empty())
        .map(|text| {
            text.split(',')
                .map(|id| {
                    id.trim()
                        .parse::<i64>()
                        .context("a field id that is not a number")
                })
                .collect()
        })
        .unwrap_or_else(|| Ok(Vec::new()))
}

/// The answer for `asked`'s table at `snapshot` from its live data files.
fn table_files(
    stage: &DuckDbParquetStage,
    asked: &Asked,
    snapshot: i64,
) -> anyhow::Result<TableFiles> {
    let relation = table_in(LAKEHOUSE_CATALOG, &asked.table)?;
    let files = format!("iceberg_files({relation}, snapshot_from_id => {snapshot})");
    let connection = stage.connection();
    let count: i64 = connection.query_row(
        &format!("SELECT count(*) FROM {files} WHERE content = 0"),
        [],
        |row| row.get(0),
    )?;
    let mut listed = connection.prepare(&format!(
        "SELECT DISTINCT array_to_string(list_sort(list_distinct(map_keys(column_sizes))), ',') \
         FROM {files} WHERE content = 0"
    ))?;
    let mut shapes = listed
        .query_map([], |row| row.get::<_, Option<String>>(0))?
        .map(|row| shape(row?.as_deref()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    shapes.sort();
    shapes.dedup();
    let bounds = match &asked.key {
        None => None,
        Some(key) => {
            // A live data file's text bounds of the key: the replaced entries a snapshot's manifests
            // still list are left out (`status`), as are delete files and a key that is not text.
            let mut statement = connection.prepare(&format!(
                "SELECT lower_bound, upper_bound \
                 FROM iceberg_column_stats({relation}, snapshot_from_id => {snapshot}) \
                 WHERE column_name = ? AND status <> 'DELETED' AND content = 'DATA' \
                   AND column_type = 'VARCHAR' AND lower_bound IS NOT NULL AND upper_bound IS NOT NULL \
                 ORDER BY 1, 2"
            ))?;
            let rows = statement
                .query_map([key.as_str()], |row| Ok([row.get(0)?, row.get(1)?]))?
                .collect::<Result<Vec<[String; 2]>, _>>()?;
            Some(rows)
        }
    };
    Ok(TableFiles {
        table: asked.table.clone(),
        snapshot_id: Some(snapshot),
        files: usize::try_from(count)?,
        shapes,
        bounds,
    })
}

pub(crate) async fn run(file: AnswersFile) -> anyhow::Result<()> {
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
        tables.extend(asked(&line)?);
    }
    let mut answers = Answers::open(&file)?;
    for asked in tables {
        let snapshot = catalog
            .load_current_snapshot_manifest_list(
                foundation_publisher_core::lakehouse_catalog::contract_table(&asked.table)?,
            )
            .await
            .with_context(|| format!("failed to read the current snapshot of {}", asked.table))?;
        let answer = match snapshot {
            None => TableFiles {
                table: asked.table.clone(),
                snapshot_id: None,
                files: 0,
                shapes: Vec::new(),
                bounds: asked.key.as_ref().map(|_| Vec::new()),
            },
            Some(snapshot) => table_files(&stage, &asked, snapshot.snapshot_id)
                .with_context(|| format!("failed to read the manifests of {}", asked.table))?,
        };
        answers.write(&answer)?;
    }
    answers.finish()
}

#[cfg(test)]
mod tests {
    use super::{asked, shape, Asked};

    #[test]
    fn a_line_names_one_table_and_at_most_its_key() -> anyhow::Result<()> {
        assert_eq!(
            asked("silver.parcels pnu")?,
            Some(Asked {
                table: "silver.parcels".to_owned(),
                key: Some("pnu".to_owned())
            })
        );
        assert_eq!(asked("   ")?, None);
        for bad in [
            "parcels",
            "a.b.c",
            "silver.parcels pnu extra",
            "silver.Parcels",
            "silver.p;x",
            "silver.p a.b",
        ] {
            assert!(asked(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn a_shape_is_the_listed_field_ids() -> anyhow::Result<()> {
        assert_eq!(shape(Some("1,2,3"))?, vec![1, 2, 3]);
        assert_eq!(shape(Some(""))?, Vec::<i64>::new());
        assert_eq!(shape(None)?, Vec::<i64>::new());
        assert!(shape(Some("1,x")).is_err());
        Ok(())
    }
}
