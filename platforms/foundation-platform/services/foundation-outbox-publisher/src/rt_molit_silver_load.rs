//! `load-rt-molit-real-transaction-silver`: the 국토교통부 실거래가 Silver load (root ADR-0348, ADR-0349,
//! ADR-0559).
//!
//! The lane's Dagster multi-asset runs it over the plan directories of `silver.real_transaction`
//! (`orchestration/dagster/rt_molit_lane.py`, root ADR-0616 §8; until the lane moves to AWS the Spark
//! job keeps loading on the data host). `DuckDB` inside the publisher reads every planned export once
//! (`foundation_publisher_silver::rt_molit_silver_stage`), reads the served parcels their lots can
//! ask about once, and then, oldest landing first, adds each object to the pass of each table it
//! writes (`silver_load_lane::TablePass`): the lines not loaded to `silver.real_transaction_rejected`
//! (root ADR-0364, whose commit lands first), then the month's new and changed names and the removal
//! markers of the names the export no longer holds, compared with the month's rows at the pass's
//! head. One commit per table records the pass's objects (W121g, 2026-12-04: a commit per object made
//! each later read plan over one more manifest, 3.5 s an object at a fresh head and 24 s after 340
//! commits). A pass takes one export per (dataset, month); a later export of the month is the next
//! pass's. A quarantined export is recorded with no row. An object not started before the contract's
//! run time budget is left unrecorded, so the next run's plan owes it again.
//! It was `rt_molit_real_transaction.py load` (Spark). `run-rt-molit-real-transaction-silver` is the AWS lane's one
//! command (`silver_load_lane::run_passes`, root ADR-0635 §2, B3): the same `load` over one plan of both sources, the
//! rt.molit bulk exports and the data.go.kr RTMS API pages (`api_pages`).
//!
//! Before the summary, one Dagster Pipes `report_asset_check` line per table and result check
//! (orchestration/dagster/load_checks.py): every object's rows were committed whole, repeat no key
//! of the table's unique gate and miss no required column. The last stdout line is
//! `rt-molit-real-transaction-summary-json {json}`; a run that linked fewer unmasked lots than the
//! contract's bound loads its rows and then fails, so it is seen.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};

use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    onbid_silver_stage::plan_dirs,
    place_identity_stage::{CODE_CHANGE_TABLE, DONG_NAME_TABLE, PARCEL_TABLE},
    process_memory,
    rt_molit_silver_stage::{
        link_bound_breached, load_reference, month_changes, place_export, planned_objects,
        read_parcels, rejected_share, stage_export, Pins, PlannedObject, RtMolitSource, Staged,
        API_SOURCE_PREFIX, REJECTED_TABLE, TABLE,
    },
    silver_changes::{result_checks, ResultChecks},
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::courtauction_silver_load::TableChecks;
use crate::onbid_silver_load::{contract, locked, pinned, seconds, served_snapshot_id};
use crate::public_data_control_support::required_env_value;
use crate::silver_load_lane::{LanePlan, PlanSource, TablePass};

const PLAN_ROOT_ENV: &str = "FOUNDATION_PLATFORM_RT_MOLIT_PLAN_ROOT";
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_RT_MOLIT_REAL_TRANSACTION_SILVER_OUTPUT_DIR";

struct Run {
    source: RtMolitSource,
    committer: LakehouseDataCommitter,
    catalog: IcebergRestCatalog,
    ingested_at_epoch_seconds: i64,
}

impl Run {
    /// Adds object `index`, staged as `staged`, to the passes: the lines not loaded to `rejected`, then the
    /// month's new and changed names and removal markers, compared with the month's rows at the pass's head, to
    /// `pass`. Its summary line and whether it linked fewer unmasked lots than the contract's bound.
    fn load(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        object: &PlannedObject,
        (staged, index): (&Staged, usize),
        (pass, rejected): (&mut TablePass, &mut TablePass),
        checks: &mut BTreeMap<&'static str, TableChecks>,
    ) -> anyhow::Result<(Value, bool)> {
        let started = Instant::now();
        let units = std::slice::from_ref(&object.object_key);
        // Root ADR-0364: the lines not loaded land first, in their own table (its pass commits first).
        if staged.rejected > 0 {
            let rows = format!("rt_rejected_{index}");
            let result = result_checks(&*locked(stage)?, contract(REJECTED_TABLE)?, &rows)?;
            let taken = rejected.add(stage, units, Some(&rows))?;
            checks
                .entry(REJECTED_TABLE)
                .or_default()
                .staged(&object.object_key, result, taken);
        }
        let mut line = serde_json::Map::new();
        for (name, value) in [
            ("object", json!(object.object_key)),
            ("dataset", json!(object.dataset)),
            ("month", json!(object.month)),
            ("rows", json!(staged.rows)),
            ("cancelled", json!(staged.cancelled)),
            ("rejected", json!(staged.rejected)),
            (
                "rejected_share",
                json!(rejected_share(staged.rows, staged.rejected)),
            ),
            ("refused", json!(staged.refused)),
            ("quarantined", json!(staged.quarantined)),
            ("rejected_reasons", json!(staged.rejected_reasons)),
            ("unrepresented_fields", json!(staged.unrepresented_fields)),
        ] {
            line.insert(name.to_owned(), value);
        }
        let table = contract(TABLE)?;
        if staged.quarantined.is_some() {
            // Recorded with no row and no comparison: an empty export compared with the month would
            // remove every row the month holds. No later run stops on it again.
            let taken = pass.add(stage, units, None)?;
            checks.entry(TABLE).or_default().staged(
                &object.object_key,
                ResultChecks::default(),
                taken,
            );
            line.insert("appended".to_owned(), json!(taken));
            line.insert("seconds".to_owned(), json!(seconds(started)));
            return Ok((Value::Object(line), false));
        }
        let (linked, changes, removed, result) = {
            let stage = &*locked(stage)?;
            let linked = place_export(stage, table, object, index, self.ingested_at_epoch_seconds)?;
            let (changes, removed) = month_changes(
                stage,
                table,
                pass.head(),
                object,
                self.ingested_at_epoch_seconds,
            )?;
            let result = result_checks(stage, table, "rt_changes")?;
            (linked, changes, removed, result)
        };
        let taken = pass.add(stage, units, Some("rt_changes"))?;
        checks
            .entry(TABLE)
            .or_default()
            .staged(&object.object_key, result, taken);
        let breached = link_bound_breached(
            linked.lots,
            linked.unresolved_lots,
            self.source.link_bound(&object.dataset),
        );
        #[allow(clippy::cast_precision_loss)] // lot counts of one export
        let unresolved_share = if linked.lots == 0 {
            0.0
        } else {
            linked.unresolved_lots as f64 / linked.lots as f64
        };
        for (name, value) in [
            ("changes", json!(changes)),
            ("removed", json!(removed)),
            (
                "linked",
                json!({"rows": linked.rows, "pnu": linked.pnu, "legal_dong_only": linked.legal_dong_only,
                       "unresolved": linked.unresolved}),
            ),
            ("unmasked_lots", json!(linked.lots)),
            ("unmasked_unresolved_share", json!(unresolved_share)),
            ("appended", json!(taken)),
            ("seconds", json!(seconds(started))),
        ] {
            line.insert(name.to_owned(), value);
        }
        Ok((Value::Object(line), breached))
    }
}

/// Loads the plans under `PLAN_ROOT` (the host's run) and prints the summary line.
pub(crate) async fn run() -> anyhow::Result<()> {
    load(&PathBuf::from(required_env_value(PLAN_ROOT_ENV)?))
        .await
        .map(|_| ())
}

/// The lane's command (`silver_load_lane::run_passes`): the host script's plan, load, late check, outcome line.
///
/// # Errors
/// As `run_passes`.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let (window_days, max_objects) = crate::silver_load_lane::silver_load_settings(
        foundation_publisher_collection::rt_molit_real_transaction_collect::CONTRACT_JSON,
        "rt-molit-real-transaction.contract.json",
    )?;
    let source = RtMolitSource::compiled()?;
    // The rt.molit bulk exports (the host collector's, history only once it is off) and the RTMS API pages.
    let mut slugs: Vec<String> = source
        .source_slugs()
        .split(',')
        .map(str::to_owned)
        .collect();
    // The bulk history comes once through the host export and the AWS import (root ADR-0616 A4): the API months
    // loaded before it would be replaced by the older bulk exports loaded after, so nothing loads until it is in.
    let ledger = crate::bronze_ledger_objects::ledger_from_env().await?;
    let outstanding = foundation_publisher_core::ledger_pool::awaiting_import(
        &ledger,
        &slugs.iter().cloned().collect::<BTreeSet<_>>(),
    )
    .await?;
    ledger.close().await;
    if let Some(outstanding) = outstanding {
        foundation_publisher_core::pipes::not_ready(&outstanding);
        foundation_publisher_core::pipes::outcome("waiting", None);
        return Ok(());
    }
    slugs.extend(
        source
            .datasets
            .iter()
            .map(|dataset| format!("{API_SOURCE_PREFIX}{dataset}")),
    );
    let lane = LanePlan {
        name: "rt-molit-real-transaction-silver",
        sources: vec![PlanSource {
            table: TABLE.to_owned(),
            slugs,
            window_days,
            max_objects,
        }],
        work: Path::new(&required_env_value(LANE_OUTPUT_ENV)?).join("plans"),
        always_load: false,
    };
    // A pass that loaded objects changed the table (their commits record them).
    crate::silver_load_lane::run_passes(&lane, |plan_root| async move { load(&plan_root).await })
        .await
}

/// Loads every object the plan under `plan_root` fetched and prints the summary line; whether it loaded an object
/// (an object the time budget left is the next pass's).
#[allow(clippy::too_many_lines)] // the run in its order: stage, read parcels, load, report
async fn load(plan_root: &Path) -> anyhow::Result<bool> {
    let started = Instant::now();
    let source = RtMolitSource::compiled()?;
    // One export per (dataset, month) a pass: each is compared with its month at the pass's head, so a later
    // export of the month waits for the next pass, after this one's commit (unrecorded, it is owed again).
    let mut months = BTreeSet::new();
    let (objects, repeats): (Vec<_>, Vec<_>) = planned_objects(&plan_dirs(plan_root)?, &source)?
        .into_iter()
        .partition(|object| months.insert((object.dataset.clone(), object.month.clone())));
    let committer = LakehouseDataCommitter::from_env().await?;
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        plan_root,
        &LakehouseRead::from_env()?,
    )?);
    // A table is born on its first commit (root ADR-0564 §1), as the Spark job made it.
    for table in [TABLE, REJECTED_TABLE] {
        committer.create_table_if_absent(contract(table)?).await?;
    }
    // One instant for the run, as the Spark job took one.
    let run = Run {
        source,
        committer,
        catalog,
        ingested_at_epoch_seconds: chrono::Utc::now().timestamp(),
    };
    let mut staged = Vec::with_capacity(objects.len());
    let mut parcels_read = Value::Null;
    if !objects.is_empty() {
        // Root ADR-0349 §5: names → codes from the newest snapshot, old codes → current through the
        // pairs in force, a PNU only when it is a parcel of the served edition. Read once a run.
        let pins = Pins {
            code_changes: pinned(&run.catalog, CODE_CHANGE_TABLE).await?,
            dong_names: pinned(&run.catalog, DONG_NAME_TABLE).await?,
            parcels: pinned(&run.catalog, PARCEL_TABLE).await?,
            served_snapshot_id: served_snapshot_id()?,
        };
        let stage = &*locked(&stage)?;
        load_reference(stage, &pins)?;
        for (index, object) in objects.iter().enumerate() {
            staged.push(stage_export(
                stage,
                contract(TABLE)?,
                object,
                index,
                (&run.source, run.ingested_at_epoch_seconds, plan_root),
            )?);
        }
        let read = read_parcels(stage, &pins, contract(PARCEL_TABLE)?, objects.len())?;
        parcels_read = json!({"asked": read.asked, "held": read.held});
    }
    // One commit per table a pass, on the head each opened on (root ADR-0635, the TablePass lanes' shape): a
    // commit per object made every later read plan over one more manifest (W121g, 2026-12-04).
    let mut pass = TablePass::open(&run.catalog, &stage, contract(TABLE)?, false).await?;
    let mut rejected_pass =
        TablePass::open(&run.catalog, &stage, contract(REJECTED_TABLE)?, false).await?;
    let mut loaded = Vec::with_capacity(objects.len());
    let mut checks = BTreeMap::new();
    let mut below_bound = Vec::new();
    let mut deferred = 0_u64;
    for (index, (object, staged)) in objects.iter().zip(&staged).enumerate() {
        if started.elapsed().as_secs_f64() > run.source.run_time_budget_seconds {
            deferred += 1;
            continue;
        }
        let (line, breached) = run.load(
            &stage,
            object,
            (staged, index),
            (&mut pass, &mut rejected_pass),
            &mut checks,
        )?;
        if breached {
            below_bound.push(object.object_key.clone());
        }
        loaded.push(line);
    }
    // Root ADR-0364: the lines not loaded land before the rows.
    for (table, table_pass) in [(REJECTED_TABLE, rejected_pass), (TABLE, pass)] {
        let committed = table_pass.commit(&run.committer, &stage, None).await?;
        // Checks only for a table a unit of the pass wrote, as before: none for the rejected lines' table of a
        // pass with none.
        if let Some(table_checks) = checks.get_mut(table) {
            table_checks.committed(committed.rows);
        }
    }
    drop(stage);
    for (table, table_checks) in &checks {
        for line in table_checks.pipes_lines(table) {
            println!("{line}");
        }
    }
    let quarantined: Vec<&str> = objects
        .iter()
        .zip(&staged)
        .filter(|(_, staged)| staged.quarantined.is_some())
        .map(|(object, _)| object.object_key.as_str())
        .collect();
    let rejected: u64 = loaded
        .iter()
        .filter_map(|line| line["rejected"].as_u64())
        .sum();
    let summary = json!({
        "job": "load-rt-molit-real-transaction-silver",
        "engine": "duckdb",
        "status": if below_bound.is_empty() { "loaded" } else { "loaded_link_rate_below_bound" },
        "objects": loaded,
        "parcels_read": parcels_read,
        "quarantined_exports": quarantined.len(),
        // Not started before the run's time budget: unrecorded, so the next run's plan owes them.
        "deferred": deferred,
        // A second export of a month this pass loads: unrecorded, the next pass's.
        "repeats_deferred": repeats.len(),
        "rejected": rejected,
        "seconds": seconds(started),
        // The unit's limit is set from this (root ADR-0455): the most its cgroup held this run.
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    println!("rt-molit-real-transaction-summary-json {summary}");
    if !quarantined.is_empty() {
        eprintln!(
            "rt-molit-real-transaction: {} export(s) quarantined whole (refused, or more lines rejected than \
             max_rejected_share); their lines are in {REJECTED_TABLE}, the run goes on: {}",
            quarantined.len(),
            quarantined.join(", ")
        );
    }
    if !below_bound.is_empty() {
        // Committed: the run's next passes go on, and it fails after the last (silver_load_lane::run_passes).
        return Err(crate::silver_load_lane::LoadedButSeen(format!(
            "{} object(s) linked fewer unmasked lots than the contract's bound; loaded, failing so it is seen: {}",
            below_bound.len(),
            below_bound.join(", ")
        ))
        .into());
    }
    Ok(!loaded.is_empty())
}

#[cfg(test)]
mod tests {
    use crate::{parse_command, Command};

    #[test]
    fn the_command_is_explicit() -> anyhow::Result<()> {
        assert_eq!(
            parse_command([
                "foundation-outbox-publisher",
                "load-rt-molit-real-transaction-silver"
            ])?,
            Command::LoadRtMolitRealTransactionSilver
        );
        Ok(())
    }
}
