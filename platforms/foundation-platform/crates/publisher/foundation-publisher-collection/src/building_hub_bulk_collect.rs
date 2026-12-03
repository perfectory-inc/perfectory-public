//! The hub.go.kr bulk collection of one job, as the job's AWS lane runs it: two commands, whose
//! files are the lane's Dagster partitions (root ADR-0623, 2026-12-03 W101e note; they replace the
//! JobBus's lease and attempts).
//!
//! An endpoint of the catalog that names its `own_job` is collected by that job alone, beside the
//! daily sweep that collects the rest (W109g root switch PR-A G1(a), coordinator 2026-12-02). With
//! `FOUNDATION_PLATFORM_BUILDING_HUB_BULK_JOB` naming the job:
//!
//! - `collect-building-hub-bulk`, the lane's run at its beat: the plan (the job's endpoints, after
//!   it checked every provider item is covered). It writes no object; its outcome's summary lists the
//!   plan's files, which the step adds as the lane's dynamic partitions (aws/definitions.py). Until
//!   the ledger holds the host's rows of the plan's sources it says it waits for their import
//!   (`ledger_pool::awaiting_import`) and lists nothing, so no file the host holds is collected again.
//! - `collect-building-hub-files`, the run of the partitions Dagster starts once they are added:
//!   the plan again, then the files `FOUNDATION_PLATFORM_BUILDING_HUB_BULK_FILE_IDS` names (comma
//!   separated) into Bronze, content-addressed, a file Bronze holds skipped, then the members of the
//!   job's sources' unmeasured ZIPs (`bronze_object_members::run_with`), read with the lakehouse
//!   writer's keys the run already holds. Its outcome's summary has each named file's result
//!   (`files`), a file the provider no longer lists failed, and the member measurement's
//!   (`measured`); the step records each file as its partition and fails the run when one failed.
//!
//! The plan and the evidence default to `..._OUTPUT_DIR/plan.json` and `evidence.json`. The files
//! command's last line is `foundation-job-outcome changed` when a new object landed, else
//! `unchanged`.

use std::{collections::BTreeSet, path::Path, path::PathBuf, sync::Arc};

use anyhow::{bail, Context};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::ledger_pool::{self, LedgerDatabase};
use foundation_shared_kernel::settings::{self, non_blank};
use serde_json::{json, Map, Value};

use crate::bronze_object_members::{self, RunConfig};
use crate::building_hub_bulk_collection_plan::{
    write_plan, BuildingHubBulkCollectionPlanConfig, BuildingHubBulkCollectionPlanReport, JOB_ENV,
};
use crate::building_hub_bulk_ingest::{
    run_collection_with, BuildingHubBulkCollectionIngestConfig,
    BuildingHubBulkCollectionJobEvidence,
};

/// The settings of the HUB bulk lane's two commands (root ADR-0410 R1).
///
/// The plan and the ingest read their own beside them.
#[derive(clap::Args, Clone, Debug)]
pub struct CollectSettings {
    #[arg(long = "building-hub-bulk-job", env = JOB_ENV, value_parser = non_blank)]
    job: String,
    #[arg(long = "building-hub-bulk-output-dir", env = "FOUNDATION_PLATFORM_BUILDING_HUB_BULK_OUTPUT_DIR", value_parser = non_blank)]
    output_dir: String,
    #[arg(long = "building-hub-bulk-collection-plan-path", env = "FOUNDATION_PLATFORM_BUILDING_HUB_BULK_COLLECTION_PLAN_PATH", value_parser = non_blank)]
    plan_path: Option<String>,
    #[arg(long = "building-hub-bulk-collection-evidence-path", env = "FOUNDATION_PLATFORM_BUILDING_HUB_BULK_COLLECTION_EVIDENCE_PATH", value_parser = non_blank)]
    evidence_path: Option<String>,
    #[arg(long = "building-hub-bulk-file-ids", env = "FOUNDATION_PLATFORM_BUILDING_HUB_BULK_FILE_IDS", value_parser = non_blank)]
    file_ids: Option<String>,
    #[command(flatten)]
    database: LedgerDatabase,
}
const SUMMARY: &str = "building-hub-bulk-collect-json";
/// What a file the provider no longer lists reports.
const UNLISTED: &str = "the provider no longer lists the file";

/// The plan of the job, at `..._OUTPUT_DIR/plan.json` unless the plan path is set.
async fn job_plan(
    given: &CollectSettings,
    output: &Path,
) -> anyhow::Result<(BuildingHubBulkCollectionPlanReport, PathBuf)> {
    std::fs::create_dir_all(output)
        .with_context(|| format!("failed to create {}", output.display()))?;
    let mut config = BuildingHubBulkCollectionPlanConfig::from_env()?;
    config.job = Some(given.job.clone());
    if given.plan_path.is_none() {
        config.output_path = output.join("plan.json");
    }
    let plan = write_plan(&config).await?;
    Ok((plan, config.output_path))
}

/// `collect-building-hub-bulk`: the plan, whose files the step adds as the lane's partitions.
///
/// # Errors
/// The job is not set or the plan fails.
pub async fn run() -> anyhow::Result<()> {
    let given: CollectSettings = settings::load()?;
    let job = given.job.clone();
    let (plan, _) = job_plan(&given, Path::new(&given.output_dir)).await?;
    let sources = plan
        .jobs
        .iter()
        .map(|planned| planned.source_slug.clone())
        .collect::<BTreeSet<_>>();
    if !sources.is_empty() {
        let pool = ledger_pool::connect(given.database.url()?)
            .await
            .context("cannot connect to the Foundation database")?;
        let waiting = ledger_pool::awaiting_import(&pool, &sources).await?;
        pool.close().await;
        if let Some(waiting) = waiting {
            foundation_publisher_core::pipes::not_ready(&waiting);
            foundation_publisher_core::pipes::outcome("waiting", None);
            return Ok(());
        }
    }
    let files = plan
        .jobs
        .iter()
        .map(|planned| planned.provider_file_id.as_str())
        .collect::<Vec<_>>();
    let summary = json!({"job": job, "files": files});
    println!(
        "{SUMMARY} {}",
        json!({"job": job, "files": files.len(), "status": "planned"})
    );
    foundation_publisher_core::pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

/// The names in `raw`, a comma-separated list of provider file ids.
fn file_ids(raw: &str) -> anyhow::Result<BTreeSet<String>> {
    let ids = raw
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    if ids.is_empty() {
        bail!("FOUNDATION_PLATFORM_BUILDING_HUB_BULK_FILE_IDS names no file");
    }
    Ok(ids)
}

/// Each named file's result: its job's report, or failed when the plan does not list it.
fn file_results(
    wanted: &BTreeSet<String>,
    reports: &[BuildingHubBulkCollectionJobEvidence],
) -> Map<String, Value> {
    let mut files = wanted
        .iter()
        .map(|id| (id.clone(), json!({"status": "failed", "error": UNLISTED})))
        .collect::<Map<_, _>>();
    for report in reports {
        files.insert(
            report.provider_file_id.clone(),
            json!({
                "status": report.status,
                "object_key": report.object_key,
                "size_bytes": report.size_bytes,
                "checksum_sha256": report.checksum_sha256,
                "error": report.error_message,
            }),
        );
    }
    files
}

/// `collect-building-hub-files`: the files the run's partitions name, then the members of the
/// job's sources' new ZIPs.
///
/// # Errors
/// The job or the files are not named, the plan fails, or the ingest cannot run at all. A file
/// that failed is in the summary, not an error: the step fails the run for it.
pub async fn run_files() -> anyhow::Result<()> {
    let given: CollectSettings = settings::load()?;
    let job = given.job.clone();
    let wanted = file_ids(
        given
            .file_ids
            .as_deref()
            .context("FOUNDATION_PLATFORM_BUILDING_HUB_BULK_FILE_IDS is required")?,
    )?;
    let output = PathBuf::from(&given.output_dir);
    let (plan, plan_path) = job_plan(&given, &output).await?;
    let sources = plan
        .jobs
        .iter()
        .filter(|planned| wanted.contains(&planned.provider_file_id))
        .map(|planned| planned.source_slug.as_str())
        .collect::<BTreeSet<_>>();

    let mut config = BuildingHubBulkCollectionIngestConfig::from_env()?;
    config.plan_path = plan_path;
    if given.evidence_path.is_none() {
        config.evidence_path = output.join("evidence.json");
    }
    config.file_ids = Some(wanted.clone());
    let landed = if sources.is_empty() {
        None
    } else {
        Some(run_collection_with(&config).await?)
    };
    let reports = landed
        .as_ref()
        .map_or(&[][..], |landed| landed.jobs.as_slice());

    let measured = match &landed {
        Some(landed) if landed.live_write => {
            let members = RunConfig::for_sources(sources.iter().copied())?;
            // The member measurement records members.concurrency objects at a time.
            let pool = ledger_pool::connect_concurrent(given.database.url()?, members.concurrency)
                .await
                .context("cannot connect to the Foundation database")?;
            let storage = R2ObjectStorage::from_env()
                .context("cannot configure the lakehouse for the member measurement")?;
            let summary =
                bronze_object_members::run_with(&pool, Arc::new(storage), &members).await?;
            Some(json!({"selected": summary.selected, "zip": summary.zip,
                        "members": summary.members, "failed": summary.failed}))
        }
        _ => None,
    };
    let succeeded = landed.as_ref().map_or(0, |landed| landed.succeeded);
    let files = file_results(&wanted, reports);
    let failed = files
        .values()
        .filter(|file| file["status"] == "failed")
        .count();
    let summary = json!({
        "job": job,
        "sources": sources,
        "files": files,
        "live_write": landed.as_ref().is_some_and(|landed| landed.live_write),
        "measured": measured,
    });
    println!(
        "{SUMMARY} {}",
        json!({
            "job": job,
            "files": wanted.len(),
            "landed": succeeded,
            "held": landed.as_ref().map_or(0, |landed| landed.skipped),
            "failed": failed,
            "measured": summary["measured"],
        })
    );
    foundation_publisher_core::pipes::outcome(
        if succeeded > 0 {
            "changed"
        } else {
            "unchanged"
        },
        Some(&summary),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_named_files_are_a_set_and_none_is_refused() {
        assert_eq!(
            file_ids(" OPN2, OPN1,,OPN2 ").expect("named"),
            BTreeSet::from(["OPN1".to_owned(), "OPN2".to_owned()])
        );
        assert!(file_ids(" , ").is_err());
    }
}
