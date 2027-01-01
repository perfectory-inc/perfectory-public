//! `run-complex-boundary-release`: the AWS lane `complex_boundary_release`.
//! It was the host's `complex-boundary-release.sh` up to its Spark load; the tile fold (its step 5) is the
//! complex boundaries' versions build and tile lane, which this lane's change starts.
//!
//! Every boundary ZIP of the Bronze ledger that `silver.industrial_complex_boundary` does not record
//! (while a run re-derives under a new code version: does not record under it, `LedgerObject::is_owed`),
//! oldest first, is read by the export's shapefile reader (`boundary_handoff`), joined to the complexes'
//! current rows (`industrial_complex_boundary_stage`) and appended as its own edition (`source_snapshot_id`
//! named from the object, `valid_from_utc` when it was collected), all in one commit that records the ZIPs.
//! The readers take the newest edition. So a table rebuilt from Bronze is the same editions again: Bronze is
//! the record (coordinator 2026-12-09: the one ZIP Bronze holds is the one the table was loaded from).

use std::{path::PathBuf, sync::Mutex, time::Instant};

use anyhow::{ensure, Context};
use foundation_outbox::{object_storage::R2ObjectStorageConfig, R2ObjectStorage};
use foundation_publisher_core::code_change;
use foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter;
use foundation_publisher_silver::{
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    industrial_complex_boundary_stage::{
        contract, stage_edition, Staged, COMPLEXES, EDITION_ROWS, SOURCE_SLUG, TABLE,
    },
};
use foundation_shared_kernel::settings;
use serde_json::{json, Value};

use crate::bronze_ledger_objects::{ledger_from_env, objects_of};
use crate::industrial_complex_boundary_silver_export::{
    boundary_handoff, default_source_snapshot_id,
};
use crate::silver_load_lane::{locked, pinned, seconds, TablePass};

/// The lane's work directory on AWS (collect_lane.py gives `<env_prefix>_OUTPUT_DIR`).
const WORK_ENV: &str = "FOUNDATION_PLATFORM_COMPLEX_BOUNDARY_RELEASE_OUTPUT_DIR";

fn finish(outcome: &str, summary: &Value) {
    println!("complex-boundary-release-summary-json {summary}");
    foundation_publisher_core::pipes::outcome(outcome, Some(summary));
}

/// `run-complex-boundary-release`.
pub(crate) async fn run() -> anyhow::Result<()> {
    let started = Instant::now();
    let work = PathBuf::from(settings::required(WORK_ENV)?);
    let files = work.join(format!("bronze/source={SOURCE_SLUG}"));
    std::fs::create_dir_all(&files)
        .with_context(|| format!("failed to create {}", files.display()))?;
    let zips: Vec<_> = objects_of(&ledger_from_env().await?, &[SOURCE_SLUG.to_owned()])
        .await?
        .into_iter()
        .filter(|object| object.key.ends_with(".zip"))
        .collect();
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let recorded = catalog
        .load_ingested_batch_objects(TABLE)
        .await?
        .with_context(|| format!("{TABLE} does not exist"))?;
    let derivation = code_change::rebuild()?;
    let todo: Vec<_> = zips
        .iter()
        .filter(|object| object.is_owed(&recorded, derivation.as_deref()))
        .collect();
    if todo.is_empty() {
        finish(
            "unchanged",
            &code_change::settled(
                json!({"reason": "already_loaded", "zips": zips.len()}),
                derivation.as_deref(),
            ),
        );
        return Ok(());
    }
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        &work,
        &LakehouseRead::from_env()?,
    )?);
    let complexes = table_at(
        COMPLEXES.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(pinned(&catalog, COMPLEXES).await?),
    )?;
    // The collected ZIPs are only read: the read-only pair. A few MB each.
    let storage = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("failed to configure the lakehouse reader for the boundary files")?,
    );
    let committer = LakehouseDataCommitter::from_env().await?;
    let mut pass = TablePass::open(
        &catalog,
        Some(&committer),
        &stage,
        contract(TABLE.as_str())?,
        false,
    )
    .await?;
    let mut editions = Vec::new();
    let mut total = Staged::default();
    for object in todo {
        let name = object
            .key
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty() && !name.contains(".."))
            .with_context(|| format!("{} names no file", object.key))?;
        let path = files.join(name);
        let bytes = storage
            .get_object_bytes(&object.key)
            .await
            .with_context(|| format!("failed to read {}", object.key))?;
        std::fs::write(&path, bytes)
            .with_context(|| format!("failed to write {}", path.display()))?;
        let snapshot = default_source_snapshot_id(&path);
        let (key, collected_at, read_path) =
            (object.key.clone(), object.collected_at, path.clone());
        let (handoff, report) = tokio::task::spawn_blocking(move || {
            boundary_handoff(&read_path, key, snapshot, Some(collected_at))
        })
        .await
        .context("failed to join the boundary ZIP read")??;
        std::fs::remove_file(&path)?;
        let handoff_path = work.join(format!("{name}.handoff.jsonl"));
        std::fs::write(&handoff_path, handoff.jsonl.as_bytes())?;
        let staged = stage_edition(locked(&stage)?.connection(), &handoff_path, &complexes)?;
        std::fs::remove_file(&handoff_path)?;
        ensure!(
            staged.rows > 0,
            "{} gave no boundary of a current complex: recording it would hide the file",
            object.key
        );
        pass.add(
            &stage,
            std::slice::from_ref(&object.landing),
            Some(EDITION_ROWS),
        )?;
        total.rows += staged.rows;
        total.orphans += staged.orphans;
        total.without_sido += staged.without_sido;
        editions.push(json!({
            "object": object.key, "rows": staged.rows, "orphans": staged.orphans,
            "without_sido": staged.without_sido, "records": report.shapefile_record_count,
            "null_shapes": report.null_shape_count, "refused": report.skipped.len(),
        }));
    }
    let committed = pass.commit(&committer, &stage).await?;
    ensure!(
        committed.rows == total.rows,
        "the commit appended {} rows of the files' {}",
        committed.rows,
        total.rows
    );
    finish(
        "changed",
        &json!({
            "job": "run-complex-boundary-release", "engine": "duckdb", "contract": TABLE,
            "editions": editions, "rows": committed.rows, "complexes": complexes,
            "seconds": seconds(started),
        }),
    );
    Ok(())
}
