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
//! commits). A month is a unit (root ADR-0349 addendum, W121g 2026-12-08): its rows merge its newest object of each
//! source by collected_at, the bulk export's attributes first, and every owed object of it is recorded by that merge.
//! A newest object quarantined leaves the month's rows as they are; its owed objects are recorded with no row. An object not started before the contract's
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

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use foundation_outbox::{object_storage::R2ObjectStorageConfig, R2ObjectStorage};
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    onbid_silver_stage::plan_dirs,
    place_identity_stage::{CODE_CHANGE_TABLE, DONG_NAME_TABLE, PARCEL_TABLE},
    process_memory,
    rt_molit_silver_stage::{
        link_bound_breached, load_reference, merge_month, month_changes, object_month,
        place_export, planned_objects, read_parcels, rejected_share, source_of_slug, stage_export,
        Matched, MonthSource, ObjectFormat, Pins, PlannedObject, RtMolitSource, Staged,
        API_SOURCE_PREFIX, REJECTED_TABLE, SOURCE_PREFIX, TABLE,
    },
    silver_changes::{result_checks, ResultChecks},
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::bronze_ledger_objects::LedgerObject;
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
    /// Adds a month's owed objects to the passes. Its summary line and whether it linked fewer unmasked lots than the
    /// contract's bound.
    ///
    /// To `rejected`, the lines its owed newest objects did not load; to `pass`, the month's merged rows
    /// (`rt_deals_<merged>`): new and changed names and the removal markers of the names neither source holds any
    /// more, compared with the month's rows at the pass's head.
    #[allow(clippy::too_many_lines)] // the month in its order: rejected lines, the line, placement, comparison
    fn load(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        month: &StagedMonth,
        (pass, rejected): (&mut TablePass, &mut TablePass),
        checks: &mut BTreeMap<&'static str, TableChecks>,
    ) -> anyhow::Result<(Value, bool)> {
        let started = Instant::now();
        let units = &month.owed;
        let mut sources = Vec::with_capacity(month.sides.len());
        for side in &month.sides {
            let staged = &side.staged;
            // Root ADR-0364: the lines not loaded land first, in their own table (its pass commits first), once: for
            // an object this pass owes, not for an earlier pass's newest object read again.
            if side.owed && staged.rejected > 0 {
                let rows = format!("rt_rejected_{}", side.index);
                let result = result_checks(&*locked(stage)?, contract(REJECTED_TABLE)?, &rows)?;
                let taken = rejected.add(
                    stage,
                    std::slice::from_ref(&side.object.object_key),
                    Some(&rows),
                )?;
                checks.entry(REJECTED_TABLE).or_default().staged(
                    &side.object.object_key,
                    result,
                    taken,
                );
            }
            sources.push(json!({
                "object": side.object.object_key,
                "collected_at": side.collected_at.to_rfc3339(),
                "owed": side.owed,
                "rows": staged.rows,
                "cancelled": staged.cancelled,
                "rejected": staged.rejected,
                "rejected_share": rejected_share(staged.rows, staged.rejected),
                "refused": staged.refused,
                "quarantined": staged.quarantined,
                "rejected_reasons": staged.rejected_reasons,
                "unrepresented_fields": staged.unrepresented_fields,
            }));
        }
        let mut line = serde_json::Map::new();
        for (name, value) in [
            ("dataset", json!(month.representative.dataset)),
            ("month", json!(month.representative.month)),
            ("objects", json!(units)),
            ("sources", json!(sources)),
        ] {
            line.insert(name.to_owned(), value);
        }
        let table = contract(TABLE)?;
        let Some((merged, matched)) = month.merged else {
            // A newest object refused or quarantined: the month keeps its rows until a newer object of that source
            // lands, and its owed objects are recorded with no row, so no later run stops on them again.
            let taken = pass.add(stage, units, None)?;
            checks.entry(TABLE).or_default().staged(
                &month.representative.object_key,
                ResultChecks::default(),
                taken,
            );
            line.insert("appended".to_owned(), json!(taken));
            line.insert("seconds".to_owned(), json!(seconds(started)));
            return Ok((Value::Object(line), false));
        };
        let (linked, changes, removed, result) = {
            let stage = &*locked(stage)?;
            let linked = place_export(
                stage,
                table,
                &month.representative,
                merged,
                self.ingested_at_epoch_seconds,
            )?;
            let (changes, removed) = month_changes(
                stage,
                table,
                pass.head(),
                &month.representative,
                self.ingested_at_epoch_seconds,
            )?;
            let result = result_checks(stage, table, "rt_changes")?;
            (linked, changes, removed, result)
        };
        let taken = pass.add(stage, units, Some("rt_changes"))?;
        checks
            .entry(TABLE)
            .or_default()
            .staged(&month.representative.object_key, result, taken);
        let breached = link_bound_breached(
            linked.lots,
            linked.unresolved_lots,
            self.source.link_bound(&month.representative.dataset),
        );
        #[allow(clippy::cast_precision_loss)] // lot counts of one month
        let unresolved_share = if linked.lots == 0 {
            0.0
        } else {
            linked.unresolved_lots as f64 / linked.lots as f64
        };
        for (name, value) in [
            (
                "matched",
                json!({"both": matched.both, "bulk_only": matched.first_only, "api_only": matched.second_only}),
            ),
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

/// One source's newest object of a month, as the pass reads it (root ADR-0349 addendum).
///
/// Owed by this plan, or an earlier pass's read again, so the month merges both sources' newest objects.
struct Side {
    object: PlannedObject,
    collected_at: DateTime<Utc>,
    owed: bool,
    api: bool,
}

/// A month the pass owes, its sources staged and merged.
struct StagedMonth {
    /// The keys of its owed objects: what its commit records.
    owed: Vec<String>,
    /// Its newest-landed owed object: the edition its rows and removal markers carry.
    representative: PlannedObject,
    sides: Vec<StagedSide>,
    /// Where the merge left its rows and how the sources matched; none when a newest object was not loaded whole.
    merged: Option<(usize, Matched)>,
}

/// A side as [`stage_export`] staged it at `index`.
struct StagedSide {
    object: PlannedObject,
    collected_at: DateTime<Utc>,
    owed: bool,
    index: usize,
    staged: Staged,
}

/// The newest object of each source of a (dataset, month), by `collected_at`, then key.
///
/// What the month's rows are made of, whatever order its objects landed in (root ADR-0349 addendum).
#[derive(Default)]
struct Newest<'a> {
    bulk: Option<&'a LedgerObject>,
    api: Option<&'a LedgerObject>,
}

/// [`Newest`] of every (dataset, month) of `listed`.
///
/// An object of a slug this load does not read, or whose key names no month, is none of them.
fn newest_by_month<'a>(
    source: &RtMolitSource,
    listed: &'a [LedgerObject],
) -> BTreeMap<(String, String), Newest<'a>> {
    let mut months: BTreeMap<(String, String), Newest<'a>> = BTreeMap::new();
    for object in listed {
        let Some((dataset, format)) = source_of_slug(source, &object.source_slug) else {
            continue;
        };
        let Ok(month) = object_month(&object.key, format) else {
            continue;
        };
        let newest = months.entry((dataset.to_owned(), month)).or_default();
        let slot = match format {
            ObjectFormat::ExportCsv => &mut newest.bulk,
            ObjectFormat::ApiPages => &mut newest.api,
        };
        if slot
            .is_none_or(|held| (held.collected_at, &held.key) < (object.collected_at, &object.key))
        {
            *slot = Some(object);
        }
    }
    months
}

/// Loads the plans under `PLAN_ROOT` (the host's run) and prints the summary line.
pub(crate) async fn run() -> anyhow::Result<()> {
    let slugs = lane_slugs(&RtMolitSource::compiled()?);
    load(&PathBuf::from(required_env_value(PLAN_ROOT_ENV)?), &slugs)
        .await
        .map(|_| ())
}

/// The bulk export's sources (the rt.molit bulk exports) and then the RTMS API's: every source a month merges.
fn lane_slugs(source: &RtMolitSource) -> Vec<String> {
    source
        .source_slugs()
        .split(',')
        .map(str::to_owned)
        .chain(
            source
                .datasets
                .iter()
                .map(|dataset| format!("{API_SOURCE_PREFIX}{dataset}")),
        )
        .collect()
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
    // The bulk history comes once through the host export and the AWS import (root ADR-0616 A4). A month merges its
    // newest objects by collected_at whatever landed first (root ADR-0349 addendum), so this only keeps the months
    // from being loaded once without their history and again with it.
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
    slugs = lane_slugs(&source);
    let merged = slugs.clone();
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
    crate::silver_load_lane::run_passes(&lane, |plan_root| {
        let slugs = merged.clone();
        async move { load(&plan_root, &slugs).await }
    })
    .await
}

/// Reads an earlier pass's newest object of a month again: the plan fetched only what it owes.
async fn companion(
    storage: &R2ObjectStorage,
    source: &RtMolitSource,
    plan_root: &Path,
    object: &LedgerObject,
    at: usize,
) -> anyhow::Result<PlannedObject> {
    let (dataset, format) = source_of_slug(source, &object.source_slug).with_context(|| {
        format!(
            "{}: {} is not a 실거래 source",
            object.key, object.source_slug
        )
    })?;
    let path = plan_root.join("companions").join(at.to_string());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let bytes = storage
        .get_object_bytes(&object.key)
        .await
        .with_context(|| format!("failed to read {}", object.key))?;
    std::fs::write(&path, &bytes).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(PlannedObject {
        object_key: object.key.clone(),
        dataset: dataset.to_owned(),
        month: object_month(&object.key, format)?,
        source_snapshot_id: object.landed_at.format("%Y%m%dT%H%M%SZ").to_string(),
        path,
        format,
    })
}

/// Loads every month the plan under `plan_root` owes an object of and prints the summary line.
///
/// Whether it loaded one (a month the time budget left is the next pass's). `slugs`: the sources the plan read,
/// whose ledger rows name each month's newest objects.
#[allow(clippy::too_many_lines)] // the run in its order: group, fetch, stage and merge, read parcels, load, report
async fn load(plan_root: &Path, slugs: &[String]) -> anyhow::Result<bool> {
    let started = Instant::now();
    let source = RtMolitSource::compiled()?;
    ensure!(
        source
            .attribute_precedence
            .iter()
            .map(String::as_str)
            .eq([SOURCE_PREFIX, API_SOURCE_PREFIX]),
        "the 실거래 contract's identity.attribute_precedence is {:?}; the merge reads the bulk export's attributes first",
        source.attribute_precedence
    );
    // Root ADR-0349 addendum: a month a unit. Every owed object of a (dataset, month) is recorded by one merge of the
    // month's newest object of each source, so a pass owes no repeat of a month and the rows depend on those two only.
    let owed = planned_objects(&plan_dirs(plan_root)?, &source)?;
    let mut months: Vec<((String, String), Vec<&PlannedObject>)> = Vec::new();
    for object in &owed {
        let month = (object.dataset.clone(), object.month.clone());
        match months.iter_mut().find(|(held, _)| *held == month) {
            Some((_, objects)) => objects.push(object),
            None => months.push((month, vec![object])),
        }
    }
    let listed = if months.is_empty() {
        Vec::new()
    } else {
        let ledger = crate::bronze_ledger_objects::ledger_from_env().await?;
        let listed = crate::bronze_ledger_objects::objects_of(&ledger, slugs).await?;
        ledger.close().await;
        listed
    };
    let newest = newest_by_month(&source, &listed);
    let storage =
        R2ObjectStorage::from_config(R2ObjectStorageConfig::lakehouse_reader_from_env().context(
            "the 실거래 load reads a month's earlier objects with the lakehouse reader key",
        )?);
    let mut sides = Vec::with_capacity(months.len());
    for ((dataset, month), objects) in &months {
        let held = newest
            .get(&(dataset.clone(), month.clone()))
            .with_context(|| format!("the ledger lists no object of {dataset} {month}"))?;
        let mut month_sides = Vec::new();
        for (object, api) in [(held.bulk, false), (held.api, true)] {
            let Some(object) = object else { continue };
            let planned = match objects
                .iter()
                .find(|planned| planned.object_key == object.key)
            {
                Some(planned) => (*planned).clone(),
                None => {
                    companion(
                        &storage,
                        &source,
                        plan_root,
                        object,
                        sides.len() * 2 + month_sides.len(),
                    )
                    .await?
                }
            };
            month_sides.push(Side {
                owed: objects
                    .iter()
                    .any(|planned| planned.object_key == object.key),
                object: planned,
                collected_at: object.collected_at,
                api,
            });
        }
        sides.push(month_sides);
    }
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
    let mut staged_months = Vec::with_capacity(months.len());
    let mut parcels_read = Value::Null;
    if !months.is_empty() {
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
        let mut next = 0_usize;
        let mut merged_deals = Vec::with_capacity(months.len());
        for ((_, objects), month_sides) in months.iter().zip(sides) {
            let mut staged_sides = Vec::with_capacity(month_sides.len());
            for side in month_sides {
                let staged = stage_export(
                    stage,
                    contract(TABLE)?,
                    &side.object,
                    next,
                    (&run.source, run.ingested_at_epoch_seconds, plan_root),
                )?;
                staged_sides.push((side, next, staged));
                next += 1;
            }
            let whole = staged_sides
                .iter()
                .all(|(_, _, staged)| !staged.refused && staged.quarantined.is_none());
            let merged = if whole {
                let bulk = staged_sides.iter().find(|(side, _, _)| !side.api);
                let api = staged_sides.iter().find(|(side, _, _)| side.api);
                let matched = merge_month(
                    stage,
                    &run.source,
                    (
                        bulk.map(|(_, index, _)| MonthSource {
                            index: *index,
                            collected_last: false,
                        }),
                        api.map(|(side, index, _)| MonthSource {
                            index: *index,
                            collected_last: bulk
                                .is_none_or(|(first, _, _)| side.collected_at > first.collected_at),
                        }),
                    ),
                    next,
                )?;
                merged_deals.push(next);
                next += 1;
                Some((next - 1, matched))
            } else {
                None
            };
            // The merged rows replace the sides' rows; their lines not loaded stay for the rejected table.
            for (_, index, _) in &staged_sides {
                stage
                    .connection()
                    .execute_batch(&format!("DROP TABLE IF EXISTS rt_deals_{index};"))?;
            }
            let representative = (*objects
                .last()
                .context("a month of the plan owes no object")?)
            .clone();
            staged_months.push(StagedMonth {
                owed: objects
                    .iter()
                    .map(|object| object.object_key.clone())
                    .collect(),
                representative,
                sides: staged_sides
                    .into_iter()
                    .map(|(side, index, staged)| StagedSide {
                        object: side.object,
                        collected_at: side.collected_at,
                        owed: side.owed,
                        index,
                        staged,
                    })
                    .collect(),
                merged,
            });
        }
        let read = read_parcels(stage, &pins, contract(PARCEL_TABLE)?, &merged_deals)?;
        parcels_read = json!({"asked": read.asked, "held": read.held});
    }
    // One commit per table a pass, on the head each opened on (root ADR-0635, the TablePass lanes' shape): a
    // commit per object made every later read plan over one more manifest (W121g, 2026-12-04).
    let mut pass = TablePass::open(&run.catalog, &stage, contract(TABLE)?, false).await?;
    let mut rejected_pass =
        TablePass::open(&run.catalog, &stage, contract(REJECTED_TABLE)?, false).await?;
    let mut loaded = Vec::with_capacity(staged_months.len());
    let mut checks = BTreeMap::new();
    let mut below_bound = Vec::new();
    let mut deferred = 0_u64;
    for month in &staged_months {
        if started.elapsed().as_secs_f64() > run.source.run_time_budget_seconds {
            deferred += 1;
            continue;
        }
        let (line, breached) =
            run.load(&stage, month, (&mut pass, &mut rejected_pass), &mut checks)?;
        if breached {
            below_bound.push(format!(
                "{} {}",
                month.representative.dataset, month.representative.month
            ));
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
    let quarantined: Vec<&str> = staged_months
        .iter()
        .flat_map(|month| &month.sides)
        .filter(|side| side.staged.quarantined.is_some() || side.staged.refused)
        .map(|side| side.object.object_key.as_str())
        .collect();
    let rejected: u64 = staged_months
        .iter()
        .flat_map(|month| &month.sides)
        .filter(|side| side.owed)
        .map(|side| side.staged.rejected)
        .sum();
    let summary = json!({
        "job": "load-rt-molit-real-transaction-silver",
        "engine": "duckdb",
        "status": if below_bound.is_empty() { "loaded" } else { "loaded_link_rate_below_bound" },
        "months": loaded,
        "parcels_read": parcels_read,
        "quarantined_exports": quarantined.len(),
        // Not started before the run's time budget: unrecorded, so the next run's plan owes them.
        "deferred_months": deferred,
        "rejected": rejected,
        "seconds": seconds(started),
        // The unit's limit is set from this (root ADR-0455): the most its cgroup held this run.
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    println!("rt-molit-real-transaction-summary-json {summary}");
    if !quarantined.is_empty() {
        eprintln!(
            "rt-molit-real-transaction: {} newest object(s) refused or quarantined whole (more lines rejected than \
             max_rejected_share); their months keep their rows, their lines are in {REJECTED_TABLE}: {}",
            quarantined.len(),
            quarantined.join(", ")
        );
    }
    if !below_bound.is_empty() {
        // Committed: the run's next passes go on, and it fails after the last (silver_load_lane::run_passes).
        return Err(crate::silver_load_lane::LoadedButSeen(format!(
            "{} month(s) linked fewer unmasked lots than the contract's bound; loaded, failing so it is seen: {}",
            below_bound.len(),
            below_bound.join(", ")
        ))
        .into());
    }
    Ok(!loaded.is_empty())
}

#[cfg(test)]
mod tests {
    use anyhow::Context;
    use chrono::{DateTime, Utc};
    use foundation_publisher_silver::rt_molit_silver_stage::RtMolitSource;

    use super::newest_by_month;
    use crate::bronze_ledger_objects::LedgerObject;
    use crate::{parse_command, Command};

    fn object(
        slug: &str,
        key: &str,
        collected: &str,
        landed: &str,
    ) -> anyhow::Result<LedgerObject> {
        let at = |text: &str| -> anyhow::Result<DateTime<Utc>> {
            Ok(DateTime::parse_from_rfc3339(text)?.with_timezone(&Utc))
        };
        Ok(LedgerObject {
            source_slug: slug.to_owned(),
            key: format!("bronze/source={slug}/{key}"),
            size_bytes: 1,
            collected_at: at(collected)?,
            landed_at: at(landed)?,
            former_keys: Vec::new(),
            provider_file_id: None,
            provider_updated_at: None,
        })
    }

    /// Root ADR-0349 addendum: a month is its newest object of each source by when the provider was asked.
    #[test]
    fn a_months_newest_objects_are_the_ones_asked_last_whatever_landed_last() -> anyhow::Result<()>
    {
        let source = RtMolitSource::compiled()?;
        let (bulk, api) = (
            "rtmolitgokr__real_transaction_land_trade",
            "datagokr__real_transaction_land_trade",
        );
        let listed = vec![
            // Asked first, landed last: the host's history imported after the collector's newer export.
            object(
                bulk,
                "period=2099-04/scope=nationwide/export--sha256-a.csv",
                "2099-05-01T00:00:00Z",
                "2099-05-09T00:00:00Z",
            )?,
            object(
                bulk,
                "period=2099-04/scope=nationwide/export--sha256-b.csv",
                "2099-05-03T00:00:00Z",
                "2099-05-03T00:00:00Z",
            )?,
            object(
                api,
                "x-209904--sha256-c.gz",
                "2099-05-02T00:00:00Z",
                "2099-05-02T00:00:00Z",
            )?,
            object(
                api,
                "x-209904--sha256-d.gz",
                "2099-04-30T00:00:00Z",
                "2099-05-10T00:00:00Z",
            )?,
            object(
                api,
                "x-209905--sha256-e.gz",
                "2099-06-02T00:00:00Z",
                "2099-06-02T00:00:00Z",
            )?,
            object(
                "rtmolitgokr__not_a_dataset",
                "period=2099-04/x.csv",
                "2099-07-01T00:00:00Z",
                "2099-07-01T00:00:00Z",
            )?,
        ];
        let mut reversed = listed.clone();
        reversed.reverse();
        for order in [&listed, &reversed] {
            let months = newest_by_month(&source, order);
            let april = months
                .get(&(
                    "real_transaction_land_trade".to_owned(),
                    "209904".to_owned(),
                ))
                .context("April has objects")?;
            assert_eq!(
                april.bulk.map(|object| object.key.ends_with("-b.csv")),
                Some(true)
            );
            assert_eq!(
                april.api.map(|object| object.key.ends_with("-c.gz")),
                Some(true)
            );
            let may = months
                .get(&(
                    "real_transaction_land_trade".to_owned(),
                    "209905".to_owned(),
                ))
                .context("May has an object")?;
            assert!(may.bulk.is_none() && may.api.is_some());
            assert_eq!(
                months.len(),
                2,
                "a slug the load does not read names no month"
            );
        }
        Ok(())
    }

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
