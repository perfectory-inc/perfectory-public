//! `run-lineage-stewardship`: the lineage stewardship as one AWS lane command.
//!
//! The host ran it as the AWS lane's `run-lineage-stewardship`: the 법정동 pairing (the AWS lane's `run-lineage-stewardship`
//! `legal_dong_pair`), then the lineage derive, the steward fold and the review queue. Each step
//! stays what it was: a publisher command, started here as a child of this one with this run's
//! environment and the step's variables as the host set them. The pairing's rules are the
//! publisher's own (`legal_dong_pairing_rules`, SSOT 25): the inputs export, the append and the
//! outputs are one publisher command each. A child sees no Pipes bootstrap: only this command
//! reports to Dagster.
//!
//! Two lanes run it, each its steps (`STEPS` in the lane's contract environment): `pairing` (the
//! pairing, the crosswalk and the pairing's steward lists) and `lineage` (the relation lines of the
//! land transfer history, then the derive, the steward fold and the review queue,
//! which read tables of later switches: the real transactions and the land transfer history). Each
//! table has one writer lane (a lane's tables are its assets).
//!
//! Where AWS has no host file, the lane differs from the host:
//! - the table to pair is the newest of `silver.legal_dong_code`, paired every time the
//!   lane starts (Dagster starts it when an input changed, instead of the host's owed-pairing file);
//!   the append leaves out every change the table holds, so finding nothing new appends nothing;
//! - the crosswalk projection is one build of `silver.sigungu_crosswalk`, not a host file;
//! - the rules read the parcel source contract with the editions the collector accepted laid over
//!   it, as every reader does (`source_contract_read`);
//! - an attended run of one 시도 judges that 시도's parcels and writes nothing (`validate`);
//! - steward decision files staged on the host (`steward/pending`) have no AWS form: the steward
//!   database's decisions are read as on the host;
//! - the daily summary is the outcome's; a steward pair the official record contradicts warns the
//!   run; so do the lots of a 동 code no official pair carries, which the derive leaves unlinked and
//!   names instead of refusing their group (the host failed the run).

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};

use anyhow::{bail, ensure, Context};
use foundation_publisher_core::{
    code_change, lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
    pipes,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    land_transfer_relation_stage as relation,
    legal_dong_pairing_stage::{
        at_head, newest_snapshot, stage_crosswalk, APPENDED_FILE, CROSSWALK_TABLE, HISTORY_TABLE,
        PROJECTION_FILE, REVIEW_HANDOFF_FILE, SNAPSHOT_TABLE, STEWARD_FOLD_FILE, SUMMARY_FILE,
        VALIDATE_FILE,
    },
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::{
    silver_load_lane::{contract, locked, TablePass},
    vworld_parcel_edition_collect::source_contract_read,
};
use foundation_shared_kernel::settings;

const PREFIX: &str = "FOUNDATION_PLATFORM_LINEAGE_STEWARDSHIP";
/// The variable the rules read the parcel source contract from (`legal_dong_pairing_load`).
const SOURCE_CONTRACT_ENV: &str = "VWORLD_PARCEL_SOURCE_CONTRACT";
const PAIRING_DIR: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_DIR;
const PAIRING_PHASE: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_PHASE;
const PAIRING_SIDO: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SIDO;
/// A one-시도 run's outcome: it wrote nothing, so its tables keep their data versions and the done
/// check passes.
const ONE_SIDO_OUTCOME: &str = "skipped";
const FOLD_OUTPUT: &str = foundation_shared_kernel::settings::names::LINEAGE_STEWARD_FOLD_OUTPUT;
const FOLD_SUMMARY: &str = foundation_shared_kernel::settings::names::LINEAGE_STEWARD_FOLD_SUMMARY;
const REVIEW_INPUT: &str = foundation_shared_kernel::settings::names::LINEAGE_REVIEW_HANDOFF_INPUT;
const REVIEW_CONFIRM: &str = foundation_shared_kernel::settings::names::LINEAGE_REVIEW_LOAD_CONFIRM;
/// The review queue's units, each loaded into the steward database from its own handoff.
const QUEUE_UNITS: [&str; 2] = ["parcel", "place_reference"];

fn lane_env(name: &str) -> anyhow::Result<String> {
    Ok(settings::required(&format!("{PREFIX}_{name}"))?)
}

/// One run of the lane's steps: the pairing, or the lineage.
///
/// # Errors
/// A step fails.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let work = PathBuf::from(lane_env("OUTPUT_DIR")?);
    match lane_env("STEPS")?.as_str() {
        "pairing" => pairing(&work).await,
        "lineage" => {
            let relations = relations(&work).await?;
            lineage(&work, &relations)
        }
        other => bail!("{PREFIX}_STEPS is {other:?}: neither pairing nor lineage"),
    }
}

/// The pairing (`legal_dong_pair`), the crosswalk, and the steward lists the pairing writes.
async fn pairing(work: &Path) -> anyhow::Result<()> {
    let contract_file = work.join("vworld-parcel-source-objects.json");
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let Some(snapshot_head) = main_head(&catalog, SNAPSHOT_TABLE).await? else {
        pipes::not_ready(SNAPSHOT_TABLE.as_str());
        pipes::outcome("waiting", None);
        return Ok(());
    };
    let (day, record) = {
        let directory = made(work.join("snapshot"))?;
        let stage =
            DuckDbParquetStage::open_reading_lakehouse(&directory, &LakehouseRead::from_env()?)?;
        let snapshots = at_head(&stage, contract(SNAPSHOT_TABLE.as_str())?, snapshot_head)?;
        newest_snapshot(&stage, &snapshots)?
            .with_context(|| format!("{SNAPSHOT_TABLE} holds no table at {snapshot_head}"))?
    };
    let official = main_head(&catalog, HISTORY_TABLE).await?.is_some();
    std::fs::write(
        &contract_file,
        serde_json::to_vec(&source_contract_read().await?)?,
    )
    .with_context(|| format!("cannot write {}", contract_file.display()))?;

    // The pairing (`legal_dong_pair`): the publisher reads the tables, judges, appends, reads the
    // table back and writes the outputs from it.
    let out = made(work.join("legal-dong"))?;
    let pair = made(out.join("pairing"))?;
    let decisions = out.join("steward-decisions.json");
    publisher(
        "export-legal-dong-steward-decisions",
        &[(
            foundation_shared_kernel::settings::names::LEGAL_DONG_STEWARD_DECISIONS_OUTPUT,
            decisions.clone().into(),
        )],
    )?;
    let date = day.format("%Y-%m-%d").to_string();
    let run_env = |phase: Option<&str>| -> Vec<(&str, OsString)> {
        let mut env: Vec<(&str, OsString)> = vec![
            (PAIRING_DIR, pair.clone().into()),
            (
                foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SNAPSHOT_DATE,
                date.clone().into(),
            ),
            (
                foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SOURCE_RECORD_ID,
                record.clone().into(),
            ),
            (
                foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_OFFICIAL_HISTORY,
                (if official { "1" } else { "0" }).into(),
            ),
            (
                foundation_shared_kernel::settings::names::LEGAL_DONG_STEWARD_DECISIONS_OUTPUT,
                decisions.clone().into(),
            ),
            (SOURCE_CONTRACT_ENV, contract_file.clone().into()),
        ];
        env.extend(phase.map(|phase| (PAIRING_PHASE, phase.into())));
        env
    };
    publisher("export-legal-dong-pairing-inputs", &run_env(Some("tables")))?;
    // An attended run of one 시도 (its run config, sido_partitions.RunScope) judges that 시도's parcels and writes nothing.
    let sido = settings::one(&format!("{PREFIX}_SIDO"))?;
    if let Some(sido) = sido {
        ensure!(
            sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()),
            "{PREFIX}_SIDO is a 시도 code of two digits, not {sido:?}"
        );
        let mut env = run_env(Some("validate"));
        env.push((PAIRING_SIDO, sido.clone().into()));
        publisher("export-legal-dong-pairing-inputs", &env)?;
        let judged = read_json(&pair.join(VALIDATE_FILE))?;
        let summary = json!({"one_sido": judged});
        println!("lineage-stewardship-summary-json {summary}");
        pipes::outcome(ONE_SIDO_OUTCOME, Some(&summary));
        return Ok(());
    }
    publisher("append-legal-dong-code-changes", &run_env(None))?;
    let appended = read_json(&pair.join(APPENDED_FILE))?;
    let crosswalk =
        write_crosswalk(&catalog, &out, &read_json(&pair.join(PROJECTION_FILE))?).await?;
    let pairs = read_json(&pair.join(SUMMARY_FILE))?;
    // The database decisions the run recorded are done; the review list is what the steward reads.
    let steward_fold = read_json(&pair.join(STEWARD_FOLD_FILE))?;
    if !steward_fold["decision_ids"]
        .as_array()
        .context("the steward fold names no decision_ids")?
        .is_empty()
    {
        publisher(
            "record-lineage-steward-folds",
            &[(FOLD_SUMMARY, pair.join(STEWARD_FOLD_FILE).into())],
        )?;
    }
    publisher(
        "load-lineage-review-items",
        &[
            (REVIEW_INPUT, pair.join(REVIEW_HANDOFF_FILE).into()),
            (REVIEW_CONFIRM, "true".into()),
        ],
    )?;
    let contradicted = pairs["steward_contradicted_by_official"]
        .as_object()
        .map(|pairs| pairs.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let summary = json!({
        "legal_dong_snapshot": {"date": date, "record": record},
        "official_history": official,
        "pairing": {
            "appended": appended,
            "superseded_pairs": pairs["superseded_pairs"].as_array().map_or(0, Vec::len),
            "steward_contradicted_by_official": contradicted,
            "steward_decisions": pairs["steward_decisions"],
        },
        "crosswalk": crosswalk,
    });
    println!("lineage-stewardship-summary-json {summary}");
    // Every run judges every pair by the rules it runs, so one that ends leaves nothing new code owes.
    let summary = code_change::settled(summary, code_change::rebuild()?.as_deref());
    let wrote = appended["steward_rows_appended"] == true
        || appended["changes_appended"] == true
        || crosswalk["appended"] == true;
    let word = if wrote { "changed" } else { "unchanged" };
    if contradicted.is_empty() {
        pipes::outcome(word, Some(&summary));
    } else {
        pipes::outcome_warned(
            word,
            Some(&summary),
            Some(&format!(
                "the official record contradicts the steward pairs of {}",
                contradicted.join(", ")
            )),
        );
    }
    Ok(())
}

/// The relation lines of the land transfer history, built when the history or the
/// rules moved since the build the table records: the build's id, its lines, what it appended and, per
/// reason code, the lines read and not read. Before the history holds a snapshot, what it waits for.
async fn relations(work: &Path) -> anyhow::Result<Value> {
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let table = contract(relation::RELATION_TABLE.as_str())?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // A table is born on its first commit; on Lakekeeper the reconciler made it.
    committer.create_table_if_absent(table).await?;
    let Some(history) = main_head(&catalog, relation::HISTORY_TABLE).await? else {
        return Ok(json!({"waiting_for": relation::HISTORY_TABLE}));
    };
    let code = crate::gold_versions_commit::code_version()?;
    let build_id = relation::build_id(history, &code);
    let recorded = catalog
        .load_ingested_batch_objects(relation::RELATION_TABLE)
        .await?
        .with_context(|| format!("{} does not exist", relation::RELATION_TABLE))?;
    if recorded.contains(&build_id) {
        return Ok(json!({"build_id": build_id, "appended": false}));
    }
    let directory = made(work.join("relations"))?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        &directory,
        &LakehouseRead::from_env()?,
    )?);
    let mut pass = TablePass::open(&catalog, Some(&committer), &stage, table, true).await?;
    let build = relation::stage_relations(
        &*locked(&stage)?,
        &table_at(
            relation::HISTORY_TABLE.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(history),
        )?,
        pass.current(),
        history,
        &code,
        chrono::Utc::now().timestamp(),
    )?;
    pass.add(
        &stage,
        std::slice::from_ref(&build.build_id),
        Some(relation::APPENDED),
    )?;
    let committed = pass.commit(&committer, &stage).await?;
    Ok(json!({
        "build_id": build.build_id, "lines": build.lines, "appended_rows": committed.rows,
        "removed": build.removed, "parse": build.parse, "appended": committed.appended,
    }))
}

/// The lineage: the derive, the steward fold, the review queue, reported with `relations`: what the
/// relation build did.
fn lineage(work: &Path, relations: &Value) -> anyhow::Result<()> {
    let deadline = lane_env("DERIVE_DEADLINE_MINUTES")?;
    // The lineage derive: each group the lineage does not hold yet, within the
    // deadline; the groups left are the next run's.
    let derive_summary = work.join("derive-summary.json");
    publisher(
        "derive-parcel-lineage",
        &[
            (
                foundation_shared_kernel::settings::names::PARCEL_LINEAGE_SUMMARY,
                derive_summary.clone().into(),
            ),
            (
                foundation_shared_kernel::settings::names::PARCEL_LINEAGE_DEADLINE_MINUTES,
                deadline.into(),
            ),
        ],
    )?;
    let derive = read_json(&derive_summary)?;
    let count = |document: &Value, name: &str, field: &str| {
        document[field]
            .as_u64()
            .with_context(|| format!("{name} names no {field}"))
    };
    let derived = count(&derive, "derive-summary.json", "derived")?;
    let unpaired = count(&derive, "derive-summary.json", "unpaired")?;

    // The steward fold: the decisions made since, appended once.
    let fold = work.join("fold.json");
    publisher(
        "export-lineage-steward-fold",
        &[(FOLD_OUTPUT, fold.clone().into())],
    )?;
    let mut folded = 0;
    if count(&read_json(&fold)?, "fold.json", "row_count")? != 0 {
        let fold_summary = work.join("fold-summary.json");
        publisher(
            "append-lineage-steward-fold",
            &[
                (FOLD_OUTPUT, fold.into()),
                (FOLD_SUMMARY, fold_summary.clone().into()),
            ],
        )?;
        publisher(
            "record-lineage-steward-folds",
            &[(FOLD_SUMMARY, fold_summary.clone().into())],
        )?;
        folded = count(&read_json(&fold_summary)?, "fold-summary.json", "rows")?;
    }

    // The review queue: the changed items, loaded into the steward database
    // when the queue table took a commit (the database holds the list of every earlier one).
    let queue_dir = work.join("queue");
    let queue_summary = work.join("queue-summary.json");
    publisher(
        "build-lineage-review-queue-versions",
        &[
            (
                foundation_shared_kernel::settings::names::GOLD_VERSIONS_SUMMARY,
                queue_summary.clone().into(),
            ),
            (
                foundation_shared_kernel::settings::names::LINEAGE_REVIEW_HANDOFF_DIR,
                queue_dir.clone().into(),
            ),
        ],
    )?;
    let queue = read_json(&queue_summary)?;
    let queue_outcome = queue["outcome"]
        .as_str()
        .context("queue-summary.json names no outcome")?
        .to_owned();
    let queue_loaded = queue_outcome == "committed";
    if queue_loaded {
        for unit in QUEUE_UNITS {
            publisher(
                "load-lineage-review-items",
                &[
                    (REVIEW_INPUT, queue_dir.join(format!("{unit}.json")).into()),
                    (REVIEW_CONFIRM, "true".into()),
                ],
            )?;
        }
    }

    let mut summary = json!({
        "relations": relations,
        "derive": {"derived": derived, "deferred": derive["deferred"], "unpaired": unpaired,
                   "waiting": derive.get("waiting")},
        "folded": folded,
        "queue": {"outcome": queue_outcome, "summary": queue["queue"]},
    });
    // Groups left for the next run: the run names the one table it finished, so Dagster asks again for the lineage and
    // the queue read from it (orchestration/foundation_dagster/lanes.py, finished_keys).
    if derive["deferred"] != 0 {
        summary["tables"] = json!([relation::RELATION_TABLE.as_str()]);
    }
    println!("lineage-stewardship-summary-json {summary}");
    // The lineage table is not there yet (before the first parcel load): nothing to queue.
    if queue_outcome == "waiting" {
        pipes::outcome("waiting", Some(&summary));
        return Ok(());
    }
    // The relation lines are judged whole, and a derivation is named by its rules and its inputs' snapshots, so a run
    // that left no group for the next leaves nothing new code owes.
    let settled = code_change::rebuild()?.filter(|_| derive["deferred"] == 0);
    let summary = code_change::settled(summary, settled.as_deref());
    let wrote = derived != 0 || folded != 0 || queue_loaded || relations["appended"] == true;
    let word = if wrote { "changed" } else { "unchanged" };
    if unpaired == 0 {
        pipes::outcome(word, Some(&summary));
    } else {
        // Which lots, of which 동 codes, are in the derive's `parcel-lineage-unpaired` lines above:
        // no one decides them, the code table or 30527 will.
        pipes::outcome_warned(
            word,
            Some(&summary),
            Some(&format!(
                "{unpaired} parcel(s) of 동 codes no official pair carries stay unlinked"
            )),
        );
    }
    Ok(())
}

/// The running publisher's `subcommand`, with `env` over this run's environment.
pub(crate) fn publisher(subcommand: &str, env: &[(&str, OsString)]) -> anyhow::Result<()> {
    let mut command =
        Command::new(std::env::current_exe().context("cannot locate the running publisher")?);
    command
        .arg(subcommand)
        .envs(env.iter().map(|(name, value)| (name, value)));
    child(command, subcommand)
}

/// Runs a step to its end, its output in this run's and what it judged and measured this run's
/// to report (`pipes::child_of_the_run`), passed or failed; it fails the run when it fails.
fn child(mut command: Command, what: &str) -> anyhow::Result<()> {
    let gates = pipes::child_of_the_run(&mut command);
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| format!("cannot start {what}"))?;
    // Taken before the exit code is read, so a step that failed still hands over what it judged.
    let taken = gates
        .take()
        .with_context(|| format!("cannot take the acceptance gates {what} judged"));
    ensure!(status.success(), "{what} failed: {status}");
    taken
}

/// The snapshot input `table` is read at (`IcebergRestCatalog::load_input_pin`: a compaction moves
/// none); `None` for a table that is absent or holds none.
async fn main_head(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<Option<i64>> {
    Ok(catalog.load_input_pin(table).await?.flatten())
}

/// The projection as one build of the crosswalk, in the table's one commit: its id, rows and
/// whether it was new (the same projection is the build the table holds already).
async fn write_crosswalk(
    catalog: &IcebergRestCatalog,
    out: &Path,
    projection: &Value,
) -> anyhow::Result<Value> {
    let table = contract(CROSSWALK_TABLE.as_str())?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // A table is born on its first commit; on Lakekeeper the reconciler made it.
    committer.create_table_if_absent(table).await?;
    let directory = made(out.join("crosswalk"))?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        &directory,
        &LakehouseRead::from_env()?,
    )?);
    let build = stage_crosswalk(&*locked(&stage)?, table, projection)?;
    let mut pass = TablePass::open(catalog, Some(&committer), &stage, table, false).await?;
    pass.add(
        &stage,
        std::slice::from_ref(&build.build_id),
        Some("crosswalk_build"),
    )?;
    let committed = pass.commit(&committer, &stage).await?;
    Ok(json!({"build_id": build.build_id, "rows": build.rows, "appended": committed.appended}))
}

fn made(directory: PathBuf) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;
    Ok(directory)
}

pub(crate) fn read_json(path: &Path) -> anyhow::Result<Value> {
    serde_json::from_slice(
        &std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("{} is not JSON", path.display()))
}

#[cfg(test)]
mod tests;
