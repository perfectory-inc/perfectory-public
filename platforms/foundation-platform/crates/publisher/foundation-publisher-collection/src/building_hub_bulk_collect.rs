//! `collect-building-hub-bulk`: one hub.go.kr bulk collection job, in one command.
//!
//! An endpoint of the catalog that names its `own_job` is collected by that job alone, beside the
//! daily sweep that collects the rest (W109g root switch PR-A G1(a), coordinator 2026-12-02): the
//! job's host unit and its AWS lane (`config/aws-platform.contract.json` `collect.lanes`, root
//! ADR-0616 §7 overlap) both run this command. A lane runs one command, so this is the sweep's two
//! HUB steps and the member measurement the host runs apart (`bronze-object-members.sh`), for the
//! job's sources only:
//!
//! 1. the plan, with `FOUNDATION_PLATFORM_BUILDING_HUB_BULK_JOB` naming the job (the plan keeps
//!    that job's endpoints, after it checked every provider item is covered);
//! 2. the ingest of the plan's files into Bronze, content-addressed, a file Bronze holds skipped;
//! 3. the members of the plan's sources' unmeasured ZIPs (`bronze_object_members::run_with`), read
//!    with the lakehouse writer's keys the run already holds (on AWS the lane's own vended keys,
//!    refreshed by its credential process), never a separate reader pair.
//!
//! The plan and the evidence default to `..._OUTPUT_DIR/plan.json` and `evidence.json`. The last
//! line is `foundation-job-outcome changed` when a new object landed, else `unchanged`.

use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use anyhow::{bail, Context};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::ledger_pool;
use serde_json::json;

use crate::bronze_object_members::{self, RunConfig};
use crate::building_hub_bulk_collection_plan::{
    write_plan, BuildingHubBulkCollectionPlanConfig, JOB_ENV,
};
use crate::building_hub_bulk_ingest::{run_collection_with, BuildingHubBulkCollectionIngestConfig};
use crate::public_data_control_support::{optional_env_value, required_env_value};

const PREFIX: &str = "FOUNDATION_PLATFORM_BUILDING_HUB_BULK";
const SUMMARY: &str = "building-hub-bulk-collect-json";

/// The command.
///
/// # Errors
/// The job is not set, the plan, the ingest or the measurement fails, or an object could not be
/// read for its members (recorded as failed and retried by the next run).
pub async fn run() -> anyhow::Result<()> {
    let job = required_env_value(JOB_ENV)?;
    let output = PathBuf::from(required_env_value(&format!("{PREFIX}_OUTPUT_DIR"))?);
    std::fs::create_dir_all(&output)
        .with_context(|| format!("failed to create {}", output.display()))?;

    let mut plan_config = BuildingHubBulkCollectionPlanConfig::from_env();
    plan_config.job = Some(job.clone());
    if optional_env_value(&format!("{PREFIX}_COLLECTION_PLAN_PATH"))?.is_none() {
        plan_config.output_path = output.join("plan.json");
    }
    let plan = write_plan(&plan_config).await?;
    let sources = plan
        .jobs
        .iter()
        .map(|planned| planned.source_slug.as_str())
        .collect::<BTreeSet<_>>();
    if plan.jobs.is_empty() {
        println!(
            "{SUMMARY} {}",
            json!({"job": job, "files": 0, "status": "the provider lists no file of the job"})
        );
        foundation_publisher_core::pipes::outcome("unchanged", None);
        return Ok(());
    }

    let mut ingest_config = BuildingHubBulkCollectionIngestConfig::from_env()?;
    ingest_config.plan_path.clone_from(&plan_config.output_path);
    if optional_env_value(&format!("{PREFIX}_COLLECTION_EVIDENCE_PATH"))?.is_none() {
        ingest_config.evidence_path = output.join("evidence.json");
    }
    let landed = run_collection_with(&ingest_config).await?;

    let members = if landed.live_write {
        let config = RunConfig::for_sources(sources.iter().copied())?;
        // The member measurement records config.concurrency objects at a time.
        let pool = ledger_pool::connect_concurrent(
            &required_env_value("DATABASE_URL")?,
            config.concurrency,
        )
        .await
        .context("cannot connect to the Foundation database")?;
        let storage = R2ObjectStorage::from_env()
            .context("cannot configure the lakehouse for the member measurement")?;
        let summary = bronze_object_members::run_with(&pool, Arc::new(storage), &config).await?;
        if summary.failed > 0 {
            bail!(
                "{} Bronze objects of {job} could not be read for their members; recorded as failed, retried next run",
                summary.failed
            );
        }
        Some(json!({"selected": summary.selected, "zip": summary.zip, "members": summary.members}))
    } else {
        None
    };
    println!(
        "{SUMMARY} {}",
        json!({
            "job": job,
            "sources": sources,
            "files": landed.selected,
            "landed": landed.succeeded,
            "held": landed.skipped,
            "live_write": landed.live_write,
            "measured": members,
        })
    );
    foundation_publisher_core::pipes::outcome(
        if landed.succeeded > 0 {
            "changed"
        } else {
            "unchanged"
        },
        None,
    );
    Ok(())
}
