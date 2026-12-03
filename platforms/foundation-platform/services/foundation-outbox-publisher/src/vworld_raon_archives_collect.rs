//! The V-World RAON selection archives as their AWS lane collects them (root ADR-0170, ADR-0514; the host's
//! `scripts/ops/raon-large-files.sh`, moved by W123h, coordinator 2026-12-03): `collect-vworld-raon-archives`, run in
//! the lane's own x86 task, because the vendor's RAON K agent is amd64 only (`config/aws-platform.contract.json`
//! names that one exception to Graviton). With `FOUNDATION_PLATFORM_VWORLD_RAON_ARCHIVES_DAILY_COLLECTION` naming the
//! catalog's daily collection (`source_sweep`, whose block holds the limits):
//!
//! 1. the collection's endpoints, listed as the V-World sweep lists them (`vworld_dataset_sweep_collect::Sweep`);
//! 2. until the ledger holds the host's rows of the archives' sources it says it waits for their import
//!    (`ledger_pool::awaiting_import`), as the sweep does;
//! 3. the archives Bronze lacks (`selection_archives_bronze_lacks`, the download path's held check), newest provider
//!    update first, the catalog's `selection_archive_max_files_per_run` of them (`..._MAX_FILES` for one attended
//!    run), refused whole past its `selection_archive_new_bytes_budget` (`provider_acquisition_plan`);
//! 4. the worker's batch (`..._BATCH_ENTRYPOINT`): it starts the display and the agent, and each file it receives
//!    lands content-addressed through this binary's `import-provider-acquisition-landing`;
//! 5. its summary line (`vworld-raon-archives-json`) and outcome: changed when the plan's files landed, unchanged
//!    when Bronze lacked none; a planned file that did not land fails the run after the summary.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

use anyhow::{bail, Context};
use foundation_publisher_collection::provider_acquisition_plan::{
    compile_provider_acquisition_plan_report, parse_max_files, read_blocked_file_rows,
    ProviderAcquisitionPlanLimits,
};
use foundation_publisher_collection::vworld_dataset_file_ingest::selection_archives_bronze_lacks;
use foundation_publisher_core::{ledger_pool, pipes};
use serde_json::{json, Value};

use crate::public_data_control_support::{optional_env_value, required_env_value};
use crate::vworld_dataset_sweep_collect::{read_json, waiting, Sweep};

const PREFIX: &str = "FOUNDATION_PLATFORM_VWORLD_RAON_ARCHIVES";
const SUMMARY: &str = "vworld-raon-archives-json";

/// The sources of the inventory's jobs that list a RAON selection archive: the ones whose host ledger rows the lane
/// waits for.
fn archive_sources(inventory: &Value) -> BTreeSet<String> {
    inventory["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|job| {
            job["files"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|file| file["download_kind"] == "selection_archive")
        })
        .filter_map(|job| job["source_slug"].as_str().map(str::to_owned))
        .collect()
}

/// Per source of the listing's RAON archives: how many it lists, over how many editions (`base_ym`), and how many
/// Bronze lacks (`lacked`'s `deferred_selection_archive` reports). A source listed in one edition is one the provider
/// keeps only at its latest, whose older editions only an earlier run could have landed (coordinator 2026-12-03).
fn archive_editions(inventory: &Value, lacked: &Value) -> Value {
    let missing = lacked["selection_archives"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|report| report["status"] == "deferred_selection_archive")
        .filter_map(|report| {
            Some((
                report["source_slug"].as_str()?,
                report["download_ds_id"].as_str()?,
                report["file_no"].as_str()?,
            ))
        })
        .collect::<BTreeSet<_>>();
    let mut sources = serde_json::Map::new();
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

/// One run's limits: the catalog's file count (or an attended run's `max_files`) and byte budget.
fn limits(block: &Value, max_files: Option<&str>) -> anyhow::Result<ProviderAcquisitionPlanLimits> {
    let budget = block["selection_archive_new_bytes_budget"]
        .as_u64()
        .context("the catalog's daily collection names no selection_archive_new_bytes_budget")?;
    let max_files = match max_files {
        Some(raw) => parse_max_files(raw)?,
        None => usize::try_from(
            block["selection_archive_max_files_per_run"]
                .as_u64()
                .context(
                    "the catalog's daily collection names no selection_archive_max_files_per_run",
                )?,
        )?,
    };
    Ok(ProviderAcquisitionPlanLimits {
        max_files: Some(max_files),
        new_bytes_budget: Some(budget),
    })
}

/// What a run that planned `plan` and ran the batch (exit status `exit`, its summary `batch`) reports: the summary,
/// and the outcome word or why the run failed. The bytes landed are the listed sizes of the files the batch
/// committed (what left AWS for R2).
fn verdict(
    plan: &Value,
    exit: i32,
    batch: Option<&Value>,
) -> (Value, Result<&'static str, String>) {
    let planned = plan["job_count"].as_u64().unwrap_or(0);
    let mut summary = json!({
        "status": plan["status"],
        "candidates": plan["candidate_count"],
        "planned": planned,
        "listed_bytes": plan["listed_bytes_total"],
        "batch_exit": exit,
    });
    let Some(batch) = batch else {
        return (
            summary,
            Err(format!("the batch exited {exit} and wrote no summary")),
        );
    };
    let listed = plan["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|job| {
            Some((
                job["provider_file_id"].as_str()?,
                job["listed_bytes"].as_u64()?,
            ))
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let files = batch["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|result| {
            json!({
                "source_slug": result["source_slug"],
                "provider_file_id": result["provider_file_id"],
                "status": result["status"],
                "bronze_object_key": result["bronze_object_key"],
                "error_kind": result["error_kind"],
            })
        })
        .collect::<Vec<_>>();
    let committed = batch["committed_count"].as_u64().unwrap_or(0);
    let failed = batch["failed_count"].as_u64().unwrap_or(0);
    let landed_bytes = files
        .iter()
        .filter(|file| file["status"] == "committed")
        .filter_map(|file| listed.get(file["provider_file_id"].as_str()?))
        .sum::<u64>();
    summary["committed"] = json!(committed);
    summary["failed"] = json!(failed);
    summary["landed_bytes"] = json!(landed_bytes);
    summary["files"] = json!(files);
    if exit == 0 && failed == 0 && committed == planned {
        (summary, Ok("changed"))
    } else {
        let why = format!("{committed} of {planned} planned archives landed, {failed} failed, the batch exited {exit}");
        (summary, Err(why))
    }
}

/// Runs the worker's batch on `plan`, its files staged under `output_root`; its exit status.
async fn run_batch(
    entrypoint: &Path,
    plan: &Path,
    output_root: &Path,
    batch_id: &str,
) -> anyhow::Result<i32> {
    let mut batch = tokio::process::Command::new(entrypoint);
    batch
        .env("BATCH_ID", batch_id)
        .env("PROVIDER_ACQUISITION_SELECTION_JSON", plan)
        .env("PROVIDER_ACQUISITION_OUTPUT_ROOT", output_root);
    // Only this command reports to the run: a child's outcome line would end its session.
    for name in pipes::BOOTSTRAP_ENV {
        batch.env_remove(name);
    }
    let status = batch
        .status()
        .await
        .with_context(|| format!("failed to start the RAON batch {}", entrypoint.display()))?;
    status
        .code()
        .context("the RAON batch was stopped by a signal")
}

/// `collect-vworld-raon-archives`: the module's steps.
///
/// # Errors
/// A setting is missing, a provider step fails, the ledger cannot be read, the plan is past its budget, or a planned
/// archive did not land.
pub async fn run() -> anyhow::Result<()> {
    let started = Instant::now();
    let sweep = Sweep::from_env(PREFIX)?;
    sweep.sources()?;
    let block = sweep.catalog["daily_collections"][&sweep.collection].clone();
    let limits = limits(
        &block,
        optional_env_value(&format!("{PREFIX}_MAX_FILES"))?.as_deref(),
    )?;
    let entrypoint = required_env_value(&format!("{PREFIX}_BATCH_ENTRYPOINT"))?;
    let inventory = sweep.inventory().await?;
    let database_url = required_env_value("DATABASE_URL")?;
    let pool = ledger_pool::connect(&database_url)
        .await
        .context("cannot connect to the Foundation database")?;
    let outstanding =
        ledger_pool::awaiting_import(&pool, &archive_sources(&read_json(&inventory)?)).await;
    pool.close().await;
    if let Some(outstanding) = outstanding? {
        waiting(&outstanding);
        return Ok(());
    }
    let evidence = sweep.steps.path("raon-evidence.json");
    let lacked = selection_archives_bronze_lacks(&inventory, &database_url).await?;
    std::fs::write(&evidence, serde_json::to_vec(&lacked)?)
        .with_context(|| format!("failed to write {}", evidence.display()))?;
    let report =
        compile_provider_acquisition_plan_report(&read_blocked_file_rows(&evidence)?, limits)?;
    let plan = serde_json::to_value(&report)?;
    let editions = archive_editions(&read_json(&inventory)?, &lacked);
    if report.status != "ready" {
        let (mut summary, _) = verdict(&plan, 0, None);
        summary["archives_by_source"] = editions;
        println!("{SUMMARY} {summary}");
        bail!(
            "the {} planned archives list {} bytes, past the budget of {:?} (root ADR-0170)",
            report.job_count,
            report.listed_bytes_total,
            report.new_bytes_budget
        );
    }
    if report.job_count == 0 {
        let summary = json!({"status": "nothing-to-fetch", "candidates": report.candidate_count, "planned": 0,
                             "archives_by_source": editions});
        println!("{SUMMARY} {summary}");
        pipes::outcome("unchanged", Some(&summary));
        return Ok(());
    }
    let plan_path = sweep.steps.path("raon-plan.json");
    std::fs::write(&plan_path, serde_json::to_vec(&plan)?)
        .with_context(|| format!("failed to write {}", plan_path.display()))?;
    let batch_id = format!("raon-{}", chrono::Utc::now().format("%Y%m%dT%H%M%SZ"));
    let output_root = sweep.steps.path("batch");
    let exit = run_batch(Path::new(&entrypoint), &plan_path, &output_root, &batch_id).await?;
    let batch = read_json(&output_root.join(&batch_id).join("summary.json")).ok();
    let (mut summary, word) = verdict(&plan, exit, batch.as_ref());
    summary["seconds"] = json!(started.elapsed().as_secs());
    summary["archives_by_source"] = editions;
    println!("{SUMMARY} {summary}");
    match word {
        Ok(word) => {
            pipes::outcome(word, Some(&summary));
            Ok(())
        }
        Err(why) => bail!("the RAON lane failed: {why}"),
    }
}

#[cfg(test)]
mod tests;
