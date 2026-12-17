//! `export-legal-dong-pairing-inputs` and `append-legal-dong-code-changes`: the lakehouse side of
//! the 법정동 code-change pairing (root ADR-0143, ADR-0145).
//!
//! the AWS lane's `run-lineage-stewardship` runs the pairing's rules (`legal_dong_code_change_pairs.py`, plain
//! Python) between these two: `DuckDB` inside the publisher writes the tables the rules read into
//! the run's work folder, then appends the rows they decided to `silver.legal_dong_code_change`
//! in the table's one commit of the pass, which records every load unit
//! (`silver_load_lane::TablePass`, root ADR-0631), and writes the table back for the projection
//! (root ADR-0559, ADR-0560). They were the Spark session of that job. Every read is pinned on the
//! snapshot the table's `main` is at when the command starts.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{bail, ensure, Context};
use chrono::NaiveDate;
use foundation_publisher_core::{acceptance_gates, lakehouse_data_commit::LakehouseDataCommitter};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    legal_dong_code_change_stage::ChangeRow,
    legal_dong_code_snapshot_stage::FullTableContract,
    legal_dong_pairing_rules::{
        db_decisions, edition_evidence, official_links, snapshot_rows, summary_differences,
        validate_run, ValidateInputs,
    },
    legal_dong_pairing_stage::{
        at_head, export_changes, export_official_links, export_parcels, export_snapshot,
        read_edition_parcels, stage_append, stage_unit, AppendUnit, PolygonCounts, APPENDED_FILE,
        CHANGE_TABLE, HELD_FILE, HISTORY_TABLE, LINKS_FILE, PARCEL_TABLE, POLYGON_GATE,
        PYTHON_VALIDATE_FILE, RECORDED_FILE, RUST_VALIDATE_FILE, SHADOW_FILE, SNAPSHOT_FILE,
        SNAPSHOT_TABLE,
    },
    process_memory,
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::json;

use crate::{
    onbid_silver_load::{contract, head, locked, pinned, seconds},
    public_data_control_support::required_env_value,
    silver_load_lane::TablePass,
};

const DIR_ENV: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_DIR;
const PHASE_ENV: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_PHASE;
const SNAPSHOT_DATE_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SNAPSHOT_DATE;
const SOURCE_RECORD_ID_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SOURCE_RECORD_ID;
const OFFICIAL_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_OFFICIAL_HISTORY;
const DECISIONS_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_STEWARD_DECISIONS_OUTPUT;
/// The variable the rules read the parcel source contract from (`vworld_parcel_editions.CONTRACT_ENV`).
const SOURCE_CONTRACT_ENV: &str = "VWORLD_PARCEL_SOURCE_CONTRACT";
/// The one 시도 a shadow run reads the parcels of; unset in a writing run.
const SHADOW_SIDO_ENV: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SIDO;

fn stage_in(directory: &Path) -> anyhow::Result<DuckDbParquetStage> {
    DuckDbParquetStage::open_reading_lakehouse(directory, &LakehouseRead::from_env()?)
}

/// Whether the official parcel-number history is read (`OFFICIAL_ENV`).
fn official_on() -> anyhow::Result<bool> {
    match std::env::var(OFFICIAL_ENV).as_deref() {
        Ok("1") => Ok(true),
        Ok("0") | Err(_) => Ok(false),
        Ok(other) => bail!("{OFFICIAL_ENV} is 1 or 0, not {other:?}"),
    }
}

/// The 시도 a shadow run reads the parcels of, when the lane runs one (`SHADOW_SIDO_ENV`).
fn shadow_sido() -> Option<String> {
    std::env::var(SHADOW_SIDO_ENV)
        .ok()
        .filter(|sido| !sido.is_empty())
}

/// `validate`: the Rust rules judge the run's work folder and write nothing (SSOT 25).
///
/// They read the files the `tables` phase wrote, the steward database's export and the parcel source
/// contract the Python rules read, and the parcels straight from the table (one 시도's in a shadow
/// run, as the `parcels` phase exported them). Writes `rust-validate.json`, and `shadow.json`: when
/// the Python rules' `python-validate.json` is beside it, the keys where the two differ.
fn validate(directory: &Path, parcel_head: i64) -> anyhow::Result<serde_json::Value> {
    let read = |path: &Path| -> anyhow::Result<serde_json::Value> {
        serde_json::from_slice(
            &std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
        )
        .with_context(|| format!("{} is not JSON", path.display()))
    };
    let rows = snapshot_rows(&read(&directory.join(SNAPSHOT_FILE))?)?;
    FullTableContract::compiled()?.check_table_size(rows.len() as u64, None)?;
    let recorded: Vec<ChangeRow> = serde_json::from_value(read(&directory.join(RECORDED_FILE))?)?;
    let links = if official_on()? {
        Some(official_links(&std::fs::read_to_string(
            directory.join(LINKS_FILE),
        )?)?)
    } else {
        None
    };
    let decisions = db_decisions(&read(Path::new(&required_env_value(DECISIONS_ENV)?))?)?;
    let parcel_source = read(Path::new(&required_env_value(SOURCE_CONTRACT_ENV)?))?;
    let sido = shadow_sido();
    let stage = stage_in(directory)?;
    let parcels = at_head(&stage, contract(PARCEL_TABLE.as_str())?, parcel_head)?;
    let bound = acceptance_gates::threshold(POLYGON_GATE, "non_polygon_share")?;
    let mut polygons = PolygonCounts::new();
    let jibun = edition_evidence(&rows, &parcel_source, |edition, codes, lots| {
        let codes = codes
            .iter()
            .filter(|code| sido.as_deref().is_none_or(|sido| code.starts_with(sido)))
            .cloned()
            .collect();
        read_edition_parcels(
            &stage,
            &parcels,
            &parcel_source,
            bound,
            &mut polygons,
            edition,
            &codes,
            lots,
        )
    })?;
    let inputs = ValidateInputs {
        rows: &rows,
        recorded: &recorded,
        parcel_source: &parcel_source,
        decisions: &decisions,
        official_links: links.as_deref(),
        table_source_record_id: &required_env_value(SOURCE_RECORD_ID_ENV)?,
        now: chrono::Utc::now(),
    };
    let mut summary = validate_run(stage.connection(), &inputs, &jibun)?;
    summary["official_parcel_links"] = links
        .as_ref()
        .map_or_else(|| json!("off"), |links| json!(links.len()));
    summary["non_polygon_parcels_skipped"] = polygons
        .iter()
        .filter(|(_, (_, skipped))| *skipped > 0)
        .map(|(edition, (_, skipped))| (edition.clone(), json!(skipped)))
        .collect::<serde_json::Map<_, _>>()
        .into();
    let written = directory.join(RUST_VALIDATE_FILE);
    std::fs::write(&written, format!("{summary}\n"))
        .with_context(|| format!("cannot write {}", written.display()))?;
    let python = directory.join(PYTHON_VALIDATE_FILE);
    let python = if python.exists() {
        Some(read(&python)?)
    } else {
        None
    };
    let differences = python
        .as_ref()
        .map(|python| summary_differences(python, &summary));
    let shadow = json!({"sido": sido, "differences": differences,
                        "python_pairs": python.as_ref().map(|python| python["pairs"].clone()),
                        "rust_pairs": summary["pairs"],
                        "would_append": summary["would_append"].as_array().map_or(0, Vec::len)});
    let path = directory.join(SHADOW_FILE);
    std::fs::write(&path, format!("{shadow}\n"))
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(shadow)
}

/// Writes the files of one phase and prints the summary line.
///
/// `tables`: the snapshot, the recorded changes and, when the official history is on, its links.
/// `parcels`: the answer to each request the rules wrote from the snapshot.
pub(crate) async fn export() -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    let directory = PathBuf::from(required_env_value(DIR_ENV)?);
    let phase = required_env_value(PHASE_ENV)?;
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let written = match phase.as_str() {
        "tables" => {
            let day = required_env_value(SNAPSHOT_DATE_ENV)?;
            let snapshot_date = NaiveDate::parse_from_str(&day, "%Y-%m-%d")
                .with_context(|| format!("{SNAPSHOT_DATE_ENV} {day:?} is not YYYY-MM-DD"))?;
            let record = required_env_value(SOURCE_RECORD_ID_ENV)?;
            let official = official_on()?;
            let snapshot_head = pinned(&catalog, SNAPSHOT_TABLE).await?;
            // A change table nothing was written to holds no change.
            let change_head = catalog
                .load_main_snapshot_history(CHANGE_TABLE)
                .await?
                .and_then(|history| history.first().map(|snapshot| snapshot.snapshot_id));
            let history_head = if official {
                Some(pinned(&catalog, HISTORY_TABLE).await?)
            } else {
                None
            };
            let stage = stage_in(&directory)?;
            let snapshots = at_head(&stage, contract(SNAPSHOT_TABLE.as_str())?, snapshot_head)?;
            let rows = export_snapshot(&stage, &snapshots, snapshot_date, &record, &directory)?;
            ensure!(
                rows > 0,
                "{SNAPSHOT_TABLE} holds no rows of {record} on {day}"
            );
            let changes = contract(CHANGE_TABLE.as_str())?;
            let recorded = change_head
                .map(|head| at_head(&stage, changes, head))
                .transpose()?;
            let recorded = export_changes(
                &stage,
                changes,
                recorded.as_deref(),
                &directory,
                RECORDED_FILE,
            )?;
            let links = history_head
                .map(|head| {
                    let source = at_head(&stage, contract(HISTORY_TABLE.as_str())?, head)?;
                    export_official_links(&stage, &source, &directory)
                })
                .transpose()?;
            json!({"snapshot_rows": rows, "recorded_changes": recorded, "official_links": links})
        }
        "parcels" => {
            let parcel_head = pinned(&catalog, PARCEL_TABLE).await?;
            let stage = stage_in(&directory)?;
            let parcels = at_head(&stage, contract(PARCEL_TABLE.as_str())?, parcel_head)?;
            let answers = export_parcels(&stage, &parcels, &directory, shadow_sido().as_deref())?;
            json!({
                "requests": answers.len(),
                "editions_not_loaded": answers.iter().filter(|answer| !answer.present).count(),
                "parcel_rows": answers.iter().map(|answer| answer.rows).sum::<u64>(),
            })
        }
        "validate" => {
            let parcel_head = pinned(&catalog, PARCEL_TABLE).await?;
            validate(&directory, parcel_head)?
        }
        other => bail!("{PHASE_ENV} is tables, parcels or validate, not {other:?}"),
    };
    let summary = json!({
        "job": "legal_dong_code_change_pairs", "engine": "duckdb", "phase": phase, "written": written,
        "seconds": seconds(started), "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    println!("legal-dong-pairing-inputs-summary-json {summary}");
    Ok(())
}

/// The load units as one pass of the change table: each unit's rows (`stage_unit`) added under its
/// `derivation_run_id`, then the table's one commit recording every unit. Returns whether steward
/// rows and whether the run's changes were appended.
///
/// # Errors
/// A unit the table records already (it collided with an earlier run's), and what the commit
/// refuses.
async fn append_units(
    catalog: &IcebergRestCatalog,
    committer: &LakehouseDataCommitter,
    stage: &Mutex<DuckDbParquetStage>,
    units: &[AppendUnit],
) -> anyhow::Result<(bool, bool)> {
    let changes = contract(CHANGE_TABLE.as_str())?;
    let mut pass = TablePass::open(catalog, Some(committer), stage, changes, false).await?;
    let (mut steward_rows_appended, mut changes_appended) = (false, false);
    for unit in units {
        stage_unit(&*locked(stage)?, changes, unit)?;
        let added = pass.add(stage, std::slice::from_ref(&unit.unit), Some("pair_unit"))?;
        ensure!(
            added,
            "the ingest registry already holds the load unit {} of {} rows the table does not hold; they would be \
             dropped without a word. Each run must load under its own unit.",
            unit.unit,
            unit.rows
        );
        steward_rows_appended |= unit.steward;
        changes_appended |= !unit.steward;
    }
    pass.commit(committer, stage, None).await?;
    Ok((steward_rows_appended, changes_appended))
}

/// Appends the rows of `append.jsonl`, writes the table back and prints the summary line.
///
/// Each load unit (a steward decision file, then the run's changes) is recorded by its
/// `derivation_run_id` in the pass's one commit. The rules already left out every change the table
/// holds, so a registry that answers "already loaded" means the unit collided with an earlier
/// run's: the rows would be dropped without a word, and the command fails instead.
pub(crate) async fn append_changes() -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    let directory = PathBuf::from(required_env_value(DIR_ENV)?);
    let changes = contract(CHANGE_TABLE.as_str())?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    // A table is born on its first commit (root ADR-0564 §1), as the Spark job made it.
    committer.create_table_if_absent(changes).await?;
    // The staged rows live as long as the stage: it is kept until the commit is done.
    let stage = Mutex::new(stage_in(&directory)?);
    let units = stage_append(&*locked(&stage)?, changes, &directory)?;
    let (steward_rows_appended, changes_appended) =
        append_units(&catalog, &committer, &stage, &units).await?;
    // The projection is written from the table as it now stands, read back.
    let now_head = head(&catalog, CHANGE_TABLE).await?;
    let held = {
        let stage = &*locked(&stage)?;
        let source = now_head
            .map(|head| at_head(stage, changes, head))
            .transpose()?;
        export_changes(stage, changes, source.as_deref(), &directory, HELD_FILE)?
    };
    drop(stage);
    let appended = json!({
        // "" while the table has no snapshot, as the hub exports read it.
        "change_table_snapshot_id": now_head.map(|head| head.to_string()).unwrap_or_default(),
        "steward_rows_appended": steward_rows_appended,
        "changes_appended": changes_appended,
    });
    let path = directory.join(APPENDED_FILE);
    std::fs::write(&path, format!("{appended}\n"))
        .with_context(|| format!("cannot write {}", path.display()))?;
    let summary = json!({
        "job": "legal_dong_code_change_pairs", "engine": "duckdb", "contract": CHANGE_TABLE,
        "load_units": units.len(), "rows": units.iter().map(|unit| unit.rows).sum::<u64>(), "held_rows": held,
        "appended": appended, "seconds": seconds(started),
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    println!("legal-dong-code-changes-append-summary-json {summary}");
    Ok(())
}

#[cfg(test)]
mod tests;
