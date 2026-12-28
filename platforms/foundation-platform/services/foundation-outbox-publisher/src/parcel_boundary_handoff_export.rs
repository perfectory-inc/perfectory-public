//! The handoff a parcel tile bake reads (`served_handoff`: create-only JSONL parts and a summary),
//! written from what the served boundaries' build left: the current rows of one 시도 of a committed
//! snapshot of `gold.parcel_boundary`. Read through the lane's catalog client (Lakekeeper on AWS).
//! The tile assets (`tile_assets`) export one 시도 a run (§10): each prefix's archive is baked from
//! its own handoff.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    input_source::{InputPins, Source},
    kind_versions_stage::laid_by,
    parcel_boundary_served_stage::{handoff_line, GEOMETRY_SRID, SERVED_BOUNDARIES, UNIT},
};
use serde_json::json;

use crate::{
    gold_versions_support::contract,
    kind_versions_build::{sido_range, BOUNDARY_SERVED_BUILD},
    served_handoff::{Parts, SUMMARY_SCHEMA},
};

const JOB: &str = "parcel_boundary_served_gold";
/// The columns of a served row the handoff carries or summarises.
const COLUMNS: [&str; 6] = [
    "pnu",
    "geometry_wkb",
    "origin",
    "source_snapshot_id",
    "silver_iceberg_snapshot_id",
    "edits_through_change_seq",
];

/// Writes the rows `query` answers (`pnu`, `geometry_wkb`, `origin`, ordered by `pnu`) as handoff
/// lines.
fn write_rows(connection: &Connection, query: &str, parts: &mut Parts) -> anyhow::Result<()> {
    let mut statement = connection.prepare(query)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let pnu: String = row.get(0)?;
        let wkb: Vec<u8> = row.get(1)?;
        let origin: String = row.get(2)?;
        parts.push(&handoff_line(&pnu, &wkb, &origin))?;
    }
    Ok(())
}

/// What one export writes.
pub(crate) struct Request {
    /// The parts directory; it must not exist yet.
    pub output: PathBuf,
    /// Where the summary is written, besides the log line.
    pub summary: PathBuf,
    /// The parts wanted; a part holds at most the rows over this.
    pub parts_wanted: u64,
    /// The committed snapshot read.
    pub snapshot: i64,
    /// The 시도 exported.
    pub sido: String,
}

/// Writes the handoff of the served rows `request` names; returns its summary.
#[allow(clippy::too_many_lines)]
pub(crate) async fn export(request: Request) -> anyhow::Result<serde_json::Value> {
    let Request {
        output,
        summary: summary_path,
        parts_wanted,
        snapshot,
        sido,
    } = request;
    ensure!(parts_wanted > 0, "a handoff needs at least one part");
    let table =
        foundation_publisher_core::lakehouse_catalog::contract_table(BOUNDARY_SERVED_BUILD.table)?;
    let versions = contract(table.as_str())?;
    // The snapshot's current rows are read through their current table there, never by the rule over
    // the table's history.
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let current = versions
        .current_table()
        .with_context(|| format!("{table} keeps no current table"))?;
    let at = catalog
        .load_current_pin(versions, snapshot)
        .await?
        .with_context(|| {
            format!(
                "current-table-unbuilt {} (input {table} pin {snapshot}): its history is not read \
                 in its place",
                current.table_name
            )
        })?;
    std::fs::create_dir_all(
        output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new(".")),
    )?;
    std::fs::create_dir(&output).with_context(|| {
        format!(
            "served-boundary bake handoff already exists and is evidence: {}",
            output.display()
        )
    })?;

    let work = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let connection = stage.connection();
    let pins = InputPins(BTreeMap::from([
        (table.to_string(), snapshot),
        (current.table_name.to_string(), at),
    ]));
    let source = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: &pins,
    };
    let served = versions.current_table_rows_sql(
        &source.current(table.as_str())?,
        &COLUMNS,
        // The 시도 the build commits by, whose state is this prefix's input version.
        &sido_range(laid_by(&SERVED_BOUNDARIES).0, &sido)?,
    );
    let (rows, edition, through, silver): (i64, Option<String>, Option<i64>, Option<String>) =
        connection.query_row(
            &format!(
                "SELECT count(*), max(source_snapshot_id) FILTER (WHERE origin = 'source'), \
                   max(edits_through_change_seq), max(silver_iceberg_snapshot_id) FROM ({served})"
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
    let total = u64::try_from(rows)?;
    ensure!(
        total > 0,
        "{table} serves no row in 시도 {sido}; a bake of nothing would erase the layer"
    );
    let edition =
        edition.with_context(|| format!("the served rows of 시도 {sido} carry no edition"))?;
    let mut parts = Parts::new(&output, total.div_ceil(parts_wanted));
    write_rows(
        connection,
        &format!("SELECT pnu, geometry_wkb, origin FROM ({served}) ORDER BY pnu"),
        &mut parts,
    )?;
    let parts = parts.finish()?;
    let written: u64 = parts.iter().map(|part| part.rows).sum();
    ensure!(
        written == total,
        "the handoff holds {written} rows, the served rows {total}"
    );
    let summary = json!({
        "schema_version": SUMMARY_SCHEMA,
        "job": JOB,
        "engine": "duckdb",
        "generated_at_utc": chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "status": "ready",
        "unit": UNIT,
        "feature_id_property": "pnu",
        "geometry_srid": GEOMETRY_SRID,
        "canonical_iceberg_snapshot_id": snapshot.to_string(),
        "edits_through_change_seq": through.unwrap_or(0),
        "served_row_count": written,
        "current_records": total,
        "output_path": output.display().to_string(),
        "silver_iceberg_snapshot_id": silver,
        "source_snapshot_id": edition,
        "handoff_parts": parts,
        "table": table,
        "sido": sido,
    });
    if let Some(parent) = summary_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(&summary)?;
    text.push('\n');
    std::fs::write(&summary_path, text)
        .with_context(|| format!("cannot write {}", summary_path.display()))?;
    println!(
        "parcel-boundary-served-gold-summary-json {}",
        serde_json::to_string(&summary)?
    );
    Ok(summary)
}
