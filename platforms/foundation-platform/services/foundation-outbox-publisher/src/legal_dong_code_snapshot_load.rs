//! `load-legal-dong-code-snapshot`: one code.go.kr 법정동 전체 표 into
//! `silver.legal_dong_code` (root ADR-0143 §2).
//!
//! the AWS lane's `run-lineage-stewardship` runs it for each handoff the collector left: the table file, the day
//! it was taken and its Bronze key. The publisher reads the table and checks its shape and size
//! (`foundation_publisher_silver::legal_dong_code_snapshot_stage`), `DuckDB` inside the publisher
//! stages the rows, and the publisher appends them in the table's one commit of the pass
//! (`silver_load_lane::TablePass`, root ADR-0631), which records the file, so the same file is
//! never loaded twice (root ADR-0559, ADR-0560). It was the Spark job
//! `legal_dong_code_snapshot_to_reference.py`. A table out of its shape or its bounds loads
//! nothing and the command fails. The last stdout line is
//! `legal-dong-code-snapshot-summary-json {json}`, the one the Spark job printed.
//!
//! `run-legal-dong-code-snapshot-silver` is the same load as an AWS lane's one command (root ADR-0626 §4,
//! ADR-0631): `silver_load_lane::run_passes` plans from the ledger over `codegokr__legal_dong_code`, one table a
//! pass (the contract's `silver_load`), and each planned object is the table file, its ledger row's
//! `collected_at` in UTC the day the collector names it by, and its key the source record.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter;
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    legal_dong_code_snapshot_stage::{
        code_go_kr_table_prefixes, previous_code_go_kr_row_count, same_day_table_held,
        stage_snapshot, FullTableContract, CODE_GO_KR_TABLE_PREFIX, CODE_GO_KR_TABLE_SOURCE, TABLE,
    },
    process_memory,
};
use serde_json::json;

use crate::{
    onbid_silver_load::{contract, locked},
    silver_load_lane::{run_passes, silver_load_settings, LanePlan, PlanSource, TablePass},
};
use foundation_shared_kernel::settings;

const INPUT_ENV: &str = "FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_INPUT";
const SNAPSHOT_DATE_ENV: &str = "FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_DATE";
const SOURCE_RECORD_ID_ENV: &str = "FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_SOURCE_RECORD_ID";
const SUMMARY_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_SUMMARY_OUTPUT";
const LATEST_MARKER_OUTPUT_ENV: &str =
    "FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_LATEST_MARKER_OUTPUT";
/// The lane's work directory on AWS (collect_lane.py gives `<env_prefix>_OUTPUT_DIR`).
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_LEGAL_DONG_CODE_SNAPSHOT_SILVER_OUTPUT_DIR";

/// `text` and a newline into `path`.
fn write_json(path: &Path, text: &str) -> anyhow::Result<()> {
    std::fs::write(path, format!("{text}\n"))
        .with_context(|| format!("cannot write {}", path.display()))
}

/// Loads the table the handoff names and prints the summary line.
pub(crate) async fn run() -> anyhow::Result<()> {
    let input = PathBuf::from(settings::required(INPUT_ENV)?);
    let day = settings::required(SNAPSHOT_DATE_ENV)?;
    let source_record_id = settings::required(SOURCE_RECORD_ID_ENV)?;
    load_table(&input, &day, &source_record_id).await?;
    Ok(())
}

/// The lane's command: plan, load, late check, outcome line, one table a pass.
///
/// It is `silver_load_lane::run_passes`.
///
/// # Errors
/// As `run_passes`.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let (window_days, max_objects) = silver_load_settings(
        foundation_publisher_silver::code_go_kr_legal_dong_contract::CONTRACT_JSON,
        "code-go-kr-legal-dong.contract.json",
    )?;
    let lane = LanePlan {
        name: "legal-dong-code-snapshot-silver",
        sources: vec![PlanSource {
            table: TABLE.to_string(),
            slugs: vec![CODE_GO_KR_TABLE_SOURCE.to_owned()],
            window_days,
            max_objects,
        }],
        work: Path::new(&settings::required(LANE_OUTPUT_ENV)?).join("plan"),
        always_load: false,
    };
    run_passes(&lane, |plan_dir| async move { load_plan(&plan_dir).await }).await
}

/// Loads every table of the plan in `plan_dir`, oldest first; whether one was appended.
async fn load_plan(plan_dir: &Path) -> anyhow::Result<bool> {
    let plan: serde_json::Value = serde_json::from_slice(
        &std::fs::read(plan_dir.join("plan.json"))
            .with_context(|| format!("cannot read the plan in {}", plan_dir.display()))?,
    )?;
    let mut appended = false;
    for object in plan["objects"]
        .as_array()
        .context("the plan lists no objects")?
    {
        let text = |name: &str| {
            object[name]
                .as_str()
                .with_context(|| format!("a planned table names no {name}"))
        };
        let local = text("local_path")?;
        ensure!(
            !local.starts_with('/') && !local.split('/').any(|part| part == ".."),
            "the local path {local:?} leaves the plan directory"
        );
        // The collector names a table by the UTC day of its run (`snapshot_date`), which is the day of
        // its ledger row's `collected_at` as written.
        let collected_at = text("collected_at")?;
        let day = collected_at
            .get(..10)
            .with_context(|| format!("collected_at {collected_at:?} names no day"))?;
        appended |= load_table(&plan_dir.join(local), day, text("object_key")?).await?;
    }
    Ok(appended)
}

/// Loads the table file `input` and prints the summary line; whether it was appended.
///
/// `day` is the table's `YYYY-MM-DD` and `source_record_id` its Bronze key.
async fn load_table(input: &Path, day: &str, source_record_id: &str) -> anyhow::Result<bool> {
    let started = std::time::Instant::now();
    let snapshot_date = NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .with_context(|| format!("the snapshot day {day:?} is not YYYY-MM-DD"))?;
    // A table collected before the Bronze epoch and not loaded yet names its key under the source's
    // former id (root ADR-0626 §4).
    ensure!(
        code_go_kr_table_prefixes()
            .iter()
            .any(|prefix| source_record_id.starts_with(prefix.as_str())),
        "{SOURCE_RECORD_ID_ENV} must be the collector's Bronze key under {CODE_GO_KR_TABLE_PREFIX}"
    );
    let source = FullTableContract::compiled()?;
    // The table is read and checked before anything is opened: a changed shape reaches no catalog.
    let text = String::from_utf8(
        std::fs::read(input).with_context(|| format!("cannot read {}", input.display()))?,
    )
    .map_err(|_| anyhow::anyhow!("{} is not UTF-8", input.display()))?;
    let rows = source.parse(&text)?;
    drop(text);
    let row_count = u64::try_from(rows.len())?;

    let table_contract = contract(TABLE.as_str())?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    // A table is born on its first commit (root ADR-0564 §1), as the Spark job made it.
    committer.create_table_if_absent(table_contract).await?;
    // One instant for the load, to the second, as the Spark job took one.
    let ingested_at = DateTime::from_timestamp(Utc::now().timestamp(), 0)
        .context("the clock names no instant")?;
    let stage_root = input
        .parent()
        .context("the input has no directory to stage in")?;
    // The staged rows live as long as the stage: it is kept until the commit is done.
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        stage_root,
        &LakehouseRead::from_env()?,
    )?);
    // The pass of one file: the previous count is read at the head the commit is made on.
    let mut pass =
        TablePass::open(&catalog, Some(&committer), &stage, table_contract, false).await?;
    let (previous, by_status, held) = {
        let stage = &*locked(&stage)?;
        let previous =
            previous_code_go_kr_row_count(stage, table_contract, pass.head(), snapshot_date)?;
        source.check_table_size(row_count, previous)?;
        let by_status = stage_snapshot(
            stage,
            table_contract,
            &rows,
            snapshot_date,
            source_record_id,
            ingested_at,
        )?;
        let held = same_day_table_held(stage, table_contract, pass.head(), snapshot_date)?;
        (previous, by_status, held)
    };
    // Recorded by its file: a file the table already holds appends nothing, and a second copy of a
    // table the day holds is recorded with no rows (`same_day_table_held`).
    pass.add(
        &stage,
        &[source_record_id.to_owned()],
        (!held).then_some("legal_dong_snapshot"),
    )?;
    let appended = pass.commit(&committer, &stage, None).await?.appended;
    drop(stage);
    if let Some(path) = settings::one(LATEST_MARKER_OUTPUT_ENV)? {
        // Which snapshot is now the latest: the hub exports refuse a crosswalk projection built
        // from an older one (root ADR-0143 §5).
        let marker = json!({
            "row_count": row_count, "snapshot_date": day, "source_record_id": source_record_id,
        });
        write_json(Path::new(&path), &marker.to_string())?;
    }
    let summary = json!({
        "job": "legal_dong_code_snapshot_to_reference",
        "engine": "duckdb",
        "contract": TABLE,
        "snapshot_date": day,
        "input_format": "code-go-kr-html",
        "row_count": row_count,
        "by_status": by_status,
        "status": "ready",
        "previous_row_count": previous,
        "same_day_table_held": held,
        "appended": appended,
        "seconds": (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        // The unit's limit is set from this (root ADR-0455): the most its cgroup held this run.
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    if let Some(path) = settings::one(SUMMARY_OUTPUT_ENV)? {
        write_json(Path::new(&path), &serde_json::to_string_pretty(&summary)?)?;
    }
    println!("legal-dong-code-snapshot-summary-json {summary}");
    Ok(appended)
}
