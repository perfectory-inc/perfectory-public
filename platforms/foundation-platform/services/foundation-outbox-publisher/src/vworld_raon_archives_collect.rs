//! The V-World RAON selection archives (root ADR-0170, ADR-0514; the host's `scripts/ops/raon-large-files.sh`, moved
//! by W123h, coordinator 2026-12-03 option B): the files over about 500 MB the provider gives only through its RAON
//! agent. They are the V-World sweep lane's (`vworld_dataset_sweep_collect`), one writer per source: one plan, one
//! import wait, one ledger list. Only their collection runs elsewhere, in the lane's x86 task
//! (`config/aws-platform.contract.json` `collect.lanes.vworld_dataset_sweep.files.task`, the one exception to Graviton:
//! the vendor's RAON K agent is amd64 only), which is why the step adds them as partitions with the task's key prefix.
//!
//! - [`plan_archives`], in the sweep's plan: the archives Bronze lacks (`selection_archives_bronze_lacks`, the download
//!   path's held check), newest provider update first, the catalog's `selection_archive_max_files_per_run` of them
//!   (`..._MAX_TASK_FILES` for one run, which the step sets from an attended run's tag, or to 0 while the contract
//!   keeps the task to attended runs; 0 plans none), refused whole past its `selection_archive_new_bytes_budget`
//!   scaled to the run's count (`provider_acquisition_plan`); per source how many archives it lists, over how many
//!   editions, and how many Bronze lacks (a source listed in one edition is one the provider keeps only at its
//!   latest); and every archive Bronze lacks, which the plan reads whatever the count, a count of 0 too (root ADR-0514
//!   §3: 2026-10-09..11-11 the archives were off and nothing counted what Bronze lacked).
//! - `collect-vworld-raon-archives` ([`run`]), in the task: the sweep's files run of the partitions it names, whose
//!   collection is [`ingest_archives`]: the worker's batch (`..._BATCH_ENTRYPOINT`) drives the vendor's agent, which runs
//!   in a container of its own (the contract's `files.task.agent`, W123o), and each file it receives lands
//!   content-addressed through this binary's `import-provider-acquisition-landing`.
//!   The batch's results become the evidence the download path writes, so each release reports as the sweep's do and
//!   the run measures the new ZIPs' members as the sweep's files run does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use anyhow::{bail, Context};
use foundation_publisher_collection::provider_acquisition_plan::{
    compile_provider_acquisition_plan_report, read_blocked_file_rows,
    ProviderAcquisitionPlanLimits, ProviderAcquisitionPlanReport,
};
use foundation_publisher_collection::vworld_dataset_file_ingest::{
    selection_archives_bronze_lacks, LackedFile,
};
use serde_json::{json, Map, Value};
use sqlx::PgPool;

use crate::vworld_dataset_sweep_collect::{
    ledger_checksums, read_json, release_results, releases_by_file, run_files_with, Ingest, Sweep,
    PREFIX,
};
use foundation_shared_kernel::settings;

const SUMMARY: &str = "vworld-raon-archives-json";
/// What the download path's held check reports of an archive Bronze lacks.
const DEFERRED: &str = "deferred_selection_archive";

/// Per source of the listing's RAON archives: how many it lists, over how many editions (`base_ym`), and how many
/// Bronze lacks (`lacked`'s deferred reports). A source listed in one edition is one the provider keeps only at its
/// latest, whose older editions only an earlier run could have landed (coordinator 2026-12-03).
fn archive_editions(inventory: &Value, lacked: &Value) -> Value {
    let missing = lacked["selection_archives"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|report| report["status"] == DEFERRED)
        .filter_map(|report| {
            Some((
                report["source_slug"].as_str()?,
                report["download_ds_id"].as_str()?,
                report["file_no"].as_str()?,
            ))
        })
        .collect::<BTreeSet<_>>();
    let mut sources = Map::new();
    for job in inventory["jobs"].as_array().into_iter().flatten() {
        let Some(source) = job["source_slug"].as_str() else {
            continue;
        };
        let archives = job["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|file| file["download_kind"] == "selection_archive")
            .collect::<Vec<_>>();
        if archives.is_empty() {
            continue;
        }
        let editions = archives
            .iter()
            .map(|file| file["base_ym"].as_str().unwrap_or("-"))
            .collect::<BTreeSet<_>>();
        let lacking = archives
            .iter()
            .filter(|file| {
                missing.contains(&(
                    source,
                    file["download_ds_id"].as_str().unwrap_or_default(),
                    file["file_no"].as_str().unwrap_or_default(),
                ))
            })
            .count();
        sources.insert(
            source.to_owned(),
            json!({"listed": archives.len(), "editions": editions.len(), "lacking": lacking}),
        );
    }
    Value::Object(sources)
}

/// One plan's limits: the catalog's file count, or the run's (`max_files`), and the byte budget for that count; `None`
/// when the count is 0, which plans no archive. The catalog's budget is its count times the largest archive it allows
/// (root ADR-0607: 2 GiB each), so a run of another count keeps that per-file limit, never a larger file.
fn limits(
    block: &Value,
    max_files: Option<&str>,
) -> anyhow::Result<Option<ProviderAcquisitionPlanLimits>> {
    let budget = block["selection_archive_new_bytes_budget"]
        .as_u64()
        .context("the catalog's daily collection names no selection_archive_new_bytes_budget")?;
    let count = block["selection_archive_max_files_per_run"]
        .as_u64()
        .context("the catalog's daily collection names no selection_archive_max_files_per_run")?;
    let max_files = match max_files {
        Some(raw) => raw.trim().parse::<u64>().with_context(|| {
            format!("{PREFIX}_MAX_TASK_FILES must be a whole number, not {raw:?}")
        })?,
        None => count,
    };
    if max_files == 0 {
        return Ok(None);
    }
    if count == 0 {
        bail!("the catalog's selection_archive_max_files_per_run is 0: the RAON archives are off (root ADR-0514)");
    }
    Ok(Some(ProviderAcquisitionPlanLimits {
        max_files: Some(usize::try_from(max_files)?),
        new_bytes_budget: Some((budget / count).saturating_mul(max_files)),
    }))
}

/// The plan's RAON archives (the module's note).
#[derive(Debug)]
pub(crate) struct ArchivePlan {
    /// The releases the plan gives the task; none when its count is 0.
    pub(crate) releases: Vec<String>,
    /// Per source, the archives it lists, over how many editions, and how many Bronze lacks.
    pub(crate) by_source: Value,
    /// Every archive Bronze lacks, whatever the count.
    pub(crate) lacking: Vec<LackedFile>,
}

/// The plan's RAON archives (the module's note): the releases it gives the task, per source the archives it lists,
/// and every archive Bronze lacks.
///
/// # Errors
/// The catalog's limits are missing, the listing or the ledger cannot be read, or the archives are past the budget.
pub(crate) async fn plan_archives(
    sweep: &Sweep,
    inventory: &Path,
    database_url: &str,
) -> anyhow::Result<ArchivePlan> {
    let block = &sweep.catalog["daily_collections"][&sweep.collection];
    let attended = settings::one(&format!("{PREFIX}_MAX_TASK_FILES"))?;
    let limits = limits(block, attended.as_deref())?;
    let lacked = selection_archives_bronze_lacks(inventory, database_url).await?;
    let listed = read_json(inventory)?;
    let editions = archive_editions(&listed, &lacked.evidence);
    let Some(limits) = limits else {
        return Ok(ArchivePlan {
            releases: Vec::new(),
            by_source: editions,
            lacking: lacked.lacking,
        });
    };
    let evidence = sweep.steps.path("raon-evidence.json");
    std::fs::write(&evidence, serde_json::to_vec(&lacked.evidence)?)
        .with_context(|| format!("failed to write {}", evidence.display()))?;
    let report =
        compile_provider_acquisition_plan_report(&read_blocked_file_rows(&evidence)?, limits)?;
    println!(
        "{SUMMARY} {}",
        json!({"status": report.status, "candidates": report.candidate_count, "planned": report.job_count,
               "listed_bytes": report.listed_bytes_total, "archives_by_source": editions})
    );
    if report.status != "ready" {
        bail!(
            "the {} planned RAON archives list {} bytes, past the budget of {:?} (root ADR-0170)",
            report.job_count,
            report.listed_bytes_total,
            report.new_bytes_budget
        );
    }
    let releases = releases_by_file(&listed);
    let planned = report
        .jobs
        .iter()
        .map(|job| {
            releases
                .get(&(job.download_ds_id.clone(), job.file_no.clone()))
                .cloned()
                .with_context(|| {
                    format!(
                        "the listing names no release of the planned archive {}",
                        job.provider_file_id
                    )
                })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(ArchivePlan {
        releases: planned,
        by_source: editions,
        lacking: lacked.lacking,
    })
}

/// The download path's evidence of a run that held some archives (`lacked`'s reports other than deferred), planned the
/// rest (`plan`) and ran the batch on them (exit status `exit`, its summary `batch`): a planned archive the batch
/// committed `succeeded` with its Bronze key and listed size (what left AWS for R2), any other failed.
fn archive_evidence(
    lacked: &Value,
    plan: &ProviderAcquisitionPlanReport,
    exit: i32,
    batch: Option<&Value>,
) -> Value {
    let mut files = lacked["selection_archives"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|report| report["status"] != DEFERRED)
        .cloned()
        .collect::<Vec<_>>();
    let results = batch
        .and_then(|batch| batch["results"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|result| Some((result["provider_file_id"].as_str()?, result)))
        .collect::<BTreeMap<_, _>>();
    for job in &plan.jobs {
        let result = results.get(job.provider_file_id.as_str());
        let committed = result.is_some_and(|result| result["status"] == "committed");
        let error = match (batch, result) {
            (_, Some(_)) if committed => Value::Null,
            (_, Some(result)) => json!(result["error_kind"]
                .as_str()
                .or_else(|| result["status"].as_str())
                .unwrap_or("failed")),
            (Some(_), None) => json!("the RAON batch did not report it"),
            (None, None) => json!(format!("the RAON batch exited {exit} and wrote no summary")),
        };
        files.push(json!({
            "source_slug": job.source_slug,
            "download_ds_id": job.download_ds_id,
            "file_no": job.file_no,
            "status": if committed { "succeeded" } else { "failed" },
            "object_key": result.and_then(|result| result["bronze_object_key"].as_str()),
            "size_bytes": job.listed_bytes,
            "error_message": error,
        }));
    }
    json!({ "files": files })
}

/// The names of this command's environment the worker's batch reads, the only ones it passes on (W123m, a security
/// review of #1960, which gave this command the task's whole environment): `raon-batch-entrypoint.sh`'s options, the
/// image's and Python's, `raon_batch.py`'s V-World login (the naming contract's names) and requests, and the Bronze
/// write and ledger of the `import-provider-acquisition-landing` it runs per file, whose writer pair renews through
/// `..._CREDENTIAL_PROCESS`: the lane's vend alias asked as the task's role (ECS's container credentials). Not the
/// lane's reader pair, its `{PREFIX}_*` settings, Dagster's or the Pipes session's: only this command reports to the
/// run, and a child's outcome line would end its session. The vendor's agent gets none of these: it runs in a
/// container of its own, under `env -i` (`raon-agent-entrypoint.sh`, W123o).
fn batch_environment_names() -> anyhow::Result<Vec<&'static str>> {
    use foundation_publisher_collection::vworld_credentials::{
        vworld_password_name, vworld_username_name,
    };
    use foundation_publisher_core::runtime_environment::{
        EXECUTION_CONTEXT_ENV, PRELAUNCH_SHARED_ENV, RUNTIME_ENVIRONMENT_ENV,
    };
    let mut names = vec![
        "PATH",
        "HOME",
        "LANG",
        "LC_ALL",
        "TZ",
        "PYTHONUNBUFFERED",
        "PLAYWRIGHT_BROWSERS_PATH",
        "DISPLAY",
        "RAON_AGENT_BOOT_TIMEOUT_SECONDS",
        vworld_username_name()?,
        vworld_password_name()?,
        foundation_shared_kernel::settings::names::VWORLD_DATASET_COOKIE_HEADER,
        foundation_shared_kernel::settings::names::VWORLD_USER_AGENT,
        foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_USER_AGENT,
        RUNTIME_ENVIRONMENT_ENV,
        EXECUTION_CONTEXT_ENV,
        PRELAUNCH_SHARED_ENV,
        foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_STAGING_DIR,
        foundation_shared_kernel::settings::names::BRONZE_OBJECT_STORAGE_DRIVER,
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ACCOUNT_ID,
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ENDPOINT,
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET,
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_REGION,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_ACCESS_KEY_ID,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SECRET_ACCESS_KEY,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SESSION_TOKEN,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_CREDENTIAL_PROCESS,
        "DATABASE_URL",
        "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
        "AWS_REGION",
        "AWS_DEFAULT_REGION",
    ];
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

/// Of `parent`, the variables the worker's batch gets: those `batch_environment_names` names.
fn batch_environment(
    parent: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> anyhow::Result<Vec<(std::ffi::OsString, std::ffi::OsString)>> {
    let names = batch_environment_names()?;
    Ok(parent
        .into_iter()
        .filter(|(name, _)| name.to_str().is_some_and(|name| names.contains(&name)))
        .collect())
}

/// Runs the worker's batch on `plan`, its files staged under `output_root`, in an environment of only
/// [`batch_environment`]'s variables; its exit status.
async fn run_batch(
    entrypoint: &Path,
    plan: &Path,
    output_root: &Path,
    batch_id: &str,
) -> anyhow::Result<i32> {
    let mut batch = tokio::process::Command::new(entrypoint);
    batch
        .env_clear()
        .envs(batch_environment(
            batch_environment_names()?
                .into_iter()
                .filter_map(|name| Some((name.into(), settings::one(name).ok()??.into()))),
        )?)
        .env("BATCH_ID", batch_id)
        .env("PROVIDER_ACQUISITION_SELECTION_JSON", plan)
        .env("PROVIDER_ACQUISITION_OUTPUT_ROOT", output_root);
    let status = batch
        .status()
        .await
        .with_context(|| format!("failed to start the RAON batch {}", entrypoint.display()))?;
    status
        .code()
        .context("the RAON batch was stopped by a signal")
}

/// Collects the RAON archives of the cut inventory `cut` through the worker's batch: each release's result and the
/// sources of those Bronze holds, as the download path's collection gives them (never `None`: the batch has no
/// refused-account exit).
///
/// # Errors
/// The ledger cannot be read, or the batch cannot be started.
pub(crate) async fn ingest_archives(
    sweep: &Sweep,
    cut: &Value,
    pool: &PgPool,
    database_url: &str,
) -> anyhow::Result<Option<(Map<String, Value>, BTreeSet<String>)>> {
    let started = Instant::now();
    let (selected, evidence_path, plan_path, output_root) = (
        sweep.steps.path("raon-releases.json"),
        sweep.steps.path("raon-evidence.json"),
        sweep.steps.path("raon-plan.json"),
        sweep.steps.path("batch"),
    );
    std::fs::write(&selected, serde_json::to_vec(cut)?)
        .with_context(|| format!("failed to write {}", selected.display()))?;
    let lacked = selection_archives_bronze_lacks(&selected, database_url)
        .await?
        .evidence;
    std::fs::write(&evidence_path, serde_json::to_vec(&lacked)?)
        .with_context(|| format!("failed to write {}", evidence_path.display()))?;
    // The run's partitions are what the plan limited: this run takes every one Bronze lacks.
    let unlimited = ProviderAcquisitionPlanLimits {
        max_files: None,
        new_bytes_budget: None,
    };
    let plan = compile_provider_acquisition_plan_report(
        &read_blocked_file_rows(&evidence_path)?,
        unlimited,
    )?;
    let (exit, batch) = if plan.job_count == 0 {
        (0, None)
    } else {
        std::fs::write(&plan_path, serde_json::to_vec(&plan)?)
            .with_context(|| format!("failed to write {}", plan_path.display()))?;
        let entrypoint = settings::required(&format!("{PREFIX}_BATCH_ENTRYPOINT"))?;
        let batch_id = format!("raon-{}", chrono::Utc::now().format("%Y%m%dT%H%M%SZ"));
        let exit = run_batch(Path::new(&entrypoint), &plan_path, &output_root, &batch_id).await?;
        (
            exit,
            read_json(&output_root.join(&batch_id).join("summary.json")).ok(),
        )
    };
    let evidence = archive_evidence(&lacked, &plan, exit, batch.as_ref());
    let landed = evidence["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|file| file["status"] == "succeeded");
    let (committed, landed_bytes) = landed.fold((0_u64, 0_u64), |(count, bytes), file| {
        (count + 1, bytes + file["size_bytes"].as_u64().unwrap_or(0))
    });
    println!(
        "{SUMMARY} {}",
        json!({"planned": plan.job_count, "listed_bytes": plan.listed_bytes_total, "committed": committed,
               "landed_bytes": landed_bytes, "batch_exit": exit, "seconds": started.elapsed().as_secs()})
    );
    let checksums = ledger_checksums(pool, &evidence).await?;
    Ok(Some(release_results(
        cut,
        &evidence,
        &checksums,
        &format!("the RAON batch exited {exit} and did not report the release"),
    )))
}

/// `collect-vworld-raon-archives`: the sweep's files run of the archives its partitions name (the module's note).
///
/// # Errors
/// As the sweep's files run.
pub async fn run() -> anyhow::Result<()> {
    run_files_with(Ingest::Raon).await
}

#[cfg(test)]
mod tests;
