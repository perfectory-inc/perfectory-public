//! What every Bronze-object Silver load lane shares (root ADR-0559, ADR-0560; ADR-0624 A1): the head a commit
//! is made on, the one-object append that records its object, the media keys a changed index row names, and the
//! lane's one command on AWS: the plan (`plan-silver-load-objects`' own code) and the load in passes of the
//! contract's `max_objects` until nothing is owed, then the late check and the outcome line.
//!
//! A run does all its work and then ends (owner 2026-11-26, root ADR-0623): on AWS no schedule comes back for what
//! one pass left, only a collector's next change, so a first fill (a switch's rebuild from Bronze) would otherwise
//! stop at one pass. Each pass holds one plan's objects on disk and in the stage, the bound the host's run had.
//! The industrial land sale notices (W109e) and the ILIS industrial-complex notices (W109f) run through it.

use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use anyhow::Context;
use foundation_outbox::{object_storage::R2ObjectStorageConfig, R2ObjectStorage};
use foundation_publisher_core::lakehouse_data_commit::{
    AppendOutcome, DataAppend, LakehouseDataCommitter, StagedFile,
};
use foundation_publisher_silver::duckdb_parquet_stage::DuckDbParquetStage;
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract};
use lakehouse_infrastructure::IcebergRestCatalog;

pub(crate) fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no contract for {table}"))
}

/// The snapshot `main` of `table` is at now; `None` for a table with none.
pub(crate) async fn head(catalog: &IcebergRestCatalog, table: &str) -> anyhow::Result<Option<i64>> {
    Ok(catalog
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?
        .first()
        .map(|snapshot| snapshot.snapshot_id))
}

pub(crate) fn locked(
    stage: &Mutex<DuckDbParquetStage>,
) -> anyhow::Result<MutexGuard<'_, DuckDbParquetStage>> {
    stage
        .lock()
        .map_err(|_| anyhow::anyhow!("an earlier step of the load panicked"))
}

/// Appends one object's file (or none) to `table` on `expected_head`, recording the object.
pub(crate) async fn append(
    committer: &LakehouseDataCommitter,
    catalog: &IcebergRestCatalog,
    table: &str,
    file: Option<&StagedFile>,
    object_key: &str,
    expected_head: Option<i64>,
) -> anyhow::Result<bool> {
    let already_ingested = catalog
        .load_ingested_batch_objects(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?;
    let outcome = committer
        .append_at_head(
            DataAppend {
                table_name: table,
                contract: contract(table)?,
                files: file.map_or(&[][..], std::slice::from_ref),
                batch: &[object_key.to_owned()],
                already_ingested: &already_ingested,
                summary: std::collections::BTreeMap::new(),
            },
            expected_head,
        )
        .await?;
    Ok(matches!(outcome, AppendOutcome::Appended { .. }))
}

/// On the Lakekeeper catalog, where an index table's keys go for the host's media reconciler (which cannot reach
/// the catalog, coordinator 2026-11-28); `None` on the current catalog or for a table that is not an index.
pub(crate) fn index_delta_store(table: &str) -> anyhow::Result<Option<R2ObjectStorage>> {
    let lakekeeper = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .client
        .is_some();
    if !lakekeeper || !crate::media_index_delta::is_index_table(table)? {
        return Ok(None);
    }
    Ok(Some(R2ObjectStorage::from_config(
        R2ObjectStorageConfig::from_env()
            .context("the index delta is written with the lane's writer credential")?,
    )))
}

/// Writes, before `object_key`'s commit, the media keys the changed index rows of `relation` (a stage relation of
/// `sha256` and `media_format`) name; nothing without a store or a changed row.
pub(crate) async fn write_index_delta(
    store: Option<&R2ObjectStorage>,
    stage: &Mutex<DuckDbParquetStage>,
    relation: &str,
    table: &str,
    object_key: &str,
) -> anyhow::Result<()> {
    let Some(store) = store else {
        return Ok(());
    };
    let keys = locked(stage)?.distinct_media_keys(relation)?;
    if keys.is_empty() {
        return Ok(());
    }
    crate::media_index_delta::write_delta(store, table, object_key, &keys).await
}

/// A lane contract's `silver_load`: (window days, the most objects one pass loads).
///
/// # Errors
/// The contract is not JSON or names neither.
pub(crate) fn silver_load_settings(
    contract_json: &str,
    name: &str,
) -> anyhow::Result<(i64, usize)> {
    let contract: serde_json::Value =
        serde_json::from_str(contract_json).with_context(|| format!("{name} is not valid"))?;
    let window = contract["silver_load"]["window_days"]
        .as_i64()
        .with_context(|| format!("{name}'s silver_load names no window_days"))?;
    let bound = contract["silver_load"]["max_objects"]
        .as_u64()
        .with_context(|| format!("{name}'s silver_load names no max_objects"))?;
    Ok((window, usize::try_from(bound)?))
}

/// One lane's plan: the table whose records decide what is owed, its sources, the window and the bound.
pub(crate) struct LanePlan<'a> {
    pub(crate) name: &'a str,
    pub(crate) table: &'a str,
    pub(crate) slugs: &'a [String],
    pub(crate) window_days: i64,
    pub(crate) max_objects: usize,
    pub(crate) work: PathBuf,
}

/// The lane's command: `load(plan dir)` after each plan, in passes until nothing is owed, then the late check and
/// the outcome line (`<name>-passes`, `foundation-job-outcome`).
///
/// # Errors
/// As the plan and the load; a pass whose plan owes the very objects the pass before loaded (their commits did not
/// record them); and after loading them, the objects that waited longer than the window fail the run, so a gap is
/// seen (the host scripts' rule).
pub(crate) async fn run_passes<F, Fut>(lane: &LanePlan<'_>, mut load: F) -> anyhow::Result<()>
where
    F: FnMut(PathBuf) -> Fut,
    Fut: Future<Output = anyhow::Result<()>>,
{
    let (mut passes, mut loaded, mut late) = (0_usize, 0_usize, 0_usize);
    let mut previous: Option<Vec<String>> = None;
    loop {
        clear(&lane.work)?;
        let planned = crate::silver_load_objects::plan(&crate::silver_load_objects::PlanRequest {
            table: lane.table,
            slugs: lane.slugs,
            window_days: lane.window_days,
            max_objects: lane.max_objects,
            output_dir: &lane.work,
        })
        .await?;
        if planned.owed == 0 {
            break;
        }
        anyhow::ensure!(
            previous.as_ref() != Some(&planned.keys),
            "the plan owes the {} object(s) the pass before loaded: their commits did not record them, so this run stops instead of loading them again",
            planned.owed
        );
        load(lane.work.clone()).await?;
        passes += 1;
        loaded += planned.owed;
        late += planned.late;
        previous = Some(planned.keys);
    }
    println!(
        "{}-passes passes={passes} objects={loaded} late={late}",
        lane.name
    );
    if passes == 0 {
        println!("foundation-job-outcome unchanged nothing owed");
        return Ok(());
    }
    anyhow::ensure!(
        late == 0,
        "{late} Bronze object(s) waited more than {} days unloaded while the table was there; they are loaded now, and this run fails so the gap is seen",
        lane.window_days
    );
    println!("foundation-job-outcome changed");
    Ok(())
}

/// One pass's fetched objects at a time on disk.
fn clear(work: &Path) -> anyhow::Result<()> {
    match std::fs::remove_dir_all(work) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("failed to clear {}", work.display())),
    }
}
