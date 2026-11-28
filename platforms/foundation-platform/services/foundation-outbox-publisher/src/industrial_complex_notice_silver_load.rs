//! `load-industrial-complex-notice-silver`: the Silver half of the ILIS notice lane (root ADR-0484).
//!
//! `industrial-complex-notice-silver-load.sh` runs it after `plan-silver-load-objects` fetched the
//! notice detail objects the read table does not record. For each object, oldest first, `DuckDB`
//! inside the publisher builds its rows (`foundation_publisher_silver::industrial_complex_notice_stage`)
//! and the publisher appends, each in one Iceberg commit that records the object even when it holds
//! no row (root ADR-0559, ADR-0560): first the attachments the media store holds that are new or
//! changed, to `silver.industrial_complex_notice_attachment`; then every read, to
//! `silver.industrial_complex_notice_detail`, whose record the next plan is decided from. A table is created by
//! its first commit. It was the Spark job `industryland_or_kr.py`. The last stdout line is
//! `industrial-complex-notice-summary-json {json}`, the one the Spark job printed.
//!
//! `run-industrial-complex-notice-silver` is the lane's one command on AWS (config/aws-platform.contract.json
//! collect.lanes, root ADR-0624 A1, W109f): the plan and this load in passes until nothing is owed, then the late
//! check (`silver_load_lane::run_passes`). On the Lakekeeper catalog the tables are the reconciler's (root ADR-0624
//! P8) and, before each commit of new or changed attachment rows, the media keys they name are written under
//! `control/media_index/` for the host's media reconciler (W109e).

use std::{path::Path, sync::Mutex};

use foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter;
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    industrial_complex_notice_stage::{
        notice_source, planned_objects, refuse_repeated, stage_object, ATTACHMENT_TABLE,
        CHANGED_ATTACHMENTS, DETAIL_TABLE,
    },
};
use serde_json::{json, Value};

use crate::public_data_control_support::required_env_value;
use crate::silver_load_lane::{
    append, contract, head, index_delta_store, locked, write_index_delta,
};

const PLAN_DIR_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_NOTICE_PLAN_DIR";
/// The lane's work directory on AWS (collect_lane.py gives `<env_prefix>_OUTPUT_DIR`).
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_NOTICE_SILVER_OUTPUT_DIR";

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
        crate::industrial_complex_notice_collect::CONTRACT_JSON,
        "industryland-or-kr.contract.json",
    )?;
    let slugs = [notice_source()?.source_slug];
    let lane = crate::silver_load_lane::LanePlan {
        name: "industrial-complex-notice-silver",
        table: DETAIL_TABLE,
        slugs: &slugs,
        window_days,
        max_objects,
        work: Path::new(&required_env_value(LANE_OUTPUT_ENV)?).join("details"),
    };
    crate::silver_load_lane::run_passes(&lane, |plan_dir| async move { load(&plan_dir).await })
        .await
}

/// Loads every object of the plan in `plan_dir` and prints the summary line.
async fn load(plan_dir: &Path) -> anyhow::Result<()> {
    let source = notice_source()?;
    let objects = planned_objects(plan_dir, &source)?;
    refuse_repeated(&objects)?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // Both tables are born on their first commit (root ADR-0564 §1): on the Lakekeeper catalog the reconciler
    // made them, elsewhere an absent table is the load's to make.
    for table in [ATTACHMENT_TABLE, DETAIL_TABLE] {
        committer.create_table_if_absent(contract(table)?).await?;
    }
    let reads_shape = committer.table_shape(DETAIL_TABLE).await?;
    let attachments_shape = committer.table_shape(ATTACHMENT_TABLE).await?;
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        plan_dir,
        &LakehouseRead::from_env()?,
    )?);
    let delta_store = index_delta_store(ATTACHMENT_TABLE)?;
    // One instant for the run, as the Spark job took one.
    let ingested_at = chrono::Utc::now();
    let attachment_contract = contract(ATTACHMENT_TABLE)?;
    let mut loaded = Vec::with_capacity(objects.len());
    for object in &objects {
        let attachment_head = head(&catalog, ATTACHMENT_TABLE).await?;
        let staged = stage_object(
            &*locked(&stage)?,
            &source,
            (&reads_shape, &attachments_shape),
            attachment_contract,
            object,
            attachment_head,
            ingested_at,
        )?;
        write_index_delta(
            delta_store.as_ref(),
            &stage,
            CHANGED_ATTACHMENTS,
            ATTACHMENT_TABLE,
            &object.object_key,
        )
        .await?;
        let attachments_appended = append(
            &committer,
            &catalog,
            ATTACHMENT_TABLE,
            staged.attachments_file.as_ref(),
            &object.object_key,
            attachment_head,
        )
        .await?;
        let detail_head = head(&catalog, DETAIL_TABLE).await?;
        let reads_appended = append(
            &committer,
            &catalog,
            DETAIL_TABLE,
            staged.reads_file.as_ref(),
            &object.object_key,
            detail_head,
        )
        .await?;
        loaded.push(json!({
            "object": object.object_key,
            "reads": staged.reads,
            "attachments": staged.attachments,
            "industrial_complex_notice_attachment_appended_rows": staged.changed_attachments,
            "industrial_complex_notice_attachment_appended": attachments_appended,
            "industrial_complex_notice_detail_appended_rows": staged.reads,
            "industrial_complex_notice_detail_appended": reads_appended,
        }));
    }
    drop(stage);
    let summary: Value = json!({
        "job": "load-industrial-complex-notice-silver",
        "engine": "duckdb",
        "status": "loaded",
        "objects": loaded,
    });
    println!("industrial-complex-notice-summary-json {summary}");
    Ok(())
}
