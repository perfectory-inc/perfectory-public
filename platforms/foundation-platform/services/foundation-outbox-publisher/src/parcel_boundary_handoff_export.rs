//! `export-parcel-boundary-handoff`: the handoff a parcel tile bake reads (`served_handoff`:
//! create-only JSONL parts and a summary), written from
//! what the served boundaries' build left: the current rows of a committed snapshot of
//! `gold.parcel_boundary` (its head by default), or a rehearsal's files (root
//! ADR-0618 §9). Read through the lane's catalog client (Lakekeeper on AWS). The tile assets
//! (`tile_assets`, root ADR-0618 §2) export one 시도 at a time (`SIDO`, §10): each prefix's archive
//! is baked from its own handoff.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    parcel_boundary_served_stage::{handoff_line, GEOMETRY_SRID, UNIT},
    parcel_nearby_stage::{NearbyPins, Source},
};
use foundation_shared_kernel::settings;
use serde_json::json;

use crate::{
    gold_versions_support::contract,
    kind_versions_build::{sido_range, BOUNDARY_SERVED_BUILD},
    served_handoff::{Parts, SUMMARY_SCHEMA},
};

const ENV: &str = "FOUNDATION_PLATFORM_PARCEL_BOUNDARY_HANDOFF_";
const JOB: &str = "parcel_boundary_served_gold";
const DEFAULT_PARTS: u64 = 64;
/// The columns of a served row the handoff carries or summarises.
const COLUMNS: [&str; 6] = [
    "pnu",
    "geometry_wkb",
    "origin",
    "source_snapshot_id",
    "silver_iceberg_snapshot_id",
    "edits_through_change_seq",
];

fn env(name: &str) -> anyhow::Result<Option<String>> {
    Ok(settings::one(&format!("{ENV}{name}"))?)
}

fn parsed<T>(name: &str) -> anyhow::Result<Option<T>>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    Ok(settings::one_parsed(&format!("{ENV}{name}"))?)
}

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
    pub summary: Option<PathBuf>,
    /// The parts wanted; a part holds at most the rows over this.
    pub parts_wanted: u64,
    /// A rehearsal's `sido=NN.parquet` files in place of a committed snapshot.
    pub rehearsal: Option<PathBuf>,
    /// The committed snapshot read; its head when `None`.
    pub snapshot: Option<i64>,
    /// The one 시도 exported; every 시도 when `None`.
    pub sido: Option<String>,
}

impl Request {
    /// The request the `{ENV}` settings make.
    pub(crate) fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            output: PathBuf::from(settings::required(&format!("{ENV}OUTPUT_DIR"))?),
            summary: env("SUMMARY")?.map(PathBuf::from),
            parts_wanted: parsed::<u64>("PARTS")?.unwrap_or(DEFAULT_PARTS),
            rehearsal: env("REHEARSAL_DIR")?.map(PathBuf::from),
            snapshot: parsed::<i64>("SNAPSHOT")?,
            sido: env("SIDO")?,
        })
    }
}

/// Writes the handoff of the served rows the `{ENV}` settings name.
pub(crate) async fn run() -> anyhow::Result<()> {
    export(Request::from_env()?).await.map(|_| ())
}

/// Writes the handoff of the served rows `request` names; returns its summary.
#[allow(clippy::too_many_lines)]
pub(crate) async fn export(request: Request) -> anyhow::Result<serde_json::Value> {
    let Request {
        output,
        summary: summary_path,
        parts_wanted,
        rehearsal,
        snapshot: snapshot_asked,
        sido: only,
    } = request;
    ensure!(parts_wanted > 0, "a handoff needs at least one part");
    ensure!(
        rehearsal.is_none() || snapshot_asked.is_none(),
        "a handoff is of a committed snapshot or of a rehearsal, not both"
    );
    if let Some(sido) = &only {
        ensure!(
            sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()),
            "{sido:?} is not a 시도 code"
        );
    }
    let table =
        foundation_publisher_core::lakehouse_catalog::contract_table(BOUNDARY_SERVED_BUILD.table)?;
    let versions = contract(table.as_str())?;
    // The snapshot handed off, and its current rows' current table there (root ADR-0656 §7): the
    // served rows are read through it, never by the rule over the table's history.
    let mut pinned = BTreeMap::new();
    if rehearsal.is_none() {
        let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
        let snapshot = match snapshot_asked {
            Some(snapshot) => snapshot,
            None => catalog
                .load_input_pin(table)
                .await?
                .flatten()
                .with_context(|| format!("{table} holds no snapshot to hand off"))?,
        };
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
        pinned.insert(table.to_string(), snapshot);
        pinned.insert(current.table_name.to_string(), at);
    }
    let snapshot = pinned.get(table.as_str()).copied();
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
    let columns = COLUMNS.join(", ");
    // The served rows of one 시도, as a relation: the rehearsal's file, or the snapshot's current rows.
    let pins = NearbyPins(pinned);
    let source = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: &pins,
    };
    let latest = versions
        .current_row_latest()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    let rows_of = |sido: &str| -> anyhow::Result<String> {
        Ok(match &rehearsal {
            Some(dir) => {
                let text = dir
                    .join(format!("sido={sido}.parquet"))
                    .to_str()
                    .context("the rehearsal directory must be UTF-8")?
                    .replace('\\', "/");
                ensure!(
                    !text.contains('\''),
                    "the rehearsal directory holds a quote"
                );
                format!("SELECT {columns} FROM read_parquet('{text}')")
            }
            None => latest.current_rows_sql(
                &source.current(table.as_str())?,
                &COLUMNS,
                &sido_range(sido)?,
            ),
        })
    };
    // Every 시도 the served rows lie in, in PNU order.
    let sidos: Vec<String> = match &rehearsal {
        Some(dir) => {
            let mut sidos = Vec::new();
            for entry in
                std::fs::read_dir(dir).with_context(|| format!("cannot list {}", dir.display()))?
            {
                let name = entry?.file_name().to_string_lossy().into_owned();
                if let Some(sido) = name
                    .strip_prefix("sido=")
                    .and_then(|rest| rest.strip_suffix(".parquet"))
                {
                    sidos.push(sido.to_owned());
                }
            }
            sidos.sort();
            sidos
        }
        None => connection
            .prepare(&format!(
                "SELECT DISTINCT substr(pnu, 1, 2) FROM ({}) ORDER BY 1",
                latest.current_rows_sql(&source.current(table.as_str())?, &["pnu"], "TRUE")
            ))?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<_, _>>()?,
    };
    let sidos: Vec<String> = match &only {
        Some(sido) => {
            ensure!(sidos.contains(sido), "{table} serves no row in 시도 {sido}");
            vec![sido.clone()]
        }
        None => sidos,
    };
    let mut total = 0_u64;
    let (mut editions, mut through, mut silver) = (
        std::collections::BTreeSet::new(),
        0_i64,
        std::collections::BTreeSet::new(),
    );
    for sido in &sidos {
        let (rows, edition, held_through, held_silver): (
            i64,
            Option<String>,
            Option<i64>,
            Option<String>,
        ) = connection.query_row(
            &format!(
                "SELECT count(*), max(source_snapshot_id) FILTER (WHERE origin = 'source'), \
                       max(edits_through_change_seq), max(silver_iceberg_snapshot_id) FROM ({})",
                rows_of(sido)?
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        total += u64::try_from(rows)?;
        editions.extend(edition);
        through = through.max(held_through.unwrap_or(0));
        silver.extend(held_silver);
    }
    ensure!(
        total > 0,
        "the served set is empty; a bake of nothing would erase the layer"
    );
    ensure!(
        editions.len() == 1,
        "the served rows carry the editions {editions:?}, not one"
    );
    let mut parts = Parts::new(&output, total.div_ceil(parts_wanted));
    for sido in &sidos {
        write_rows(
            connection,
            &format!(
                "SELECT pnu, geometry_wkb, origin FROM ({}) ORDER BY pnu",
                rows_of(sido)?
            ),
            &mut parts,
        )?;
    }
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
        "canonical_iceberg_snapshot_id": snapshot.map_or_else(|| "rehearsal".to_owned(), |snapshot| snapshot.to_string()),
        "edits_through_change_seq": through,
        "served_row_count": written,
        "current_records": total,
        "output_path": output.display().to_string(),
        "silver_iceberg_snapshot_id": silver.iter().next_back(),
        "source_snapshot_id": editions.iter().next(),
        "handoff_parts": parts,
        "handoff_scope": "full",
        "table": table,
        "sido": only,
        "rehearsal_dir": rehearsal.as_ref().map(|dir| dir.display().to_string()),
    });
    if let Some(path) = summary_path {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut text = serde_json::to_string_pretty(&summary)?;
        text.push('\n');
        std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
    }
    println!(
        "parcel-boundary-served-gold-summary-json {}",
        serde_json::to_string(&summary)?
    );
    Ok(summary)
}
