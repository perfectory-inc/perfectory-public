//! `load-industrial-land-sale-notice-silver`: the Silver half of the industrial land sale notice
//! lane (root ADR-0603).
//!
//! `run-industrial-land-sale-notice-silver` runs it after the plan fetched the
//! detail objects of the lane's three sources that the read table does not record. For each object,
//! oldest run first, `DuckDB` inside the publisher builds its rows
//! (`foundation_publisher_silver::industrial_land_sale_notice_stage`), the attachments compared with
//! the pass's rows (the head and what the objects before added). Then one Iceberg commit per table
//! records every object of the pass, even one with no row (root ADR-0559, ADR-0560, ADR-0631):
//! first the attachments the media store holds that are new or changed, to
//! `silver.industrial_land_sale_notice_attachment` (the index the media reconciler reads the store
//! through, root ADR-0387); then every read, to `silver.industrial_land_sale_notice_fetch_attempt`, whose
//! record the collector's next frontier and the next plan are decided from. A table is created by
//! its first commit. The last stdout line is `industrial-land-sale-notice-summary-json {json}`.
//!
//! `run-industrial-land-sale-notice-silver` is the lane's one command on AWS (config/aws-platform.contract.json
//! collect.lanes, root ADR-0624 A1, W109e): the plan (`plan-silver-load-objects`' own code, in this process,
//! with the lane contract's window and bound), then this load, then the late check, ending with the
//! `foundation-job-outcome` line. On the
//! Lakekeeper catalog the tables are the reconciler's (root ADR-0624 P8) and, before the commit of new or
//! changed attachment rows, the media keys they name are written under `control/media_index/` for the
//! host's media reconciler, which cannot reach the catalog (coordinator 2026-11-28).

use std::{path::Path, sync::Mutex};

use foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter;
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    industrial_land_sale_notice_stage::{
        detail_source_slugs, planned_objects, refuse_repeated, stage_object, ATTACHMENT_TABLE,
        CHANGED_ATTACHMENTS, FETCH_ATTEMPT_TABLE, READS,
    },
};
use serde_json::{json, Value};

use crate::public_data_control_support::required_env_value;
use crate::silver_load_lane::{contract, index_delta_store, locked, TablePass};

const PLAN_DIR_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_LAND_SALE_NOTICE_PLAN_DIR";
/// The lane's work directory on AWS (collect_lane.py gives `<env_prefix>_OUTPUT_DIR`).
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_LAND_SALE_NOTICE_SILVER_OUTPUT_DIR";

/// Loads every planned object of the plan in `PLAN_DIR` and prints the summary line.
pub(crate) async fn run() -> anyhow::Result<()> {
    load(Path::new(&required_env_value(PLAN_DIR_ENV)?)).await
}

/// The lane's command (`silver_load_lane::run_passes`): plan, load, late check, outcome line, in passes of the
/// contract's `max_objects` until nothing is owed.
///
/// # Errors
/// As `run_passes`.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let (window_days, max_objects) = crate::silver_load_lane::silver_load_settings(
        crate::industrial_land_sale_notice_collect::CONTRACT_JSON,
        "industrial-land-sale-notice.contract.json",
    )?;
    let slugs = detail_source_slugs()?;
    let lane = crate::silver_load_lane::LanePlan {
        name: "industrial-land-sale-notice-silver",
        sources: vec![crate::silver_load_lane::PlanSource {
            table: FETCH_ATTEMPT_TABLE.to_owned(),
            slugs: slugs.to_vec(),
            window_days,
            max_objects,
        }],
        work: Path::new(&required_env_value(LANE_OUTPUT_ENV)?).join("details"),
        always_load: false,
    };
    // A pass that loaded objects changed the tables (their commits record them).
    crate::silver_load_lane::run_passes(&lane, |plan_dir| async move {
        load(&plan_dir).await.map(|()| true)
    })
    .await
}

/// Loads every object of the plan in `plan_dir` and prints the summary line.
async fn load(plan_dir: &Path) -> anyhow::Result<()> {
    let objects = planned_objects(plan_dir, &detail_source_slugs()?)?;
    refuse_repeated(&objects)?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // Both tables are born on their first commit (root ADR-0564 §1): the lake migration leaves an
    // absent table to the load that makes it.
    for table in [ATTACHMENT_TABLE, FETCH_ATTEMPT_TABLE] {
        committer.create_table_if_absent(contract(table)?).await?;
    }
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        plan_dir,
        &LakehouseRead::from_env()?,
    )?);
    let attachment_contract = contract(ATTACHMENT_TABLE)?;
    let mut attachments = TablePass::open(&catalog, &stage, attachment_contract, true).await?;
    let mut reads =
        TablePass::open(&catalog, &stage, contract(FETCH_ATTEMPT_TABLE)?, false).await?;
    let ingested_at = chrono::Utc::now();
    let mut loaded = Vec::with_capacity(objects.len());
    for object in &objects {
        let staged = stage_object(
            &*locked(&stage)?,
            attachment_contract,
            object,
            attachments.current(),
            ingested_at,
        )?;
        let unit = [object.object_key.clone()];
        attachments.add(&stage, &unit, Some(CHANGED_ATTACHMENTS))?;
        reads.add(&stage, &unit, Some(READS))?;
        loaded.push(json!({
            "object": object.object_key,
            "reads": staged.reads,
            "attachments": staged.attachments,
            "attachment_appended_rows": staged.changed_attachments,
        }));
    }
    let attachments = attachments
        .commit(
            &committer,
            &stage,
            index_delta_store(ATTACHMENT_TABLE)?.as_ref(),
        )
        .await?;
    let reads = reads.commit(&committer, &stage, None).await?;
    drop(stage);
    let summary: Value = json!({
        "job": "load-industrial-land-sale-notice-silver",
        "engine": "duckdb",
        "status": "loaded",
        "objects": loaded,
        "attachment_appended": attachments.appended,
        "read_appended": reads.appended,
        "read_recorded_objects": reads.objects,
    });
    println!("industrial-land-sale-notice-summary-json {summary}");
    Ok(())
}
