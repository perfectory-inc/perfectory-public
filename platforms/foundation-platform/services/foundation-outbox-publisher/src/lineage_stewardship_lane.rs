//! `run-lineage-stewardship`: the lineage stewardship as one AWS lane command (root ADR-0635).
//!
//! The host ran it as the AWS lane's `run-lineage-stewardship`: the 법정동 pairing (the AWS lane's `run-lineage-stewardship`
//! `legal_dong_pair`), then the lineage derive, the steward fold and the review queue. Each step
//! stays what it was: a publisher command, started here as a child of this one with this run's
//! environment and the step's variables as the host set them, or the pairing's rules as plain
//! Python (`python3 -E -s`, the modules the image carries; the rules never opened a Spark session,
//! and a later port of them to `DuckDB` SQL is a candidate, not part of this lane). A child sees no
//! Pipes bootstrap: only this command reports to Dagster.
//!
//! Two lanes run it, each its steps (`STEPS` in the lane's contract environment): `pairing` (the
//! pairing, the crosswalk and the pairing's steward lists) and `lineage` (the relation lines of the
//! land transfer history, root ADR-0645 §2, then the derive, the steward fold and the review queue,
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
//! - steward decision files staged on the host (`steward/pending`) have no AWS form: the steward
//!   database's decisions are read as on the host;
//! - the daily summary is the outcome's; a steward pair the official record contradicts warns the
//!   run; so do the lots of a 동 code no official pair carries, which the derive leaves unlinked and
//!   names instead of refusing their group (root ADR-0645 §4(e); the host failed the run).

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};

use anyhow::{bail, ensure, Context};
use foundation_publisher_core::{
    acceptance_gates, lakehouse_catalog::CatalogSettings,
    lakehouse_data_commit::LakehouseDataCommitter, pipes,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    land_transfer_relation_stage as relation,
    legal_dong_pairing_stage::{
        at_head, newest_snapshot, stage_crosswalk, APPENDED_FILE, CHANGE_TABLE, CROSSWALK_TABLE,
        HISTORY_TABLE, PYTHON_VALIDATE_FILE, SHADOW_FILE, SNAPSHOT_TABLE,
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
/// The variable the rules read the parcel source contract from (`vworld_parcel_editions.CONTRACT_ENV`).
const SOURCE_CONTRACT_ENV: &str = "VWORLD_PARCEL_SOURCE_CONTRACT";
const PAIRING_DIR: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_DIR;
const PAIRING_PHASE: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_PHASE;
const PAIRING_SIDO: &str = foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SIDO;
/// A shadow run's outcome: it wrote nothing, so its tables keep their data versions; the done check
/// passes and the comparison is the shadow gate's check, not a failed run.
const SHADOW_OUTCOME: &str = "skipped";
/// The check of a shadow run's comparison (WARN: a shadow writes nothing to hold back).
const SHADOW_GATE: &str = "legal_dong_pairing_shadow_agrees";
/// The differing keys a shadow's check shows of them all.
const SHADOW_SAMPLES: usize = 5;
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
    let rules = Rules {
        script: PathBuf::from(lane_env("PAIRING_RULES")?),
        contract: work.join("vworld-parcel-source-objects.json"),
    };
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
        &rules.contract,
        serde_json::to_vec(&source_contract_read().await?)?,
    )
    .with_context(|| format!("cannot write {}", rules.contract.display()))?;

    // The pairing (`legal_dong_pair`): the publisher reads, the rules plan, the publisher appends
    // and reads the table back, the rules write the outputs from it.
    let out = made(work.join("legal-dong"))?;
    let pair = made(out.join("pairing"))?;
    let file = |name: &str| out.join(name).into_os_string();
    publisher(
        "export-legal-dong-steward-decisions",
        &[(
            foundation_shared_kernel::settings::names::LEGAL_DONG_STEWARD_DECISIONS_OUTPUT,
            file("steward-decisions.json"),
        )],
    )?;
    let date = day.format("%Y-%m-%d").to_string();
    publisher(
        "export-legal-dong-pairing-inputs",
        &[
            (PAIRING_DIR, pair.clone().into()),
            (PAIRING_PHASE, "tables".into()),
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
        ],
    )?;
    rules.run(&["parcel-requests".into(), pair.clone().into()])?;
    // An attended run of one 시도 (its run config, sido_partitions.RunScope) is a shadow: both rules judge, nothing is written.
    let sido = settings::one(&format!("{PREFIX}_SIDO"))?;
    if let Some(sido) = &sido {
        ensure!(
            sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()),
            "{PREFIX}_SIDO is a 시도 code of two digits, not {sido:?}"
        );
    }
    let mut parcels_env = vec![
        (PAIRING_DIR, pair.clone().into()),
        (PAIRING_PHASE, "parcels".into()),
    ];
    parcels_env.extend(sido.iter().map(|sido| (PAIRING_SIDO, sido.into())));
    publisher("export-legal-dong-pairing-inputs", &parcels_env)?;
    let snapshot: Vec<OsString> = vec![
        "--snapshot-date".into(),
        date.clone().into(),
        "--table-source-record-id".into(),
        record.clone().into(),
    ];
    let mut plan = snapshot.clone();
    plan.extend(["--jibun-evidence", "editions"].map(OsString::from));
    if official {
        plan.extend(["--official-history-table", HISTORY_TABLE.as_str()].map(OsString::from));
    }
    plan.extend([
        "--steward-decision-export".into(),
        file("steward-decisions.json"),
        "--inputs".into(),
        pair.clone().into(),
    ]);
    if let Some(sido) = sido {
        plan.extend([
            "--validate-only".into(),
            "--summary-output".into(),
            pair.join(PYTHON_VALIDATE_FILE).into_os_string(),
        ]);
        let judged = rules.run(&plan);
        remove_parcel_files(&pair)?;
        judged?;
        return shadow(
            &pair,
            &sido,
            &record,
            official,
            &file("steward-decisions.json"),
            &rules.contract,
        );
    }
    let planned = rules.run(&plan);
    // The parcel files are not kept past the rules that read them.
    remove_parcel_files(&pair)?;
    planned?;
    publisher(
        "append-legal-dong-code-changes",
        &[(PAIRING_DIR, pair.clone().into())],
    )?;
    let appended = read_json(&pair.join(APPENDED_FILE))?;
    let mut outputs = snapshot;
    outputs.extend(["--inputs".into(), pair.into(), "--emit-appended".into()]);
    for (flag, name) in [
        ("--projection-output", "projection.json"),
        ("--review-output", "steward-review.json"),
        ("--review-handoff-output", "review-handoff.json"),
        ("--steward-fold-summary-output", "steward-fold.json"),
        ("--summary-output", "pairs-summary.json"),
    ] {
        outputs.extend([flag.into(), file(name)]);
    }
    rules.run(&outputs)?;
    let crosswalk =
        write_crosswalk(&catalog, &out, &read_json(&out.join("projection.json"))?).await?;
    let pairs = read_json(&out.join("pairs-summary.json"))?;
    // The database decisions the run recorded are done; the review list is what the steward reads.
    let steward_fold = read_json(&out.join("steward-fold.json"))?;
    if !steward_fold["decision_ids"]
        .as_array()
        .context("steward-fold.json names no decision_ids")?
        .is_empty()
    {
        publisher(
            "record-lineage-steward-folds",
            &[(FOLD_SUMMARY, file("steward-fold.json"))],
        )?;
    }
    publisher(
        "load-lineage-review-items",
        &[
            (REVIEW_INPUT, file("review-handoff.json")),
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

/// A shadow run's second half (SSOT 25): the Rust rules judge the same work folder the Python rules
/// just judged (`validate`, one 시도's parcels), and the run reports where the two differ as the shadow
/// gate's check. Nothing is written: the run's tables keep their data versions, and its 시도 tag
/// settles nothing.
fn shadow(
    pair: &Path,
    sido: &str,
    record: &str,
    official: bool,
    decisions: &OsString,
    contract: &Path,
) -> anyhow::Result<()> {
    publisher(
        "export-legal-dong-pairing-inputs",
        &[
            (PAIRING_DIR, pair.into()),
            (PAIRING_PHASE, "validate".into()),
            (PAIRING_SIDO, sido.into()),
            (
                foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_SOURCE_RECORD_ID,
                record.into(),
            ),
            (
                foundation_shared_kernel::settings::names::LEGAL_DONG_PAIRING_OFFICIAL_HISTORY,
                (if official { "1" } else { "0" }).into(),
            ),
            (
                foundation_shared_kernel::settings::names::LEGAL_DONG_STEWARD_DECISIONS_OUTPUT,
                decisions.clone(),
            ),
            (SOURCE_CONTRACT_ENV, contract.into()),
        ],
    )?;
    let shadow = read_json(&pair.join(SHADOW_FILE))?;
    let differences = shadow["differences"]
        .as_array()
        .context("the shadow has no Python summary to compare")?;
    let bound = acceptance_gates::threshold(SHADOW_GATE, "differences")?;
    pipes::gate_verdict(
        SHADOW_GATE,
        CHANGE_TABLE.as_str(),
        bound.admits(differences.len() as f64),
        [
            ("sido".to_owned(), json!(sido)),
            ("python pairs".to_owned(), shadow["python_pairs"].clone()),
            ("rust pairs".to_owned(), shadow["rust_pairs"].clone()),
            ("differences".to_owned(), json!(differences.len())),
            ("bound".to_owned(), json!(bound.to_string())),
            (
                "sample".to_owned(),
                json!(differences.iter().take(SHADOW_SAMPLES).collect::<Vec<_>>()),
            ),
        ],
    )?;
    let summary = json!({"shadow": shadow});
    println!("lineage-stewardship-summary-json {summary}");
    pipes::outcome(SHADOW_OUTCOME, Some(&summary));
    Ok(())
}

/// The relation lines of the land transfer history (root ADR-0645 §2), built when the history or the
/// rules moved since the build the table records: the build's id, its lines, what it appended and, per
/// reason code, the lines read and not read. Before the history holds a snapshot, what it waits for.
async fn relations(work: &Path) -> anyhow::Result<Value> {
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let table = contract(relation::RELATION_TABLE.as_str())?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // A table is born on its first commit (root ADR-0564 §1); on Lakekeeper the reconciler made it.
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
    let committed = pass.commit(&committer, &stage, None).await?;
    Ok(json!({
        "build_id": build.build_id, "lines": build.lines, "appended_rows": committed.rows,
        "removed": build.removed, "parse": build.parse, "appended": committed.appended,
    }))
}

/// The lineage: the derive, the steward fold, the review queue, reported with `relations`: what the
/// relation build did.
fn lineage(work: &Path, relations: &Value) -> anyhow::Result<()> {
    let deadline = lane_env("DERIVE_DEADLINE_MINUTES")?;
    // The lineage derive (root ADR-0113 §1): each group the lineage does not hold yet, within the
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

    // The review queue (root ADR-0564 §6-9): the changed items, loaded into the steward database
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

    let summary = json!({
        "relations": relations,
        "derive": {"derived": derived, "deferred": derive["deferred"], "unpaired": unpaired,
                   "waiting": derive.get("waiting")},
        "folded": folded,
        "queue": {"outcome": queue_outcome, "summary": queue["queue"]},
    });
    println!("lineage-stewardship-summary-json {summary}");
    // The lineage table is not there yet (before the first parcel load): nothing to queue.
    if queue_outcome == "waiting" {
        pipes::outcome("waiting", Some(&summary));
        return Ok(());
    }
    let wrote = derived != 0 || folded != 0 || queue_loaded || relations["appended"] == true;
    let word = if wrote { "changed" } else { "unchanged" };
    if unpaired == 0 {
        pipes::outcome(word, Some(&summary));
    } else {
        // Which lots, of which 동 codes, are in the derive's `parcel-lineage-unpaired` lines above
        // (root ADR-0645 §4(e)): no one decides them, the code table or 30527 will.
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

/// The pairing's rules: the Python module, run with the source contract this run read.
struct Rules {
    script: PathBuf,
    contract: PathBuf,
}

impl Rules {
    fn run(&self, args: &[OsString]) -> anyhow::Result<()> {
        let mut command = Command::new("python3");
        // As the host: `-I` would drop the script's own folder, where its modules are, from the path.
        command
            .args(["-E", "-s"])
            .arg(&self.script)
            .args(args)
            .env(SOURCE_CONTRACT_ENV, &self.contract);
        child(command, "the legal-dong pairing rules")
    }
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

/// Runs a step to its end, its output in this run's and the acceptance gates it judged this run's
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
    // A table is born on its first commit (root ADR-0564 §1); on Lakekeeper the reconciler made it.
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
    let committed = pass.commit(&committer, &stage, None).await?;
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

/// Removes the rules' parcel files (`parcels-*.jsonl`) from `pair`.
fn remove_parcel_files(pair: &Path) -> anyhow::Result<()> {
    for entry in
        std::fs::read_dir(pair).with_context(|| format!("cannot list {}", pair.display()))?
    {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name.starts_with("parcels-") && name.ends_with(".jsonl") {
            std::fs::remove_file(&path)
                .with_context(|| format!("cannot remove {}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
