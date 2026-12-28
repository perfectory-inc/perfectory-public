//! A Silver lane that refreshes itself from the newest complete release in the Bronze
//! ledger, in the shape of the FLOOR cycle.
//!
//! One run of the lane's AWS lane (`run-silver-refresh`, the lane in `LANE`):
//!
//! 1. reads the ledger (`catalog.bronze_object`) and takes every provider month in which every
//!    source of the lane has an object, oldest first (`release::select_all`);
//! 2. asks the Silver table's own snapshot summaries, for each, whether that release is already in
//!    it — the `foundation.ingest-batch-objects` record `append_batch_once` commits with the rows. If
//!    it is, or a newer release of the lane is, that release is `unchanged` and nothing is read;
//! 3. otherwise stages the release's Bronze (verified against the ledger's bytes), runs the lane's
//!    export, and appends the release in one commit with the publisher's `DuckDB`
//!    (`duckdb_release`), recording it: `changed`. So a rebuilt (empty) table replays
//!    every release the ledger holds, oldest first, and a held one takes the months after its newest
//!    (append-only for all data, coordinator 2026-12-04, W121g).
//!
//! The last line of every successful run is `silver-refresh-outcome lane=… outcome=changed|unchanged
//! …`. The lane's runner values are its contract's (`lane.rs`); this file holds none.
//!
//! The VWorld land lanes (step 3) differ only in step 1 and in what one release is: a vintage
//! whose objects, read by their ZIP member names, cover the contract's regions (`land.rs`); every
//! complete one loads oldest first as the hub lanes' months do. Steps 2 and 3 are the same: the
//! table's own record, the lane's existing export, the same load.
use foundation_publisher_core::code_change;
use foundation_shared_kernel::settings;
use std::collections::BTreeSet;

use anyhow::{ensure, Context};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde::Deserialize;

use crate::row_account_count::unkept_of_summary;

pub(in crate::remote_lakehouse_job) mod duckdb_release;
mod execute;
mod land;
#[cfg(test)]
mod land_tests;
mod lane;
mod release;
#[cfg(test)]
mod tests;

use execute::Runtime;
use lane::{ExportKind, Lane, LaneContract};
use release::{LedgerObject, Release};

/// The publisher command every lane's contract names as its export. The executable owns the
/// command parser, so it checks that each one is a command the release can start.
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
/// Decide, report, and do nothing else.
const PLAN_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_PLAN";
/// A land lane's step ([`LandStep`]): `editions`, `export` or `commit` (orchestration/foundation_dagster/edition_lane.py).
const STEP_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_STEP";
/// The edition an export step exports: its Dagster partition.
const EDITION_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_EDITION";
/// The editions a commit step may commit: `{edition: rows or null}`, each exported partition's materialization.
const EXPORTED_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_EXPORTED";
/// The tables Dagster selected for this run (comma-separated), set when it asks for some of a lane's tables:
/// the family runs only the members that write them (orchestration/foundation_dagster/definitions.py, W121g).
const SELECTED_TABLES_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_SELECTED_TABLES";
/// The editions older than the ones the tables hold that a person named for this run (comma-separated), to be set
/// under them (`release_compare_stage::past`; prod-check launch-run `past_editions`). A run by its automation names
/// none, so what an older edition costs is spent only when someone asks for it.
const PAST_EDITIONS_ENV: &str = "FOUNDATION_PLATFORM_SILVER_REFRESH_PAST_EDITIONS";
/// A run's time limit: the compare buckets' deadline counts against it. The host unit that held it
/// as its `TimeoutStartSec` left with the host (W136, 2026-12-15); the AWS lane runs under it.
pub(super) const UNIT_TIME_LIMIT_MINUTES: i64 = 150;
/// No compare bucket starts later than this into a run. The largest bucket of the
/// largest compared table, 시도 41 of `silver.land_use_plan` (46,842,275 of 247,584,668 rows,
/// measured 2026-10-28), is about 31 minutes at the 2026-10-21 rate (131,664,668 rows in 87 minutes),
/// so the 40 minutes left hold it and the publish.
pub(super) const LAST_BUCKET_START_MINUTES: i64 = UNIT_TIME_LIMIT_MINUTES - LARGEST_BUCKET_MINUTES;
/// What the deadline leaves for the lane that starts last (see above). The lanes' measured
/// `run_budget` was the slowest Spark step; a lane's release is now one `DuckDB`
/// commit, and no run reads a per-lane step any more.
const LARGEST_BUCKET_MINUTES: i64 = 40;

/// What the run found, and what it reports on its last line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Decision {
    /// The table already reflects this release (or a newer one): nothing to do.
    Unchanged(&'static str),
    /// The release has no handoff yet: export it, then load it.
    ExportAndLoad,
    /// The release is older than ones the table holds, never loaded and named for this run: set under them.
    SetUnder,
    /// A part lane's complete handoff exists in R2 and some of its parts are not in the table.
    LoadOnly,
}

/// The instance that runs every HUB family lane in one run: one job holds its
/// pool slot once for the family, not once per lane.
pub(super) const FAMILY_INSTANCE: &str = "hub-lane-family";

pub(super) async fn run() -> anyhow::Result<()> {
    let mut lookup = |name: &str| settings::one(name).ok().flatten();
    let instance = super::required_lookup(&mut lookup, LANE_ENV)?;
    let plan = super::optional_bool_lookup(&mut lookup, PLAN_ENV)?.unwrap_or(false);
    let started = chrono::Utc::now();
    if instance == FAMILY_INSTANCE {
        return run_family(&mut lookup, plan, started).await;
    }
    let lane = Lane::parse(&instance)?;
    if lane.contract()?.land.is_some() {
        return run_land(lane, &mut lookup, plan).await;
    }
    let line = run_lane(lane, &mut lookup, plan).await?.0;
    finish(&line, plan, serde_json::json!({ "line": line }))
}

/// Prints the run's line. A run's outcome (not a plan's) is also the job's, reported as every lane reports it
/// (`pipes::outcome`): the host's `foundation-job-outcome` line, and under a Dagster Pipes session the lane's done check
/// and its tables' materializations.
/// `summary` holds the line and what else the run reports: a family run's `tables`, the tables it finished (a run that
/// stopped at its time limit names only the members it ran, so Dagster materializes those and asks for the others
/// again, definitions.py, W121g); a land step's editions, export or commits (edition_lane.py). A run whose newest
/// release the table holds under its code version already says so (`code_change::settled`).
fn finish(line: &str, plan: bool, mut summary: serde_json::Value) -> anyhow::Result<()> {
    if plan {
        println!("{}", as_plan(line));
        return Ok(());
    }
    println!("{line}");
    let word = if line.contains(" outcome=changed ") {
        "changed"
    } else {
        "unchanged"
    };
    if line.contains(" reason=already_loaded ") {
        summary = code_change::settled(summary, code_change::rebuild()?.as_deref());
    }
    foundation_publisher_core::pipes::outcome(word, Some(&summary));
    Ok(())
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
    let mut settled = true;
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
            Decision::Unchanged(reason) => settled &= reason == "already_loaded",
            Decision::ExportAndLoad | Decision::LoadOnly | Decision::SetUnder => {
                changed.push(lane.id())
            }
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
    finish(
        &line,
        plan,
        code_change::settled(
            serde_json::json!({ "line": line, "tables": finished }),
            code_change::rebuild()?.filter(|_| settled).as_deref(),
        ),
    )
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
    let contract = lane.contract()?.under(&code_version()?);
    let runtime = runtime(lane, lookup)?;
    // One step at a time: the ledger read, then nothing else.
    let pool = foundation_publisher_core::ledger_pool::connect(&super::required_lookup(
        lookup,
        "DATABASE_URL",
    )?)
    .await
    .context("cannot connect to the Bronze ledger")?;
    ensure!(
        contract.land.is_none(),
        "a land lane runs by its editions (run_land), never in a family"
    );
    let ledger = release::read_ledger(&pool, &contract.roles).await;
    pool.close().await;
    let ledger = ledger?;
    let named = past_editions(lookup);
    if contract.releases_each_object {
        if !named.is_empty() {
            println!(
                "silver-refresh lane={}: its objects are releases of their own; {named:?} not read",
                lane.id()
            );
        }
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
    let known: BTreeSet<String> = releases.iter().map(Release::vintage).collect();
    ensure!(
        named.is_subset(&known),
        "lane {}: {PAST_EDITIONS_ENV} names {named:?}, and the ledger's complete releases are {known:?}",
        lane.id()
    );
    let catalog = lakehouse_catalog().await?;
    // The run's line: the newest release it loaded, else the newest release.
    let (mut loaded, mut held) = (None, None);
    for release in &releases {
        // Read again after each load: the release just committed is the newest the table holds.
        let ingested = catalog
            .load_ingested_batch_objects(contract.table)
            .await?
            .unwrap_or_default();
        let editions = catalog
            .load_recorded_editions(contract.table)
            .await?
            .unwrap_or_default();
        // Older than the newest the table holds: never loaded, and nothing of it is read (a part lane's manifest);
        // the newest release always decides, so the run says why it loads nothing.
        let held_months = held_months(
            lane.id(),
            contract.handoff_prefix.as_deref(),
            &ingested,
            &editions,
        );
        let last = std::ptr::eq(release, releases.last().unwrap_or(release));
        let vintage = release.vintage();
        let older = decide_older(&vintage, &held_months, &named);
        let past = older == Some(Decision::SetUnder);
        if !last && older.is_some() && !past {
            continue;
        }
        // The decisions below see only run and part identities, not the recorded editions.
        let (decision, identity, rows) = if let Some(decision) = older.filter(|_| !past) {
            (decision, release.run_identity(lane.id()), None)
        } else if contract.kind.loads_as_one_run() {
            refresh_run(
                &contract, release, &runtime, &catalog, &ingested, past, plan,
            )
            .await?
        } else {
            refresh_parts(
                &contract, release, &runtime, &catalog, &ingested, past, plan,
            )
            .await?
        };
        let line = outcome_line(lane, &vintage, &decision, &identity, rows);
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

/// What becomes of a release older than one the table holds (`held`), `None` for one that is not: set under the ones held
/// when the run names it and it was never loaded, under any code version, for only the newest is loaded again under new
/// code.
pub(super) fn decide_older(
    vintage: &str,
    held: &BTreeSet<String>,
    named: &BTreeSet<String>,
) -> Option<Decision> {
    held.last().filter(|newest| vintage < newest.as_str())?;
    Some(if named.contains(vintage) && !held.contains(vintage) {
        Decision::SetUnder
    } else {
        Decision::Unchanged("newer_release_loaded")
    })
}

/// The editions [`PAST_EDITIONS_ENV`] names.
fn past_editions(lookup: &mut impl FnMut(&str) -> Option<String>) -> BTreeSet<String> {
    lookup(PAST_EDITIONS_ENV)
        .iter()
        .flat_map(|named| named.split(','))
        .map(|edition| edition.trim().to_owned())
        .filter(|edition| !edition.is_empty())
        .collect()
}

/// The run's catalog (`CatalogSettings`: on Lakekeeper, the lane's client).
async fn lakehouse_catalog() -> anyhow::Result<IcebergRestCatalog> {
    foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()
        .context("the Silver refresh reads the lakehouse catalog")?
        .rest_catalog()
        .await
        .context("cannot build the Iceberg catalog client")
}

/// What a land lane's run does, which Dagster names (orchestration/foundation_dagster/edition_lane.py): list
/// the editions the table lacks, export one of them, or commit the exported ones in order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum LandStep {
    /// The complete releases the table lacks, oldest first: Dagster's dynamic partitions of the lane's exports.
    Editions,
    /// One edition's exports to the work store (one partition, one task).
    Export(String),
    /// Every release the table lacks, oldest first, each whose export Dagster recorded (with the rows it converted,
    /// when it converted every region); the first without one ends the run, so no edition commits before an older one.
    Commit(std::collections::BTreeMap<String, Exported>),
}

/// What Dagster recorded of an edition's export (`edition_lane.exported`): the rows it converted (none: its handoffs
/// were in the work store already) and the rows its regions read and rejected, by reason.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
pub(super) struct Exported {
    pub rows: Option<u64>,
    #[serde(default)]
    pub rejected_row_reasons: std::collections::BTreeMap<String, u64>,
}

impl Exported {
    fn unkept(
        &self,
    ) -> anyhow::Result<Vec<foundation_publisher_core::lakehouse_data_commit::Unkept>> {
        unkept_of_summary(&serde_json::json!({
            "rejected_row_reasons": self.rejected_row_reasons,
            "rejected_row_count": self.rejected_row_reasons.values().sum::<u64>(),
        }))
    }
}

/// The step of a land lane's run: `<prefix>_STEP`, an export's `<prefix>_EDITION`, a commit's `<prefix>_EXPORTED`
/// (`{edition: {rows, rejected_row_reasons}}`).
pub(super) fn land_step(
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> anyhow::Result<LandStep> {
    Ok(match lookup(STEP_ENV).as_deref() {
        Some("editions") => LandStep::Editions,
        Some("export") => LandStep::Export(super::required_lookup(lookup, EDITION_ENV)?),
        Some("commit") => LandStep::Commit(
            serde_json::from_str(&super::required_lookup(lookup, EXPORTED_ENV)?).with_context(
                || format!("{EXPORTED_ENV} is not {{edition: {{rows, rejected_row_reasons}}}}"),
            )?,
        ),
        other => anyhow::bail!(
            "a land lane runs the step Dagster names (editions, export or commit), not {other:?}"
        ),
    })
}

/// A land lane's run: its ledger read, then the step Dagster named ([`LandStep`]).
async fn run_land(
    lane: Lane,
    lookup: &mut impl FnMut(&str) -> Option<String>,
    plan: bool,
) -> anyhow::Result<()> {
    let contract = lane.contract()?.under(&code_version()?);
    let rule = contract
        .land
        .as_ref()
        .context("a land lane states its land rule")?;
    let runtime = runtime(lane, lookup)?;
    let step = land_step(lookup)?;
    let named = past_editions(lookup);
    let pool = foundation_publisher_core::ledger_pool::connect(&super::required_lookup(
        lookup,
        "DATABASE_URL",
    )?)
    .await
    .context("cannot connect to the Bronze ledger")?;
    let measured = land::read_measured(&pool, &rule.source).await;
    let changes = match &rule.changes_source {
        Some(source) => land::read_measured(&pool, source).await,
        None => Ok(Vec::new()),
    };
    pool.close().await;
    let changes = land::change_files(rule, &contract.export, changes?)?;
    let (line, summary) = refresh_land(
        &contract, rule, &measured?, &changes, &runtime, plan, &step, &named,
    )
    .await?;
    finish(&line, plan, summary)
}

/// A land lane's step after its ledger read: its line and its summary. `named` are the older editions it may set under
/// the ones held.
#[allow(clippy::too_many_arguments)]
async fn refresh_land(
    contract: &LaneContract,
    rule: &land::LandRule,
    measured: &[land::MeasuredObject],
    changes: &[LedgerObject],
    runtime: &Runtime,
    plan: bool,
    step: &LandStep,
    named: &BTreeSet<String>,
) -> anyhow::Result<(String, serde_json::Value)> {
    let lane = contract.lane.id();
    let export = crate::land_use_silver_export::export_command(&contract.export)
        .context("a land lane runs a land export")?;
    let candidates = land::candidates(rule, measured, |name| export.converts_member(name))?;
    for refused in &candidates.refused {
        println!("silver-refresh lane={lane} refused_object={refused}");
    }
    let catalog = lakehouse_catalog().await?;
    let sido = if rule.completeness == land::Completeness::Sido || rule.reads_every_member {
        Some(land::read_sido_calendar(&catalog).await?)
    } else {
        None
    };
    // Every complete release, oldest first, as the hub lanes' (`run_lane`): each newer than the newest the table holds
    // loads, one commit each, so a rebuilt table replays the ledger's history; an older one decides
    // `newer_release_loaded` and reads nothing.
    // The 시도 inside a national object are told by its export, not by which objects there are.
    let regions = sido.as_ref().filter(|_| !rule.reads_every_member);
    let mut releases = land::select_all(rule, &candidates.found, regions)?;
    ensure!(
        named
            .iter()
            .all(|named| releases.iter().any(|release| release.vintage == *named)),
        "lane {lane}: {PAST_EDITIONS_ENV} names {named:?}, and the ledger holds no complete release of some of them"
    );
    if let Some(newest) = releases.last() {
        for skipped in &newest.skipped_incomplete {
            println!("silver-refresh lane={lane} skipped_incomplete_release={skipped}");
        }
        if !changes.is_empty() {
            let ingested = catalog
                .load_ingested_batch_objects(contract.table)
                .await?
                .unwrap_or_default();
            let owed = land::change_releases(
                &newest.vintage,
                changes,
                &ingested,
                runtime.rebuild.as_deref(),
                export.keeps_ended,
            )?;
            releases.extend(changes_of_step(owed, step));
        }
    }
    match step {
        LandStep::Editions => {
            let ingested = catalog
                .load_ingested_batch_objects(contract.table)
                .await?
                .unwrap_or_default();
            let editions: Vec<&str> = releases
                .iter()
                .filter(|release| {
                    !matches!(
                        land::decide_named(
                            release,
                            &candidates.found,
                            &ingested,
                            runtime.rebuild.as_deref(),
                            contract.compare_release_scope.is_some(),
                            named,
                        ),
                        Decision::Unchanged(_)
                    )
                })
                .map(|release| release.vintage.as_str())
                .collect();
            if editions.is_empty() && !plan {
                // Nothing to commit: the table's current table still follows its head.
                if let Some(table) =
                    lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
                        &contract.table,
                    )
                    .filter(|table| table.current_table().is_some())
                {
                    foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter::from_env()
                        .await?
                        .follow_current_of(table)
                        .await?;
                }
            }
            let line = editions_line(contract.lane, &editions);
            Ok((
                line.clone(),
                serde_json::json!({ "line": line, "editions": editions }),
            ))
        }
        LandStep::Export(edition) => {
            let release = releases
                .iter()
                .find(|release| &release.vintage == edition)
                .with_context(|| {
                    format!("lane {lane}: the ledger holds no complete release {edition}")
                })?;
            log_release(lane, release);
            let identity = release.source_snapshot_id(rule)?;
            let handoffs = land::export_edition(contract, rule, release, runtime, sido.as_ref())?;
            let rows: Option<u64> = handoffs.iter().map(|(_, rows, _)| *rows).sum();
            // What the regions read and rejected, by reason: Dagster keeps it on the export and gives it to the
            // commit with the rows (edition_lane.exported), for the release's row account.
            let mut unkept: std::collections::BTreeMap<String, u64> =
                std::collections::BTreeMap::new();
            for rows in handoffs.iter().flat_map(|(_, _, unkept)| unkept) {
                *unkept.entry(rows.reason.name().to_owned()).or_default() += rows.rows;
            }
            let line = format!(
                "silver-refresh-outcome lane={lane} outcome=changed reason=exported release={edition} identity={identity} rows={}",
                rows.map_or_else(|| "-".to_owned(), |rows| rows.to_string())
            );
            let keys: Vec<&str> = handoffs.iter().map(|(key, _, _)| key.as_str()).collect();
            Ok((
                line.clone(),
                serde_json::json!({
                    "line": line, "edition": edition, "rows": rows, "handoffs": keys,
                    "rejected_row_reasons": unkept,
                }),
            ))
        }
        LandStep::Commit(exported) => {
            commit_land(
                contract,
                rule,
                &candidates.found,
                &releases,
                exported,
                named,
                runtime,
                &catalog,
                plan,
            )
            .await
        }
    }
}

/// Of the releases the daily changes could be read as (`land::change_releases`), the step's one: every day listed, the
/// edition an export names, or the newest one exported, so a day that lands between the steps waits for the next run.
fn changes_of_step(owed: Vec<land::LandRelease>, step: &LandStep) -> Option<land::LandRelease> {
    let named = |release: &land::LandRelease| match step {
        LandStep::Editions => true,
        LandStep::Export(edition) => &release.vintage == edition,
        LandStep::Commit(exported) => exported.contains_key(&release.vintage),
    };
    let at = owed.iter().rposition(named);
    match step {
        LandStep::Commit(_) => at.or_else(|| owed.len().checked_sub(1)),
        LandStep::Editions | LandStep::Export(_) => at,
    }
    .and_then(|at| owed.into_iter().nth(at))
}

/// The editions step's line: `changed` when the table lacks an edition.
pub(super) fn editions_line(lane: Lane, editions: &[&str]) -> String {
    format!(
        "silver-refresh-outcome lane={} outcome={} reason=editions editions={}",
        lane.id(),
        if editions.is_empty() {
            "unchanged"
        } else {
            "changed"
        },
        if editions.is_empty() {
            "-".to_owned()
        } else {
            editions.join(",")
        }
    )
}

fn log_release(lane: &str, release: &land::LandRelease) {
    for region in &release.superseded {
        println!("silver-refresh lane={lane} superseded_by_a_later_filing={region}");
    }
    for (region, object) in &release.objects {
        println!(
            "silver-refresh lane={lane} release={} region={region} object={}",
            release.vintage, object.object_key
        );
    }
}

/// Commits, oldest first, every release the table lacks whose export Dagster recorded (`exported`); the first it
/// lacks without one ends the run (`waits_for_export`), so the editions commit in their order. A vintage whose daily
/// changes are exported too is committed with them laid on it: loaded again under new code it is older than the
/// changes the table holds, and alone it would leave their rows as the old code gave them. The run's line is the newest
/// release it loaded, else the newest it decided.
#[allow(clippy::too_many_arguments)]
async fn commit_land(
    contract: &LaneContract,
    rule: &land::LandRule,
    candidates: &[land::Candidate],
    releases: &[land::LandRelease],
    exported: &std::collections::BTreeMap<String, Exported>,
    named: &BTreeSet<String>,
    runtime: &Runtime,
    catalog: &IcebergRestCatalog,
    plan: bool,
) -> anyhow::Result<(String, serde_json::Value)> {
    let lane = contract.lane.id();
    let (mut loaded, mut held) = (None, None);
    let mut committed = Vec::new();
    let mut waits = None;
    for (at, release) in releases.iter().enumerate() {
        // Read again after each load: the release just committed is the newest the table holds.
        let ingested = catalog
            .load_ingested_batch_objects(contract.table)
            .await?
            .unwrap_or_default();
        let decision = land::decide_named(
            release,
            candidates,
            &ingested,
            runtime.rebuild.as_deref(),
            contract.compare_release_scope.is_some(),
            named,
        );
        let identity = release.source_snapshot_id(rule)?;
        if matches!(decision, Decision::Unchanged(_)) {
            held = Some(outcome_line(
                contract.lane,
                &release.vintage,
                &decision,
                &identity,
                None,
            ));
            continue;
        }
        let Some(export) = exported.get(&release.vintage) else {
            let line = format!(
                "silver-refresh-outcome lane={lane} outcome=unchanged reason=waits_for_export release={} identity={identity} rows=0",
                release.vintage
            );
            held = Some(line);
            waits = Some(release.vintage.clone());
            break;
        };
        if plan {
            // A plan names the first release a run would load.
            let line = outcome_line(contract.lane, &release.vintage, &decision, &identity, None);
            return Ok((line.clone(), serde_json::json!({ "line": line })));
        }
        log_release(lane, release);
        let laid = releases
            .get(at + 1)
            .filter(|next| release.changes.is_empty() && !next.changes.is_empty())
            .and_then(|next| Some((next, exported.get(&next.vintage)?)));
        let (release, base) = match laid {
            Some((changes, theirs)) => {
                log_release(lane, changes);
                ((changes, theirs), Some((release, export)))
            }
            None => ((release, export), None),
        };
        let past = decision == Decision::SetUnder;
        let rows = land::load(contract, rule, release, base, past, runtime, catalog).await?;
        let (release, _) = release;
        let identity = release.source_snapshot_id(rule)?;
        let line = outcome_line(
            contract.lane,
            &release.vintage,
            &decision,
            &identity,
            Some(rows),
        );
        println!("{line}");
        committed.extend(base.map(|(vintage, _)| vintage.vintage.clone()));
        committed.push(release.vintage.clone());
        loaded = Some(line);
    }
    // A run that loaded reports that, even when a later edition then waits for its export.
    let line = loaded
        .or(held)
        .context("the ledger holds no complete release")?;
    Ok((
        line.clone(),
        serde_json::json!({ "line": line, "committed": committed, "waits_for_export": waits }),
    ))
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
        rebuild: code_change::rebuild()?,
    })
}

/// The code version that runs, its lane's Dagster asset's (`collect_lane.environment` gives it to every step alike).
fn code_version() -> anyhow::Result<String> {
    Ok(settings::required(settings::names::CODE_VERSION)?)
}

/// Whether the table holds `key` for a run under `rebuild` (`code_change::owed`): loaded under that code version, or
/// under any when there is none.
pub(super) fn loaded(ingested: &BTreeSet<String>, key: &str, rebuild: Option<&str>) -> bool {
    !code_change::owed(ingested, std::iter::once(key), rebuild)
}

/// What a commit of `runtime`'s run records `keys` as (`code_change::recorded_as`).
pub(super) fn recorded(keys: &[String], runtime: &Runtime) -> Vec<String> {
    keys.iter()
        .map(|key| code_change::recorded_as(key, runtime.rebuild.as_deref()))
        .collect()
}

/// The one line a run ends with, for the job log and whatever reads it next.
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
        Decision::SetUnder => ("changed", "set_under_newer"),
        Decision::LoadOnly => ("changed", "loaded_existing_handoff"),
    };
    format!(
        "silver-refresh-outcome lane={} outcome={outcome} reason={reason} release={release} identity={identity} rows={}",
        lane.id(),
        rows.map_or_else(|| "0".to_owned(), |rows| rows.to_string())
    )
}

/// A one-run lane: its release is in the table when the table records its run identity (under the run's rebuild).
pub(super) fn decide_run(
    lane: Lane,
    release: &Release,
    ingested: &BTreeSet<String>,
    rebuild: Option<&str>,
) -> Decision {
    if loaded(ingested, &release.run_identity(lane.id()), rebuild) {
        return Decision::Unchanged("already_loaded");
    }
    let vintage = release.vintage();
    if ingested
        .iter()
        .filter_map(|identity| release::run_identity_month(lane.id(), identity))
        .any(|month| month > vintage)
    {
        return Decision::Unchanged("newer_release_loaded");
    }
    Decision::ExportAndLoad
}

async fn refresh_run(
    contract: &LaneContract,
    release: &Release,
    runtime: &Runtime,
    catalog: &IcebergRestCatalog,
    ingested: &BTreeSet<String>,
    past: bool,
    plan: bool,
) -> anyhow::Result<(Decision, String, Option<u64>)> {
    let identity = release.run_identity(contract.lane.id());
    let decision = if past {
        Decision::SetUnder
    } else {
        decide_run(contract.lane, release, ingested, runtime.rebuild.as_deref())
    };
    if matches!(decision, Decision::Unchanged(_)) || plan {
        return Ok((decision, identity, None));
    }
    // The export's local handoff is read where it is, no branch and no Spark.
    println!(
        "silver-refresh lane={} release={} identity={identity}: exporting",
        contract.lane.id(),
        release.vintage()
    );
    runtime.reset_work()?;
    let work = runtime.work();
    execute::stage(release, &work).await?;
    let environment = execute::export_environment(contract, release, &identity, &work)?;
    execute::export(runtime, contract, &environment)?;
    let handoffs = local_handoffs(&work.join(execute::HANDOFF), contract.kind)?;
    let objects = recorded(std::slice::from_ref(&identity), runtime);
    let summary = work.join(execute::EXPORT_SUMMARY);
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&summary)
            .with_context(|| format!("the export left no {}", summary.display()))?,
    )
    .context("the export summary is not JSON")?;
    let unkept = unkept_of_summary(&summary)?;
    let rows = append_on_duckdb(
        contract,
        runtime,
        catalog,
        &duckdb_release::Release {
            identity: &identity,
            objects: &objects,
            handoffs: &handoffs,
            expected_rows: None,
            work_store: None,
            unkept: &unkept,
            rebuild: runtime.rebuild.as_deref(),
            changes: false,
            named_by: &[],
            laid_on: None,
            past,
        },
        &identity,
        Vec::new(),
    )
    .await?;
    runtime.reset_work()?;
    Ok((decision, identity, Some(rows)))
}

/// The R2 manifest the hub export publishes after its last part.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(super) struct HubManifest {
    pub schema_version: u32,
    pub status: String,
    pub input_object_key: String,
    pub output_object_prefix: String,
    pub vintage: String,
    pub rows_per_part: u64,
    pub rows_read: u64,
    pub rows_emitted: u64,
    pub rejected_rows: u64,
    /// The rejected rows by reason (the export's `rejected_row_reasons`).
    #[serde(default)]
    pub rejected_row_reasons: std::collections::BTreeMap<String, u64>,
    pub pnu_ok: u64,
    pub pnu_bad: u64,
    pub parts: Vec<HubPart>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(super) struct HubPart {
    pub object_key: String,
    pub rows: u64,
    pub bytes: u64,
}

/// Where the hub export puts a release's manifest.
pub(super) fn manifest_key(prefix: &str, release: &Release) -> anyhow::Result<String> {
    let file = release.sole_object()?.file_name();
    let stem = file.strip_suffix(".zip").context("a hub source is a ZIP")?;
    Ok(format!("{prefix}/{stem}/manifest.json"))
}

/// What a manifest must be before its parts are loaded: this release, this prefix, complete, and
/// parts that add up, every part full but the last (moved here from
/// `source_handoff_inputs.py`, the hand planner that was retired).
pub(super) fn validate_manifest(
    manifest: &HubManifest,
    prefix: &str,
    release: &Release,
) -> anyhow::Result<()> {
    let object = release.sole_object()?;
    ensure!(
        manifest.schema_version == 1 && manifest.status == "complete",
        "the hub handoff manifest is not complete"
    );
    ensure!(
        manifest.input_object_key == object.object_key
            && manifest.vintage == release.vintage()
            && manifest.output_object_prefix == prefix,
        "the hub handoff manifest belongs to another release or prefix"
    );
    ensure!(
        manifest.rows_read == manifest.rows_emitted + manifest.rejected_rows
            && manifest.pnu_ok + manifest.pnu_bad == manifest.rows_emitted
            && manifest.rows_emitted > 0
            && manifest.rows_per_part > 0
            && manifest.parts.iter().map(|part| part.rows).sum::<u64>() == manifest.rows_emitted,
        "the hub handoff manifest's row accounting disagrees"
    );
    let stem = object
        .file_name()
        .strip_suffix(".zip")
        .context("a hub source is a ZIP")?;
    let base = format!("{prefix}/{stem}/run=");
    // Every part lane writes Parquet: the HUB engine and the unit areas (W138).
    let suffix = ".parquet";
    let mut attempt = None;
    for (index, part) in manifest.parts.iter().enumerate() {
        let rest = part
            .object_key
            .strip_prefix(&base)
            .context("a manifest part lies outside its release's handoff")?;
        let (this_attempt, name) = rest
            .split_once('/')
            .context("a manifest part has no attempt")?;
        ensure!(
            name == format!("part-{:04}{suffix}", index + 1)
                && !this_attempt.is_empty()
                && *attempt.get_or_insert(this_attempt) == this_attempt
                && part.rows > 0
                && part.bytes > 0
                && part.rows <= manifest.rows_per_part
                && (part.rows == manifest.rows_per_part || index + 1 == manifest.parts.len()),
            "the manifest's parts are out of sequence, mixed or empty"
        );
    }
    Ok(())
}

/// The release months a table holds (`YYYYMM`): of its loads' identities (`ingested`: a run's,
/// or a part's under `prefix`) and of the editions the catalog recorded of it (`editions`, the
/// commit summaries and table properties `refuse_out_of_order` reads too). A lane that loaded its
/// table in one run under no month-named identity still records the edition it loaded (SSOT 2, held
/// edition: the energy hub lanes read None and loaded older releases into a newer table). An edition
/// that is no month (a snapshot id) names no release.
pub(super) fn held_months(
    lane: &str,
    prefix: Option<&str>,
    ingested: &BTreeSet<String>,
    editions: &BTreeSet<String>,
) -> BTreeSet<String> {
    let is_month = |text: &String| text.len() == 6 && text.bytes().all(|b| b.is_ascii_digit());
    ingested
        .iter()
        .filter_map(|record| {
            release::run_identity_month(lane, record)
                .or_else(|| prefix.and_then(|prefix| part_month(prefix, record)))
        })
        .chain(editions.iter().filter(|edition| is_month(edition)).cloned())
        .collect()
}

/// The provider month of a recorded part key of the lane whose handoffs `prefix` holds, from its ZIP's `OPN` date,
/// whichever code version wrote the part (`LaneContract::under`).
pub(super) fn part_month(prefix: &str, key: &str) -> Option<String> {
    let lane = prefix
        .split_once(lane::CODE_VERSION_SEGMENT)
        .map_or(prefix, |(lane, _)| lane);
    key.strip_prefix(lane)?
        .strip_prefix('/')?
        .split('/')
        .find_map(|part| {
            crate::hub_provider_release::ProviderMonth::of_file(&format!("{part}.zip")).ok()
        })
        .map(|month| month.vintage())
}

/// A lane whose objects are releases: one run loads the first object, oldest first,
/// whose parts are not all in the table, and reports it. That one release is the run's cap: a month
/// is 1.46M rows, the size of a hub part lane's monthly load. Every object already loaded: `unchanged`.
/// An object older than the newest edition the table holds is never loaded (editions append in
/// order) and nothing of it is read: `newer_release_loaded`, as the release loop decides.
async fn refresh_each_object(
    contract: &LaneContract,
    ledger: &[release::LedgerObject],
    runtime: &Runtime,
    plan: bool,
) -> anyhow::Result<(String, Decision)> {
    let releases = release::select_each(&contract.roles, ledger)?;
    let catalog = lakehouse_catalog().await?;
    let ingested = catalog
        .load_ingested_batch_objects(contract.table)
        .await?
        .unwrap_or_default();
    let editions = catalog
        .load_recorded_editions(contract.table)
        .await?
        .unwrap_or_default();
    let newest = held_months(
        contract.lane.id(),
        contract.handoff_prefix.as_deref(),
        &ingested,
        &editions,
    )
    .pop_last();
    let mut last = None;
    for release in &releases {
        let older = newest
            .as_ref()
            .is_some_and(|newest| release.vintage() < *newest);
        let (decision, identity, rows) = if older {
            (
                Decision::Unchanged("newer_release_loaded"),
                release.run_identity(contract.lane.id()),
                None,
            )
        } else {
            refresh_parts(contract, release, runtime, &catalog, &ingested, false, plan).await?
        };
        let line = outcome_line(
            contract.lane,
            &release.vintage(),
            &decision,
            &identity,
            rows,
        );
        if !matches!(
            decision,
            Decision::Unchanged("already_loaded" | "newer_release_loaded")
        ) {
            return Ok((line, decision));
        }
        last = Some((line, decision));
    }
    last.context("a lane whose objects are releases has at least one")
}

/// A part lane: its release is in the table when every part of its manifest is recorded (under the run's rebuild).
pub(super) fn decide_parts(
    prefix: &str,
    release: &Release,
    manifest: Option<&HubManifest>,
    ingested: &BTreeSet<String>,
    rebuild: Option<&str>,
) -> Decision {
    if let Some(manifest) = manifest {
        return if manifest
            .parts
            .iter()
            .all(|part| loaded(ingested, &part.object_key, rebuild))
        {
            Decision::Unchanged("already_loaded")
        } else {
            Decision::LoadOnly
        };
    }
    let vintage = release.vintage();
    if ingested
        .iter()
        .filter_map(|key| part_month(prefix, key))
        .any(|month| month > vintage)
    {
        return Decision::Unchanged("newer_release_loaded");
    }
    Decision::ExportAndLoad
}

async fn read_manifest(
    storage: &foundation_outbox::R2ObjectStorage,
    key: &str,
) -> anyhow::Result<Option<HubManifest>> {
    if !storage.object_exists(key).await? {
        return Ok(None);
    }
    let bytes = storage.get_object_bytes(key).await?;
    Ok(Some(
        serde_json::from_slice(&bytes).with_context(|| format!("{key} is not a hub manifest"))?,
    ))
}

async fn refresh_parts(
    contract: &LaneContract,
    release: &Release,
    runtime: &Runtime,
    catalog: &IcebergRestCatalog,
    ingested: &BTreeSet<String>,
    past: bool,
    plan: bool,
) -> anyhow::Result<(Decision, String, Option<u64>)> {
    let prefix = contract
        .handoff_prefix
        .as_deref()
        .context("a part lane has a handoff prefix")?;
    let key = manifest_key(prefix, release)?;
    // W140: the parts and their manifest are in the work store, written and read inside AWS.
    let work_store = foundation_outbox::object_storage::WorkStoreSettings::from_env()?;
    let storage = foundation_outbox::R2ObjectStorage::work_store(&work_store)
        .await
        .context("a part lane reads the work store")?;
    let mut manifest = read_manifest(&storage, &key).await?;
    if let Some(manifest) = &manifest {
        validate_manifest(manifest, prefix, release)?;
    }
    let mut decision = match &manifest {
        _ if past => Decision::SetUnder,
        // An object is its own release: a newer one loaded first says nothing about it.
        None if contract.releases_each_object => Decision::ExportAndLoad,
        _ => decide_parts(
            prefix,
            release,
            manifest.as_ref(),
            ingested,
            runtime.rebuild.as_deref(),
        ),
    };
    // The unit areas loaded a release as one run until 2026-11: a month a
    // run identity records is held, whatever its parts would be called.
    if contract.kind == ExportKind::UnitArea && !past {
        if let Decision::Unchanged(reason) =
            decide_run(contract.lane, release, ingested, runtime.rebuild.as_deref())
        {
            decision = Decision::Unchanged(reason);
        }
    }
    if matches!(decision, Decision::Unchanged(_)) || plan {
        return Ok((decision, key, None));
    }
    runtime.reset_work()?;
    if manifest.is_none() {
        println!(
            "silver-refresh lane={} release={}: exporting to {key}",
            contract.lane.id(),
            release.vintage()
        );
        let identity = release.run_identity(contract.lane.id());
        if contract.kind == ExportKind::UnitArea {
            // The unit-area export reads its ZIP from the work directory, twice.
            execute::stage(release, &runtime.work()).await?;
        }
        let environment =
            execute::export_environment(contract, release, &identity, &runtime.work())?;
        execute::export(runtime, contract, &environment)?;
        let published = read_manifest(&storage, &key)
            .await?
            .context("the hub export finished without publishing its manifest")?;
        validate_manifest(&published, prefix, release)?;
        manifest = Some(published);
    }
    let manifest = manifest.context("a part load has a manifest")?;
    let evidence_name = release.run_identity(contract.lane.id());
    let urls: Vec<String> = manifest
        .parts
        .iter()
        .map(|part| work_store.url(&part.object_key))
        .collect();
    let objects = recorded(
        &manifest
            .parts
            .iter()
            .map(|part| part.object_key.clone())
            .collect::<Vec<_>>(),
        runtime,
    );
    let unkept = unkept_of_summary(&serde_json::json!({
        "rejected_row_reasons": manifest.rejected_row_reasons,
        "rejected_rows": manifest.rejected_rows,
    }))?;
    let rows = append_on_duckdb(
        contract,
        runtime,
        catalog,
        &duckdb_release::Release {
            identity: &evidence_name,
            objects: &objects,
            handoffs: &urls,
            expected_rows: Some(manifest.parts.iter().map(|part| part.rows).sum()),
            work_store: Some(&work_store),
            unkept: &unkept,
            rebuild: runtime.rebuild.as_deref(),
            changes: false,
            named_by: &[],
            laid_on: None,
            past,
        },
        &evidence_name,
        Vec::new(),
    )
    .await?;
    runtime.reset_work()?;
    Ok((decision, key, Some(rows)))
}

/// The files a one-run export left in `handoff`: the titles' `rows.jsonl`, or every Parquet part of
/// the units, in name order.
fn local_handoffs(handoff: &std::path::Path, kind: ExportKind) -> anyhow::Result<Vec<String>> {
    let text = |path: std::path::PathBuf| {
        path.to_str()
            .map(str::to_owned)
            .with_context(|| format!("{} is not UTF-8", path.display()))
    };
    if kind == ExportKind::Title {
        return Ok(vec![text(handoff.join("rows.jsonl"))?]);
    }
    let mut parts = std::fs::read_dir(handoff)
        .with_context(|| format!("the export left no {}", handoff.display()))?
        .map(|entry| Ok(entry?.path()))
        .filter(|path: &anyhow::Result<std::path::PathBuf>| {
            path.as_ref().map_or(true, |path| {
                path.extension().is_some_and(|e| e == "parquet")
            })
        })
        .map(|path| text(path?))
        .collect::<anyhow::Result<Vec<_>>>()?;
    ensure!(
        !parts.is_empty(),
        "the export left no Parquet part in {}",
        handoff.display()
    );
    parts.sort();
    Ok(parts)
}

/// What the DuckDB append of a release did, kept as the run's evidence.
const DUCKDB_SUMMARY: &str = "silver-release-append.json";

/// Appends `release` on DuckDB: no load branch and no Spark, the handoffs read
/// where they are, the release compared from a local copy, its changes one commit. Prints and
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
    let target = duckdb_release::CompareTarget::of_lane(contract)?;
    let appended = duckdb_release::append_release(&target, catalog, release).await?;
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
        if catalog.remove_stale_branch(contract.table, &branch).await? {
            println!("silver-refresh {}: dropped branch {branch}", contract.table);
        }
    }
    confirm_recorded(catalog, contract.table, release.objects).await?;
    Ok(appended.release_rows)
}

async fn confirm_recorded(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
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
