//! `export-legal-dong-pairing-inputs` and `append-legal-dong-code-changes`: the 법정동 code-change
//! pairing (root ADR-0143, ADR-0145).
//!
//! The AWS lane's `run-lineage-stewardship` runs the two in turn. The first writes the tables the
//! rules read into the run's work folder (`tables`), or judges one 시도 and writes nothing
//! (`validate`). The second judges the folder with the rules ([`legal_dong_pairing_rules`]; plain
//! Python until 2026-12, SSOT 25), appends the rows they decided to `silver.legal_dong_code_change`
//! in the table's one commit of the pass, which records every load unit
//! (`silver_load_lane::TablePass`, root ADR-0631), reads the table back and writes what the run
//! hands on: the crosswalk projection, the steward list, the recorded steward decisions and the
//! summary (root ADR-0559, ADR-0560). Every read is pinned on the snapshot the table's `main` is at
//! when the command starts.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter;
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    legal_dong_code_change_stage::ChangeRow,
    legal_dong_code_snapshot_stage::FullTableContract,
    legal_dong_pairing_rules::{
        crosswalk_of_changes, db_decisions, edition_evidence, judge_run, judgement_summary,
        official_links, projection_document, review_handoff, snapshot_rows, validate_summary,
        Judgement, TableRow, ValidateInputs,
    },
    legal_dong_pairing_stage::{
        at_head, export_changes, export_official_links, export_snapshot, polygon_bound,
        read_edition_parcels, report_polygons, stage_append, stage_unit, write_append, AppendUnit,
        PolygonCounts, APPENDED_FILE, CHANGE_TABLE, HELD_FILE, HISTORY_TABLE, LINKS_FILE,
        PARCEL_TABLE, PROJECTION_FILE, RECORDED_FILE, REVIEW_HANDOFF_FILE, SNAPSHOT_FILE,
        SNAPSHOT_TABLE, STEWARD_FOLD_FILE, SUMMARY_FILE, VALIDATE_FILE,
    },
    process_memory,
    vworld_parcel_editions::cadastral_sido,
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
/// The day of the full table paired, `YYYY-MM-DD`.
const SNAPSHOT_DATE_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SNAPSHOT_DATE;
const SOURCE_RECORD_ID_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SOURCE_RECORD_ID;
const OFFICIAL_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_OFFICIAL_HISTORY;
const DECISIONS_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_STEWARD_DECISIONS_OUTPUT;
/// The parcel source contract the run read, with the editions the collector accepted over it.
const SOURCE_CONTRACT_ENV: &str = "VWORLD_PARCEL_SOURCE_CONTRACT";
/// The one 시도 a run that writes nothing reads the parcels of; unset in a writing run.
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

/// The 시도 a run that writes nothing reads the parcels of, when the lane runs one (`SHADOW_SIDO_ENV`).
fn shadow_sido() -> Option<String> {
    std::env::var(SHADOW_SIDO_ENV)
        .ok()
        .filter(|sido| !sido.is_empty())
}

/// What the rules decided over the run's work folder, and what they read to decide it.
struct Judged {
    judgement: Judgement,
    rows: Vec<TableRow>,
    cadastral: Vec<String>,
    official_read: bool,
    /// The official links read (or `off`) and each edition's boundaries that are not polygons.
    evidence_read: serde_json::Map<String, serde_json::Value>,
    now: DateTime<Utc>,
}

fn read_json(path: &Path) -> anyhow::Result<serde_json::Value> {
    serde_json::from_slice(
        &std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("{} is not JSON", path.display()))
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> anyhow::Result<()> {
    std::fs::write(path, format!("{}\n", serde_json::to_string(value)?))
        .with_context(|| format!("cannot write {}", path.display()))
}

/// The rules over the files the `tables` phase wrote, the steward database's export, the parcel
/// source contract the run read, and the parcels straight from the table at `parcel_head` (one
/// 시도's when the lane names one).
fn judge(directory: &Path, parcel_head: i64) -> anyhow::Result<Judged> {
    let rows = snapshot_rows(&read_json(&directory.join(SNAPSHOT_FILE))?)?;
    FullTableContract::compiled()?.check_table_size(rows.len() as u64, None)?;
    let recorded: Vec<ChangeRow> =
        serde_json::from_value(read_json(&directory.join(RECORDED_FILE))?)?;
    let official_read = official_on()?;
    let links = if official_read {
        Some(official_links(&std::fs::read_to_string(
            directory.join(LINKS_FILE),
        )?)?)
    } else {
        None
    };
    let decisions = db_decisions(&read_json(Path::new(&required_env_value(DECISIONS_ENV)?))?)?;
    let parcel_source = read_json(Path::new(&required_env_value(SOURCE_CONTRACT_ENV)?))?;
    let sido = shadow_sido();
    let stage = stage_in(directory)?;
    let parcels = at_head(&stage, contract(PARCEL_TABLE.as_str())?, parcel_head)?;
    let bound = polygon_bound()?;
    let mut polygons = PolygonCounts::new();
    let read = edition_evidence(&rows, &parcel_source, |edition, codes, lots| {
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
    });
    // The lane declares the gate's check, so every read reports its verdict, a refused one too.
    report_polygons(&polygons, bound)?;
    let jibun = read?;
    // Whole seconds, as the table records the instant.
    let now = DateTime::from_timestamp(Utc::now().timestamp(), 0).unwrap_or_else(Utc::now);
    let inputs = ValidateInputs {
        rows: &rows,
        recorded: &recorded,
        parcel_source: &parcel_source,
        decisions: &decisions,
        official_links: links.as_deref(),
        table_source_record_id: &required_env_value(SOURCE_RECORD_ID_ENV)?,
        now,
    };
    let judgement = judge_run(stage.connection(), &inputs, &jibun)?;
    let mut evidence_read = serde_json::Map::new();
    evidence_read.insert(
        "official_parcel_links".into(),
        links
            .as_ref()
            .map_or_else(|| json!("off"), |links| json!(links.len())),
    );
    evidence_read.insert(
        "non_polygon_parcels_skipped".into(),
        polygons
            .iter()
            .filter(|(_, (_, skipped))| *skipped > 0)
            .map(|(edition, (_, skipped))| (edition.clone(), json!(skipped)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
    );
    Ok(Judged {
        judgement,
        rows,
        cadastral: cadastral_sido(&parcel_source)?,
        official_read,
        evidence_read,
        now,
    })
}

/// `validate`: the rules judge the run's work folder (one 시도's parcels) and write nothing but
/// `validate.json`: the run's summary and the rows it would append.
fn validate(directory: &Path, parcel_head: i64) -> anyhow::Result<serde_json::Value> {
    let judged = judge(directory, parcel_head)?;
    let mut summary = validate_summary(&judged.judgement)?;
    summary["sido"] = json!(shadow_sido());
    for (name, value) in judged.evidence_read {
        summary[name] = value;
    }
    write_json(&directory.join(VALIDATE_FILE), &summary)?;
    Ok(json!({"sido": summary["sido"], "pairs": summary["pairs"],
              "would_append": summary["would_append"].as_array().map_or(0, Vec::len)}))
}

/// Writes the files of one phase and prints the summary line.
///
/// `tables`: the snapshot, the recorded changes and, when the official history is on, its links.
/// `validate`: the rules' judgement of one 시도, written nowhere but the folder.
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
        "validate" => {
            let parcel_head = pinned(&catalog, PARCEL_TABLE).await?;
            validate(&directory, parcel_head)?
        }
        other => bail!("{PHASE_ENV} is tables or validate, not {other:?}"),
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
    pass.commit(committer, stage).await?;
    Ok((steward_rows_appended, changes_appended))
}

/// Judges the run's work folder, appends what the rules decided, reads the table back and writes
/// what the run hands on, then prints the summary line.
///
/// Each load unit (a steward decision file, then the run's changes) is recorded by its
/// `derivation_run_id` in the pass's one commit. The rules already left out every change the table
/// holds, so a registry that answers "already loaded" means the unit collided with an earlier
/// run's: the rows would be dropped without a word, and the command fails instead.
pub(crate) async fn append_changes() -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    let directory = PathBuf::from(required_env_value(DIR_ENV)?);
    ensure!(
        shadow_sido().is_none(),
        "{SHADOW_SIDO_ENV} names one 시도: a run that reads one 시도's parcels writes nothing"
    );
    let changes = contract(CHANGE_TABLE.as_str())?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    // A table is born on its first commit (root ADR-0564 §1), as the Spark job made it.
    committer.create_table_if_absent(changes).await?;
    let judged = judge(&directory, pinned(&catalog, PARCEL_TABLE).await?)?;
    write_append(
        &directory,
        changes,
        &judged.judgement.steward,
        &judged.judgement.plan.fresh_changes,
    )?;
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
        let held = export_changes(stage, changes, source.as_deref(), &directory, HELD_FILE)?;
        // The projection is the crosswalk of the table as it now stands, read back: it can only say
        // what the table says.
        let rows: Vec<ChangeRow> = serde_json::from_value(read_json(&directory.join(HELD_FILE))?)?;
        let cadastral = judged.cadastral.iter().map(String::as_str).collect();
        let (crosswalk, _) = crosswalk_of_changes(stage.connection(), rows.iter(), &cadastral)?;
        ensure!(
            crosswalk == judged.judgement.plan.crosswalk,
            "{CHANGE_TABLE} read back a crosswalk other than the one this run planned; another writer \
             appended to it meanwhile. Run the pairing again."
        );
        held
    };
    drop(stage);
    let appended = json!({
        // "" while the table has no snapshot, as the hub exports read it.
        "change_table_snapshot_id": now_head.map(|head| head.to_string()).unwrap_or_default(),
        "steward_rows_appended": steward_rows_appended,
        "changes_appended": changes_appended,
    });
    write_json(&directory.join(APPENDED_FILE), &appended)?;
    hand_on(&directory, &judged, &appended)?;
    let summary = json!({
        "job": "legal_dong_code_change_pairs", "engine": "duckdb", "contract": CHANGE_TABLE,
        "load_units": units.len(), "rows": units.iter().map(|unit| unit.rows).sum::<u64>(), "held_rows": held,
        "appended": appended, "seconds": seconds(started),
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    println!("legal-dong-code-changes-append-summary-json {summary}");
    Ok(())
}

/// What the run hands on, from the plan and the table's snapshot after the append: the crosswalk
/// projection, the steward list, the steward database's decisions it recorded, and the summary.
fn hand_on(directory: &Path, judged: &Judged, appended: &serde_json::Value) -> anyhow::Result<()> {
    let plan = &judged.judgement.plan;
    let change_snapshot = appended["change_table_snapshot_id"]
        .as_str()
        .unwrap_or_default();
    write_json(
        &directory.join(PROJECTION_FILE),
        &projection_document(
            &plan.crosswalk,
            &required_env_value(SNAPSHOT_DATE_ENV)?,
            &required_env_value(SOURCE_RECORD_ID_ENV)?,
            change_snapshot,
            judged.now,
        ),
    )?;
    write_json(
        &directory.join(REVIEW_HANDOFF_FILE),
        &review_handoff(
            &plan.review,
            &judged.rows,
            judged.official_read,
            &plan.counts.official_partial_moves,
            judged.now,
        )?,
    )?;
    let decision_ids: Vec<&str> = judged
        .judgement
        .verdicts
        .iter()
        .filter(|(_, verdict)| verdict.as_str() == "recorded")
        .filter_map(|(name, _)| name.strip_prefix("db:"))
        .collect();
    write_json(
        &directory.join(STEWARD_FOLD_FILE),
        &json!({"derivation_run_id": judged.judgement.run_id, "decision_ids": decision_ids}),
    )?;
    let mut summary = judgement_summary(&judged.judgement)?;
    summary.extend(judged.evidence_read.clone());
    summary.insert("change_table_snapshot_id".into(), json!(change_snapshot));
    summary.insert(
        "changes_appended".into(),
        appended["changes_appended"].clone(),
    );
    summary.insert(
        "steward_rows_appended".into(),
        appended["steward_rows_appended"].clone(),
    );
    write_json(&directory.join(SUMMARY_FILE), &summary)
}

#[cfg(test)]
mod tests;
