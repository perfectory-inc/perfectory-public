//! A Silver lane that refreshes itself from the newest complete release in the Bronze ledger
//! (root ADR-0169 §2–4), in the shape of the FLOOR cycle (root ADR-0128).
//!
//! One run of `foundation-silver-refresh@<lane>.service`:
//!
//! 1. reads the ledger (`catalog.bronze_object`) and takes every provider month in which every
//!    source of the lane has an object, oldest first (`release::select_all`);
//! 2. asks the Silver table's own snapshot summaries, for each, whether that release is already in
//!    it — the `foundation.ingest-batch-objects` record `append_batch_once` commits with the rows. If
//!    it is, or a newer release of the lane is, that release is `unchanged` and nothing is read;
//! 3. otherwise stages the release's Bronze (verified against the ledger's bytes), runs the lane's
//!    export into the task's own work directory, and appends the release's changes in one commit
//!    with the publisher's `DuckDB` (`duckdb_release`, root ADR-0599), recording it: `changed`. The
//!    export's handoff never leaves the task: a run that fails after its export exports again
//!    (W121g, coordinator 2026-12-10). So a rebuilt (empty) table replays
//!    every release the ledger holds, oldest first, and a held one takes the months after its newest
//!    (append-only for all data, coordinator 2026-12-04, W121g).
//!
//! The last line of every successful run is `silver-refresh-outcome lane=… outcome=changed|unchanged
//! …` (ADR-0169 §4). The lane's runner values are its contract's (`lane.rs`); this file holds none.
//!
//! The VWorld land lanes (step 3) differ only in step 1 and in what one release is: the newest
//! vintage whose objects, read by their ZIP member names, cover the contract's regions
//! (`land.rs`). Steps 2 and 3 are the same: the table's own record, the lane's existing export,
//! the same load.
use foundation_shared_kernel::settings;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

use anyhow::{ensure, Context};
use lakehouse_infrastructure::IcebergRestCatalog;

mod duckdb_release;
mod execute;
mod land;
#[cfg(test)]
mod land_tests;
mod lane;
mod release;
#[cfg(test)]
mod tests;

use super::invocation_cleanup::{self, Job};
use execute::Runtime;
use lane::{ExportKind, Lane, LaneContract};
use release::Release;

/// The publisher command every lane's contract names as its export. The executable owns the
/// command parser, so it checks that each one is a command the release can start (root ADR-0200).
pub fn export_commands() -> anyhow::Result<Vec<String>> {
    Lane::all()
        .into_iter()
        .map(|lane| Ok(lane.contract()?.export))
        .collect()
}

const LANE_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_LANE";
/// The lane's state and work: the host script's data-disk directory, an AWS run's output directory (collect_lane's
/// `<prefix>_OUTPUT_DIR` of the lane's `FOUNDATION_PLATFORM_SILVER_REFRESH` prefix).
const STATE_ROOT_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_OUTPUT_DIR";
/// The admitted release the host script runs from; an AWS run has none beside its work.
const RELEASE_ROOT_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_RELEASE_ROOT";
/// `silver-refresh.sh <lane> --plan`: decide, report, and do nothing else.
const PLAN_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_PLAN";
/// The tables Dagster selected for this run (comma-separated), set when it asks for some of a lane's tables:
/// the family runs only the members that write them (orchestration/dagster/aws/definitions.py, W121g).
const SELECTED_TABLES_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_SELECTED_TABLES";
/// `TimeoutStartSec` of `infra/systemd/foundation-silver-refresh@.service` (a test reads the unit).
pub(super) const UNIT_TIME_LIMIT_MINUTES: i64 = 150;
/// No compare bucket starts later than this into a run (root ADR-0318). The largest bucket of the
/// largest compared table, 시도 41 of `silver.land_use_plan` (46,842,275 of 247,584,668 rows,
/// measured 2026-10-28), is about 31 minutes at the 2026-10-21 rate (131,664,668 rows in 87 minutes),
/// so the 40 minutes left hold it and the publish.
pub(super) const LAST_BUCKET_START_MINUTES: i64 = UNIT_TIME_LIMIT_MINUTES - LARGEST_BUCKET_MINUTES;
/// What the deadline leaves for the lane that starts last (see above). The lanes' measured
/// `run_budget` was the slowest Spark step (root ADR-0391); a lane's release is now one `DuckDB`
/// commit (root ADR-0599), and no run reads a per-lane step any more.
const LARGEST_BUCKET_MINUTES: i64 = 40;

/// What the run found, and what it reports on its last line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Decision {
    /// The table already reflects this release (or a newer one): nothing to do.
    Unchanged(&'static str),
    /// The table lacks the release: export it on the task's own disk, then load it.
    ExportAndLoad,
}

/// `ExecStopPost`: remove any container of this invocation's Compose project a killed run left
/// (nothing else). A lane starts none since its load left Spark (root ADR-0599); the cleanup stays
/// the unit's guarantee, not the lane's.
pub(super) fn stop() -> anyhow::Result<()> {
    invocation_cleanup::run(Job::SilverRefresh)
}

/// The instance that runs every HUB family lane in one run (root ADR-0551 §2): one job holds its
/// pool slot once for the family, not once per lane.
pub(super) const FAMILY_INSTANCE: &str = "hub-lane-family";

/// The bytes this process's commits wrote to the lakehouse bucket, by table: the data files of each
/// release's changes (`ReleaseAppend::staged_bytes`). Every other byte of a run stays on the task's
/// disk (the staged Bronze, the export's handoff, the `DuckDB` stage); Iceberg's manifests and
/// metadata, kilobytes a commit, are not counted. Reported on each table's materialization as
/// `r2_bytes_written` (coordinator 2026-12-10, W121g).
static R2_BYTES_WRITTEN: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

pub(super) async fn run() -> anyhow::Result<()> {
    let mut lookup = |name: &str| settings::one(name).ok().flatten();
    let instance = super::required_lookup(&mut lookup, LANE_ENV)?;
    let plan = super::optional_bool_lookup(&mut lookup, PLAN_ENV)?.unwrap_or(false);
    let started = chrono::Utc::now();
    if instance == FAMILY_INSTANCE {
        return run_family(&mut lookup, plan, started).await;
    }
    let lane = Lane::parse(&instance)?;
    let line = run_lane(lane, &mut lookup, plan).await?.0;
    finish(&line, plan, None, &[lane.table()]);
    Ok(())
}

/// Prints the run's line. A run's outcome (not a plan's) is also the job's, reported as every lane reports it
/// (`pipes::outcome`): the host's `foundation-job-outcome` line, and under a Dagster Pipes session the lane's done check
/// and its tables' materializations (root ADR-0635, W101d).
/// `tables`, when given, are the tables the run finished: a family run that stopped at its time limit names only the
/// members it ran, so Dagster materializes those and asks for the others again (definitions.py, W121g).
/// Each of `measured`'s materializations carries the bytes the run wrote to that table (`R2_BYTES_WRITTEN`, 0 for a
/// table it did not write), the summary their sum.
fn finish(line: &str, plan: bool, tables: Option<&[String]>, measured: &[String]) {
    if plan {
        println!("{}", as_plan(line));
        return;
    }
    println!("{line}");
    let word = if line.contains(" outcome=changed ") {
        "changed"
    } else {
        "unchanged"
    };
    let written = R2_BYTES_WRITTEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let bytes = |table: &String| written.get(table).copied().unwrap_or(0);
    let total: u64 = measured.iter().map(bytes).sum();
    println!("silver-refresh r2_bytes_written={total}");
    let summary = match tables {
        Some(tables) => {
            serde_json::json!({ "line": line, "tables": tables, "r2_bytes_written": total })
        }
        None => serde_json::json!({ "line": line, "r2_bytes_written": total }),
    };
    let per_table = measured
        .iter()
        .map(|table| {
            (
                foundation_publisher_core::pipes::asset_key(table),
                serde_json::Map::from_iter([(
                    "r2_bytes_written".to_owned(),
                    serde_json::json!(bytes(table)),
                )]),
            )
        })
        .collect();
    foundation_publisher_core::pipes::outcome_measured(word, Some(&summary), &per_table);
}

/// The family lanes of `selected` (comma-separated tables), all of them when nothing is selected.
fn selected_members(lanes: Vec<Lane>, selected: Option<&str>) -> Vec<Lane> {
    let Some(selected) = selected.filter(|text| !text.trim().is_empty()) else {
        return lanes;
    };
    let tables: std::collections::BTreeSet<&str> = selected.split(',').map(str::trim).collect();
    lanes
        .into_iter()
        .filter(|lane| tables.contains(lane.table().as_str()))
        .collect()
}

/// Every family lane in name order, each read from its own ledger and table record: one whose
/// release the table holds ends in seconds; the first that would start too late into the run ends
/// it, and the next run starts there. The run's line is `changed` when any lane changed.
async fn run_family(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    plan: bool,
    started: chrono::DateTime<chrono::Utc>,
) -> anyhow::Result<()> {
    let lanes = selected_members(
        Lane::all()
            .into_iter()
            .filter(|lane| matches!(lane, Lane::Family(_)))
            .collect::<Vec<_>>(),
        lookup(SELECTED_TABLES_ENV).as_deref(),
    );
    ensure!(!lanes.is_empty(), "the HUB lane family has no lanes");
    let mut changed = Vec::new();
    let mut finished = Vec::new();
    let mut resumes = None;
    for lane in lanes {
        // A lane that would start too late to end inside the unit waits for the next run: a
        // release is one commit, so a lane killed half way would have done nothing.
        if !plan
            && chrono::Utc::now() >= started + chrono::Duration::minutes(LAST_BUCKET_START_MINUTES)
        {
            resumes = Some(lane.id());
            break;
        }
        let (line, decision) = run_lane(lane, lookup, plan).await?;
        // A lane's line is not the run's: the script reads the last `silver-refresh-outcome`.
        println!(
            "{}",
            family_lane_line(&if plan { as_plan(&line) } else { line })
        );
        match decision {
            Decision::Unchanged(_) => {}
            Decision::ExportAndLoad => changed.push(lane.id()),
        }
        finished.push(lane.table());
    }
    let outcome = if changed.is_empty() {
        "unchanged"
    } else {
        "changed"
    };
    let line = format!(
        "silver-refresh-outcome lane={FAMILY_INSTANCE} outcome={outcome} reason=family changed_lanes={} resumes={}",
        if changed.is_empty() { "-".to_owned() } else { changed.join(",") },
        resumes.unwrap_or("-")
    );
    finish(&line, plan, Some(&finished), &finished);
    Ok(())
}

/// A family lane's own outcome, renamed so only the family's line is the run's outcome.
pub(super) fn family_lane_line(line: &str) -> String {
    line.replacen("silver-refresh-outcome ", "silver-refresh-lane ", 1)
        .replacen("silver-refresh-plan ", "silver-refresh-lane-plan ", 1)
}

/// One lane's refresh: its outcome line and its decision.
async fn run_lane(
    lane: Lane,
    lookup: &mut impl FnMut(&str) -> Option<String>,
    plan: bool,
) -> anyhow::Result<(String, Decision)> {
    let contract = lane.contract()?;
    let runtime = runtime(lane, lookup)?;
    // One step at a time: the ledger read, then nothing else (root ADR-0630 §5).
    let pool = foundation_publisher_core::ledger_pool::connect(&super::required_lookup(
        lookup,
        "DATABASE_URL",
    )?)
    .await
    .context("cannot connect to the Bronze ledger")?;
    if let Some(rule) = &contract.land {
        let measured = land::read_measured(&pool, &rule.source).await;
        pool.close().await;
        return refresh_land(&contract, rule, &measured?, &runtime, plan).await;
    }
    let ledger = release::read_ledger(&pool, &contract.roles).await;
    pool.close().await;
    let ledger = ledger?;
    if contract.releases_each_object {
        return refresh_each_object(&contract, &ledger, &runtime, plan).await;
    }
    // Every complete release, oldest first: each newer than the newest the table holds loads, one commit each, so a
    // rebuilt table replays the ledger's history; an older one decides `newer_release_loaded` and reads nothing.
    let releases = release::select_all(&contract.roles, &ledger)?;
    if let Some(newest) = releases.last() {
        for month in &newest.skipped_incomplete {
            println!(
                "silver-refresh lane={} skipped_incomplete_release={}",
                lane.id(),
                crate::hub_provider_release::ProviderMonth::containing(*month).vintage()
            );
        }
    }
    let catalog = lakehouse_catalog().await?;
    // The run's line: the newest release it loaded, else the newest release.
    let (mut loaded, mut held) = (None, None);
    for release in &releases {
        // Read again after each load: the release just committed is the newest the table holds.
        let ingested = catalog
            .load_ingested_batch_objects(&contract.table)
            .await?
            .unwrap_or_default();
        // Older than the newest the table holds: never loaded; the newest release always decides, so the run says
        // why it loads nothing.
        let newest_held = ingested
            .iter()
            .filter_map(|record| recorded_month(lane, record))
            .max();
        let last = std::ptr::eq(release, releases.last().unwrap_or(release));
        if !last && newest_held.is_some_and(|newest| release.vintage() < newest) {
            continue;
        }
        let (decision, identity, rows) =
            refresh_release(&contract, release, &runtime, &catalog, &ingested, plan).await?;
        let line = outcome_line(lane, &release.vintage(), &decision, &identity, rows);
        let loads = !matches!(decision, Decision::Unchanged(_));
        if loads && plan {
            // A plan names the first release a run would load.
            return Ok((line, decision));
        }
        if loads {
            println!("{line}");
            loaded = Some((line, decision));
        } else {
            held = Some((line, decision));
        }
    }
    loaded
        .or(held)
        .context("the ledger holds no complete release")
}

/// The run's catalog (`CatalogSettings`: on Lakekeeper, the lane's client).
async fn lakehouse_catalog() -> anyhow::Result<IcebergRestCatalog> {
    foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()
        .context("the Silver refresh reads the lakehouse catalog")?
        .rest_catalog()
        .await
        .context("cannot build the Iceberg catalog client")
}

/// A land lane's run after its ledger read: the release, the table's record, and the load.
async fn refresh_land(
    contract: &LaneContract,
    rule: &land::LandRule,
    measured: &[land::MeasuredObject],
    runtime: &Runtime,
    plan: bool,
) -> anyhow::Result<(String, Decision)> {
    let lane = contract.lane.id();
    let export = crate::land_use_silver_export::export_command(&contract.export)
        .context("a land lane runs a land export")?;
    let candidates = land::candidates(rule, measured, |name| export.converts_member(name))?;
    for refused in &candidates.refused {
        println!("silver-refresh lane={lane} refused_object={refused}");
    }
    let catalog = lakehouse_catalog().await?;
    let sido = match rule.completeness {
        land::Completeness::Sido => Some(land::read_sido_calendar(&catalog).await?),
        land::Completeness::National | land::Completeness::Listed => None,
    };
    let release = land::select(rule, &candidates.found, sido.as_ref())?;
    for skipped in &release.skipped_incomplete {
        println!("silver-refresh lane={lane} skipped_incomplete_release={skipped}");
    }
    for (region, object) in &release.objects {
        println!(
            "silver-refresh lane={lane} release={} region={region} object={}",
            release.vintage, object.object_key
        );
    }
    let identity = release.source_snapshot_id(rule)?;
    let ingested = catalog
        .load_ingested_batch_objects(&contract.table)
        .await?
        .unwrap_or_default();
    let mut decision = land::decide(&release, &candidates.found, &ingested);
    let rows = if decision == Decision::ExportAndLoad && !plan {
        let (rows, state) = land::load(contract, rule, &release, runtime, &catalog).await?;
        decision = state;
        Some(rows)
    } else {
        None
    };
    let line = outcome_line(contract.lane, &release.vintage, &decision, &identity, rows);
    Ok((line, decision))
}

/// A plan stages, exports and writes nothing, so its line must not read as a run's outcome.
pub(super) fn as_plan(outcome: &str) -> String {
    outcome
        .replacen("silver-refresh-outcome ", "silver-refresh-plan ", 1)
        .replacen(" outcome=changed ", " outcome=would_change ", 1)
}

fn runtime(lane: Lane, lookup: &mut impl FnMut(&str) -> Option<String>) -> anyhow::Result<Runtime> {
    let absolute = |raw: String, name: &str| {
        let path = std::path::PathBuf::from(raw);
        ensure!(path.is_absolute(), "{name} must be an absolute path");
        Ok(path)
    };
    let state_root = absolute(
        super::required_lookup(lookup, STATE_ROOT_ENV)?,
        STATE_ROOT_ENV,
    )?;
    if let Some(release_root) = lookup(RELEASE_ROOT_ENV) {
        ensure!(
            !state_root.starts_with(absolute(release_root, "the release root")?),
            "the Silver refresh state must live outside the immutable release"
        );
    }
    Ok(Runtime {
        lane_root: state_root.join(lane.id()),
        publisher: std::env::current_exe().context("cannot locate the running publisher")?,
    })
}

/// The one line a run ends with, for the job log and whatever reads it next (ADR-0169 §4).
pub(super) fn outcome_line(
    lane: Lane,
    release: &str,
    decision: &Decision,
    identity: &str,
    rows: Option<u64>,
) -> String {
    let (outcome, reason) = match decision {
        Decision::Unchanged(reason) => ("unchanged", *reason),
        Decision::ExportAndLoad => ("changed", "exported_and_loaded"),
    };
    format!(
        "silver-refresh-outcome lane={} outcome={outcome} reason={reason} release={release} identity={identity} rows={}",
        lane.id(),
        rows.map_or_else(|| "0".to_owned(), |rows| rows.to_string())
    )
}

/// The provider month of a record a load of `lane` wrote: its run identity, or a part key of the R2
/// handoff the part lanes wrote before their handoff moved to the task's disk
/// (`release::legacy_part_month`).
pub(super) fn recorded_month(lane: Lane, record: &str) -> Option<String> {
    release::run_identity_month(lane.id(), record).or_else(|| release::legacy_part_month(record))
}

/// A release is in the table when the table records its run identity, or the R2 parts a load of it
/// recorded before the handoff moved to the task's disk; a newer release recorded holds it too,
/// except in a lane whose objects are releases (root ADR-0396: a later ledger month may publish an
/// earlier usage month again).
pub(super) fn decide(
    contract: &LaneContract,
    release: &Release,
    ingested: &BTreeSet<String>,
) -> Decision {
    if ingested.contains(&release.run_identity(contract.lane.id()))
        || release.loaded_as_parts(ingested)
    {
        return Decision::Unchanged("already_loaded");
    }
    let vintage = release.vintage();
    if !contract.releases_each_object
        && ingested
            .iter()
            .filter_map(|record| recorded_month(contract.lane, record))
            .any(|month| month > vintage)
    {
        return Decision::Unchanged("newer_release_loaded");
    }
    Decision::ExportAndLoad
}

/// One release the table lacks: its Bronze staged where the export reads it from disk, the export
/// run into the task's work directory, and its handoff appended from there in one commit (root
/// ADR-0599). Nothing of the handoff is written anywhere else (W121g).
async fn refresh_release(
    contract: &LaneContract,
    release: &Release,
    runtime: &Runtime,
    catalog: &IcebergRestCatalog,
    ingested: &BTreeSet<String>,
    plan: bool,
) -> anyhow::Result<(Decision, String, Option<u64>)> {
    let identity = release.run_identity(contract.lane.id());
    let decision = decide(contract, release, ingested);
    if decision != Decision::ExportAndLoad || plan {
        return Ok((decision, identity, None));
    }
    println!(
        "silver-refresh lane={} release={} identity={identity}: exporting",
        contract.lane.id(),
        release.vintage()
    );
    runtime.reset_work()?;
    let work = runtime.work();
    // A HUB part export streams its ZIP from R2; the register exports read theirs from disk (the
    // unit areas twice, root ADR-0331).
    if !matches!(contract.kind, ExportKind::HubParts { .. }) {
        execute::stage(release, &work).await?;
    }
    let environment = execute::export_environment(contract, release, &identity, &work)?;
    execute::export(runtime, contract, &environment)?;
    let (handoffs, expected_rows) = execute::handoffs(contract, release, &identity, &work)?;
    let objects = vec![identity.clone()];
    let rows = append_on_duckdb(
        contract,
        runtime,
        catalog,
        &duckdb_release::Release {
            identity: &identity,
            objects: &objects,
            handoffs: &handoffs,
            expected_rows,
        },
        &identity,
        Vec::new(),
    )
    .await?;
    runtime.reset_work()?;
    Ok((decision, identity, Some(rows)))
}

/// A lane whose objects are releases (root ADR-0396): one run loads the first object, oldest first,
/// the table does not record, and reports it. That one release is the run's cap: a month is 1.46M
/// rows. Every object already loaded: `unchanged`.
async fn refresh_each_object(
    contract: &LaneContract,
    ledger: &[release::LedgerObject],
    runtime: &Runtime,
    plan: bool,
) -> anyhow::Result<(String, Decision)> {
    let releases = release::select_each(&contract.roles, ledger)?;
    let catalog = lakehouse_catalog().await?;
    let ingested = catalog
        .load_ingested_batch_objects(&contract.table)
        .await?
        .unwrap_or_default();
    let mut last = None;
    for release in &releases {
        let (decision, identity, rows) =
            refresh_release(contract, release, runtime, &catalog, &ingested, plan).await?;
        let line = outcome_line(
            contract.lane,
            &release.vintage(),
            &decision,
            &identity,
            rows,
        );
        if decision != Decision::Unchanged("already_loaded") {
            return Ok((line, decision));
        }
        last = Some((line, decision));
    }
    last.context("a lane whose objects are releases has at least one")
}

/// What the DuckDB append of a release did, kept as the run's evidence (root ADR-0599).
const DUCKDB_SUMMARY: &str = "silver-release-append.json";

/// Appends `release` on DuckDB (root ADR-0599): no load branch and no Spark, the handoffs read
/// from the task's disk, the release compared from a local copy, its changes one commit. Prints and
/// keeps the summary with `evidence`, and drops the branches a Spark run of the release left
/// (`main` moved past them). Returns the release's row count.
async fn append_on_duckdb(
    contract: &LaneContract,
    runtime: &Runtime,
    catalog: &IcebergRestCatalog,
    release: &duckdb_release::Release<'_>,
    evidence_name: &str,
    mut evidence: Vec<String>,
) -> anyhow::Result<u64> {
    let appended = duckdb_release::append_release(contract, catalog, release).await?;
    *R2_BYTES_WRITTEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(contract.table.clone())
        .or_default() += appended.staged_bytes;
    let summary = serde_json::to_string(&appended)?;
    println!(
        "silver-refresh {}: silver-release-append {summary}",
        contract.table
    );
    std::fs::write(runtime.work().join(DUCKDB_SUMMARY), &summary)
        .with_context(|| format!("cannot write {DUCKDB_SUMMARY}"))?;
    evidence.push(DUCKDB_SUMMARY.to_owned());
    execute::keep_files(runtime, evidence_name, &evidence)?;
    for branch in [
        execute::load_branch(release.identity),
        execute::changes_branch(release.identity),
    ] {
        if catalog
            .remove_stale_branch(&contract.table, &branch)
            .await?
        {
            println!("silver-refresh {}: dropped branch {branch}", contract.table);
        }
    }
    confirm_recorded(catalog, &contract.table, release.objects).await?;
    Ok(appended.release_rows)
}

async fn confirm_recorded(
    catalog: &IcebergRestCatalog,
    table: &str,
    identities: &[String],
) -> anyhow::Result<()> {
    let recorded = catalog
        .load_ingested_batch_objects(table)
        .await?
        .context("the Silver table is missing after its load")?;
    let missing: Vec<&String> = identities
        .iter()
        .filter(|identity| !recorded.contains(*identity))
        .collect();
    ensure!(
        missing.is_empty(),
        "the load finished but {table} records no {missing:?}"
    );
    Ok(())
}
