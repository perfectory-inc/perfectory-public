//! `probe-parcel-registry` and `load-parcel-registry`: the next step of `silver.parcel_registry`
//! (root ADR-0113 §2·§3·§7(b), ADR-0243, ADR-0490 §4a).
//!
//! `parcel-registry-cycle.sh` asks which regions a run takes (`probe-parcel-registry`: the 시도 the
//! registry holds nothing for, or the regions no row registers the candidate edition for yet) and
//! runs one step per region (`load-parcel-registry`: bootstrap, advance or upgrade, chosen from
//! what the registry as of the edition holds). `DuckDB` inside the publisher builds the step
//! (`foundation_publisher_silver::parcel_registry_stage`) on the registry at the head its pass opened
//! on, and the publisher appends it in the table's one commit of that pass, which records the run's
//! id, so the same step is never appended twice (`silver_load_lane::TablePass`; root ADR-0559,
//! ADR-0560, ADR-0631). It was the Spark job `parcel_registry_to_silver.py`. The lines the script
//! reads are the ones the Spark job printed: `parcel-registry-probe {json}`,
//! `parcel-registry-advance-probe {json}` and `parcel-registry-summary-json {json}`.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter;
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    parcel_registry_stage::{
        advance_regions, build_step, ledger_unready, missing_regions, snapshot_ids_through, Pins,
        StepRequest, BOUNDARY_TABLE, LINEAGE_RUN_TABLE, LINEAGE_TABLE, TABLE,
    },
    process_memory,
    vworld_parcel_editions::valid_from_utc,
    vworld_parcel_source_contract::served_edition_view,
};
use foundation_shared_kernel::settings;
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::json;

use crate::{
    onbid_silver_load::{
        contract, head, input_pin, locked, pinned, seconds, served_snapshot_id, PARCEL_SOURCE,
    },
    silver_load_lane::TablePass,
};

const PREFIX: &str = "FOUNDATION_PLATFORM_PARCEL_REGISTRY_";
/// The AWS lane's work directory (`<env_prefix>_OUTPUT_DIR`, collect_lane.py).
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_PARCEL_REGISTRY_OUTPUT_DIR";

/// The step's setting `<PREFIX>name`, when it is set (a blank one is refused, root ADR-0410 R1).
fn optional(name: &str) -> anyhow::Result<Option<String>> {
    Ok(settings::one(&format!("{PREFIX}{name}"))?)
}

/// The step's setting `<PREFIX>name`, refused by name when unset.
fn required(name: &str) -> anyhow::Result<String> {
    Ok(settings::required(&format!("{PREFIX}{name}"))?)
}

fn sido(text: &str) -> Vec<String> {
    text.split(',').map(str::to_owned).collect()
}

/// The edition asked for: the served one unless another is named, and another only when the
/// caller says so (`ALLOW_NON_SERVED_EDITION=1`), as the Spark job's reader flag did.
fn to_snapshot() -> anyhow::Result<String> {
    let served = served_snapshot_id()?;
    let Some(asked) = optional("TO_SNAPSHOT_ID")? else {
        return Ok(served);
    };
    ensure!(
        asked == served || optional("ALLOW_NON_SERVED_EDITION")?.as_deref() == Some("1"),
        "{asked} is not the served edition {served}; set {PREFIX}ALLOW_NON_SERVED_EDITION=1 to read another"
    );
    Ok(asked)
}

/// `command` with what `probe-parcel-registry` and `load-parcel-registry` need from the unit's
/// environment: the three configurations [`open`] loads. The stage directory and the step's own variables
/// are the script's (`parcel-registry-cycle.sh`), not the unit's. For describing only (never parsed).
pub(crate) fn settings(command: clap::Command) -> clap::Command {
    LakehouseRead::settings(LakehouseDataCommitter::settings(command))
}

struct Opened {
    committer: LakehouseDataCommitter,
    catalog: IcebergRestCatalog,
    stage: Mutex<DuckDbParquetStage>,
    pins: Pins,
}

/// The catalog, a stage under `stage_dir`, and the heads of the three tables, pinned once. The catalog is the
/// one the environment names: the current one, or Lakekeeper with the lane's client (#1902's class).
async fn open(stage_dir: &Path) -> anyhow::Result<Opened> {
    let committer = LakehouseDataCommitter::from_env().await?;
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        stage_dir,
        &LakehouseRead::from_env()?,
    )?);
    let pins = Pins {
        registry: head(&catalog, TABLE).await?,
        boundaries: pinned(&catalog, BOUNDARY_TABLE).await?,
        lineage: input_pin(&catalog, LINEAGE_TABLE).await?,
        ledger: input_pin(
            &catalog,
            lakehouse_domain::SILVER_LAND_FOREST_LEDGER.table_name,
        )
        .await?,
        lineage_run: input_pin(&catalog, LINEAGE_RUN_TABLE).await?,
    };
    Ok(Opened {
        committer,
        catalog,
        stage,
        pins,
    })
}

/// Prints which regions a run takes; writes nothing.
pub(crate) async fn probe() -> anyhow::Result<()> {
    let question = required("PROBE")?;
    let snapshot = to_snapshot()?;
    let through = snapshot_ids_through(PARCEL_SOURCE, &snapshot)?;
    let opened = open(&PathBuf::from(required("STAGE_DIR")?)).await?;
    let table_contract = contract(TABLE.as_str())?;
    let stage = &*locked(&opened.stage)?;
    match question.as_str() {
        "missing" => {
            let missing = missing_regions(stage, table_contract, opened.pins, &snapshot, &through)?;
            println!(
                "parcel-registry-probe {}",
                json!({"to_snapshot_id": snapshot, "missing": missing})
            );
        }
        "advance" => {
            let waiting = advance_regions(stage, table_contract, opened.pins, &snapshot, &through)?
                .into_iter()
                .map(|region| {
                    json!([
                        region.to_sido,
                        region.from_sido,
                        region.from_snapshot,
                        region.parcels
                    ])
                })
                .collect::<Vec<_>>();
            println!(
                "parcel-registry-advance-probe {}",
                json!({"to_snapshot_id": snapshot, "waiting": waiting})
            );
        }
        other => bail!("{PREFIX}PROBE is `missing` or `advance`, not {other:?}"),
    }
    Ok(())
}

/// Builds and appends one region's step, and prints the summary line.
pub(crate) async fn run() -> anyhow::Result<()> {
    let request = StepRequest {
        to_snapshot: to_snapshot()?,
        to_date: required("TO_DATE")?,
        to_sido: sido(&required("TO_SIDO")?),
        from_sido: optional("FROM_SIDO")?.as_deref().map(sido),
        from_snapshot: optional("FROM_SNAPSHOT_ID")?,
        bootstrap: optional("BOOTSTRAP")?.as_deref() == Some("1"),
    };
    ensure!(
        request.bootstrap || request.from_snapshot.is_some(),
        "{PREFIX}FROM_SNAPSHOT_ID is required unless {PREFIX}BOOTSTRAP=1"
    );
    let summary = optional("SUMMARY_OUTPUT")?;
    step(
        &PathBuf::from(required("STAGE_DIR")?),
        &request,
        summary.as_deref(),
    )
    .await
    .map(|_| ())
}

/// The AWS lane's command (B4 of the Basin move, root ADR-0635 addendum), forward only: the registry is
/// migrated state (its ids are what is served), copied from Basin with its history, never built here from an
/// empty table: until it holds a snapshot the lane waits. On a registry that holds one it does what
/// `parcel-registry-cycle.sh` did for the served edition: a bootstrap step for each 시도 the stage's chain
/// (`ID_RULES_VERSION`) holds nothing for, whose ids are the earlier chain's (an id is the uuid5 of its PNU
/// and first day; root ADR-0113 2026-12-09 addendum), then an advance step for each region that has not reached the served edition (over the
/// lineage pairs, `advance_regions`). The candidate edition's advance waits for the parcel-edition promotion
/// controller's move to AWS.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let stage_dir = PathBuf::from(settings::required(LANE_OUTPUT_ENV)?).join("stage");
    let snapshot = served_snapshot_id()?;
    let edition = served_edition_view(PARCEL_SOURCE)?["edition"]
        .as_str()
        .map(str::to_owned)
        .context("the served edition has no name")?;
    let to_date = valid_from_utc(&edition)?.format("%Y-%m-%d").to_string();
    let through = snapshot_ids_through(PARCEL_SOURCE, &snapshot)?;
    let (missing, waiting, unready) = {
        let opened = open(&stage_dir).await?;
        if opened.pins.registry.is_none() {
            println!("parcel-registry-waiting the registry holds no snapshot: it is migrated from Basin, not built here");
            foundation_publisher_core::pipes::outcome("waiting", None);
            return Ok(());
        }
        let table_contract = contract(TABLE.as_str())?;
        let stage = &*locked(&opened.stage)?;
        let waiting = advance_regions(stage, table_contract, opened.pins, &snapshot, &through)?;
        // An advance reads the land and forest ledger for the parcels the edition lacks (root
        // ADR-0113 2026-12-09 addendum): until one dated on or after the edition is in, every
        // advance waits, and the not-ready check brings the lane back.
        let regions = waiting
            .iter()
            .flat_map(|region| sido(&region.to_sido))
            .collect::<Vec<_>>();
        let unready = if regions.is_empty() {
            None
        } else {
            ledger_unready(stage, opened.pins, &to_date, &regions)?
        };
        (
            missing_regions(stage, table_contract, opened.pins, &snapshot, &through)?,
            waiting,
            unready,
        )
    };
    println!(
        "parcel-registry-probe {}",
        json!({"to_snapshot_id": snapshot, "missing": missing, "waiting": waiting.len()})
    );
    let mut changed = false;
    // Each step's summary, in the run's outcome: Dagster shows it on the run's done check.
    let mut steps = Vec::new();
    for (to_sido, _) in missing {
        let request = StepRequest {
            to_snapshot: snapshot.clone(),
            to_date: to_date.clone(),
            to_sido: vec![to_sido],
            from_sido: None,
            from_snapshot: None,
            bootstrap: true,
        };
        let (appended, summary) = step(&stage_dir, &request, None).await?;
        changed |= appended;
        steps.push(summary);
    }
    if let Some(why) = unready {
        println!("parcel-registry-waiting {why}");
        foundation_publisher_core::pipes::not_ready(&why);
        foundation_publisher_core::pipes::outcome("waiting", None);
        return Ok(());
    }
    for region in waiting {
        let request = StepRequest {
            to_snapshot: snapshot.clone(),
            to_date: to_date.clone(),
            to_sido: sido(&region.to_sido),
            from_sido: Some(sido(&region.from_sido)),
            from_snapshot: Some(region.from_snapshot),
            bootstrap: false,
        };
        let (appended, summary) = step(&stage_dir, &request, None).await?;
        changed |= appended;
        steps.push(summary);
    }
    foundation_publisher_core::pipes::outcome(
        if changed { "changed" } else { "unchanged" },
        Some(&json!({ "steps": steps })),
    );
    Ok(())
}

/// Builds and appends the step of `request`, prints the summary line (and writes it to `summary_output`);
/// whether it appended, and the summary.
async fn step(
    stage_dir: &Path,
    request: &StepRequest,
    summary_output: Option<&str>,
) -> anyhow::Result<(bool, serde_json::Value)> {
    let started = Instant::now();
    let through = snapshot_ids_through(PARCEL_SOURCE, &request.to_snapshot)?;
    let opened = open(stage_dir).await?;
    let table_contract = contract(TABLE.as_str())?;
    // A table is born on its first commit (root ADR-0564 §1), as the Spark job made it.
    opened
        .committer
        .create_table_if_absent(table_contract)
        .await?;
    // The step is built on the registry at the head its commit is made on.
    let mut pass = TablePass::open(
        &opened.catalog,
        Some(&opened.committer),
        &opened.stage,
        table_contract,
        false,
    )
    .await?;
    let pins = Pins {
        registry: pass.head(),
        ..opened.pins
    };
    // One instant for the step, to the second, as the Spark job took one.
    let recorded_at = DateTime::from_timestamp(Utc::now().timestamp(), 0)
        .context("the clock names no instant")?;
    let step = build_step(
        &*locked(&opened.stage)?,
        table_contract,
        pins,
        request,
        &through,
        recorded_at,
    )?;
    // Recorded by the run's id: the same inputs give the same id, and a step the table already
    // holds appends nothing. A step with no row writes nothing at all.
    let appended = if step.rows > 0 {
        pass.add(
            &opened.stage,
            std::slice::from_ref(&step.derivation_run_id),
            Some("registry_staged"),
        )?;
        pass.commit(&opened.committer, &opened.stage, None)
            .await?
            .appended
    } else {
        false
    };
    drop(opened.stage);
    let mut summary = json!({
        "job": "parcel_registry_to_silver",
        "engine": "duckdb",
        "mode": step.mode.name(),
        "rows": step.rows,
        "snapshot_parcels": step.snapshot_parcels,
        "derivation_run_id": step.derivation_run_id,
        "appended": appended,
        "to_snapshot_id": request.to_snapshot,
        "seconds": seconds(started),
        // The unit's limit is set from this (root ADR-0455): the most its cgroup held this run.
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    for (name, value) in &step.counts {
        summary[name] = json!(value);
    }
    if let Some(path) = summary_output {
        std::fs::write(
            path,
            format!("{}\n", serde_json::to_string_pretty(&summary)?),
        )
        .with_context(|| format!("cannot write {path}"))?;
    }
    println!("parcel-registry-summary-json {summary}");
    Ok((appended, summary))
}
