//! `run-parcel-boundaries-silver`: `silver.parcel_boundary` from the accepted cadastral editions
//! (coordinator 2026-12-02, W122 P5).
//!
//! It was a hand-run step (runbook `vworld-parcel-editions.md` §4): the converter wrote each
//! collected ZIP as JSONL on R2, then a 16 GB Spark job checked and appended the edition. Here the
//! publisher does both, one 시도 of one edition a pass:
//!
//! 1. The editions are the source contract's with the accepted ones laid after them
//!    (`vworld_parcel_editions::with_accepted`, the entries the edition collector writes), and an
//!    edition's objects are its ZIPs at the contract's `load_granularity`. The contract is the
//!    edition's one source of truth, so no ledger plan picks them: Bronze holds both
//!    coverings of every edition, and their names say nothing about which is which.
//! 2. What is owed is each (edition, 시도) the table has no row of, read once at the head
//!    (`parcel_boundaries_stage::loaded_regions`). Not "the objects the table does not record": the
//!    202606 rows record their objects under short names, and that rule would load
//!    the whole edition again. A loaded 시도 is not loaded again when the provider re-uploads one of
//!    its files, as the hand-run step did not.
//! 3. Each owed 시도 is a pass (`silver_load_lane::TablePass`): its ZIPs are read by ranged
//!    request, [`CONVERSIONS`] at a time, and converted
//!    (`vworld_cadastral_shapefile_rows::object_rows`); the rows go into the stage; the
//!    Spark job's gates (`parcel_boundaries_stage::refusals`) refuse the pass, and nothing of it is
//!    written; then one commit records the 시도's objects. The nation is never one table: the
//!    largest 시도 is about six million parcels.
//!
//! The run ends with the result checks as Dagster Pipes asset checks, the summary line
//! `parcel-boundaries-silver-summary-json {json}` and the outcome (`changed` when it committed a
//! pass, `unchanged` when nothing was owed).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Mutex,
    time::Instant,
};

use anyhow::{ensure, Context};
use foundation_outbox::{object_storage::R2ObjectStorageConfig, R2ObjectStorage};
use foundation_publisher_core::{code_change, lakehouse_data_commit::LakehouseDataCommitter};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    parcel_boundaries_stage::{loaded_regions, refusals, stage_object, OBJECT_ROWS, TABLE},
    process_memory,
    silver_changes::ResultChecks,
    vworld_cadastral_shapefile_rows::{object_rows, RowLineage},
    vworld_parcel_editions::{
        accepted_prefix, load_objects, names, snapshot_id, valid_from_utc, with_accepted,
        CONTRACT_JSON,
    },
};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde_json::{json, Value};

use crate::silver_load_lane::{contract, head, locked, seconds, TableChecks, TablePass};
use crate::vworld_parcel_edition_collect::accepted_editions;
use foundation_shared_kernel::settings;

/// The lane's work directory on AWS (collect_lane.py gives `<env_prefix>_OUTPUT_DIR`); the stage
/// lives there.
const WORK_ENV: &str = "FOUNDATION_PLATFORM_PARCEL_BOUNDARIES_SILVER_OUTPUT_DIR";
/// The ZIPs one pass reads and converts at once: the host's export ran eight and the network bound
/// it (255 objects in 38 minutes, 2026-08-31); the lane's class has four CPUs.
const CONVERSIONS: usize = 4;

/// One (edition, 시도) the table has no row of, and its objects.
struct OwedRegion<'a> {
    edition: String,
    snapshot: String,
    sido: String,
    objects: Vec<&'a str>,
}

/// The owed (edition, 시도), oldest edition first, 시도 in order.
fn owed<'a>(
    contract: &'a Value,
    held: &BTreeMap<String, BTreeSet<String>>,
) -> anyhow::Result<Vec<OwedRegion<'a>>> {
    let mut owed = Vec::new();
    for edition in names(contract)? {
        let snapshot = snapshot_id(contract, &edition)?;
        let mut regions = BTreeMap::<String, Vec<&str>>::new();
        for object in load_objects(contract, &edition)? {
            let key = object["object_key"]
                .as_str()
                .with_context(|| format!("an object of edition {edition} names no key"))?;
            let sido = object["region_code"]
                .as_str()
                .and_then(|code| code.get(..2))
                .with_context(|| format!("{key} names no region"))?;
            regions.entry(sido.to_owned()).or_default().push(key);
        }
        let loaded = held.get(&snapshot);
        for (sido, objects) in regions {
            if loaded.is_some_and(|loaded| loaded.contains(&sido)) {
                continue;
            }
            owed.push(OwedRegion {
                edition: edition.clone(),
                snapshot: snapshot.clone(),
                sido,
                objects,
            });
        }
    }
    Ok(owed)
}

/// Loads every owed (edition, 시도), one pass each, and prints the summary line.
///
/// # Errors
/// The contract, the catalog or the stage cannot be read, an object cannot be converted, a pass's
/// rows are refused, or a commit is refused.
pub(crate) async fn run() -> anyhow::Result<()> {
    let started = Instant::now();
    let work = PathBuf::from(settings::required(WORK_ENV)?);
    std::fs::create_dir_all(&work)
        .with_context(|| format!("failed to create {}", work.display()))?;
    // The collected ZIPs and the accepted editions are only read: the read-only pair.
    let storage = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("failed to configure the lakehouse reader for the parcel boundary load")?,
    );
    let base: Value = serde_json::from_str(CONTRACT_JSON)?;
    let source = with_accepted(
        &base,
        &accepted_editions(&storage, &accepted_prefix(&base)?).await?,
    )?;
    let table_contract = contract(TABLE.as_str())?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // A table is born on its first commit: on the Lakekeeper catalog the
    // reconciler made it, elsewhere an absent table is the load's to make.
    committer.create_table_if_absent(table_contract).await?;
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        &work,
        &LakehouseRead::from_env()?,
    )?);
    let pinned = head(&catalog, TABLE)
        .await?
        .map(|snapshot| {
            table_at(
                TABLE.as_str(),
                lakehouse_infrastructure::SnapshotPin::head(snapshot),
            )
        })
        .transpose()?;
    let mut held = BTreeMap::new();
    for edition in names(&source)? {
        let snapshot = snapshot_id(&source, &edition)?;
        let regions = loaded_regions(&*locked(&stage)?, pinned.as_deref(), &snapshot)?;
        held.insert(snapshot, regions);
    }
    // One instant for the run, to the second, as the Spark job took one.
    let ingested_at = chrono::DateTime::from_timestamp(chrono::Utc::now().timestamp(), 0)
        .context("the clock names no instant")?;
    let mut checks = TableChecks::default();
    let mut passes = Vec::new();
    for region in owed(&source, &held)? {
        let pass_started = Instant::now();
        let valid_from = valid_from_utc(&region.edition)?;
        let mut pass =
            TablePass::open(&catalog, Some(&committer), &stage, table_contract, false).await?;
        // Owned keys and lineages: a stream of closures over borrowed keys is not `Send` for every
        // lifetime the boxed command future needs.
        let objects = region
            .objects
            .iter()
            .map(|key| {
                let lineage = RowLineage {
                    source_record_id: (*key).to_owned(),
                    source_snapshot_id: region.snapshot.clone(),
                    valid_from_utc: valid_from,
                    ingested_at_utc: ingested_at,
                };
                ((*key).to_owned(), lineage)
            })
            .collect::<Vec<_>>();
        let reader = &storage;
        let mut converted = stream::iter(objects)
            .map(|(key, lineage)| async move {
                let (rows, counts) = object_rows(reader, &key, lineage).await?;
                anyhow::Ok((key, rows, counts))
            })
            .buffered(CONVERSIONS);
        let mut refused_pnu = BTreeMap::<String, u64>::new();
        while let Some((key, rows, counts)) = converted.try_next().await? {
            stage_object(
                &*locked(&stage)?,
                table_contract,
                &rows,
                (&key, &region.snapshot),
                (valid_from, ingested_at),
            )?;
            drop(rows);
            pass.add(&stage, std::slice::from_ref(&key), Some(OBJECT_ROWS))?;
            for (reason, count) in counts.invalid_pnu_reasons {
                *refused_pnu.entry(reason).or_default() += count;
            }
        }
        drop(converted);
        let refused = refusals(&*locked(&stage)?, table_contract, pass.current())?;
        ensure!(
            refused.none(),
            "edition {} 시도 {} is refused, and nothing of it is written: {refused:?}",
            region.edition,
            region.sido
        );
        let committed = pass.commit(&committer, &stage).await?;
        checks.add(
            &format!("{}/{}", region.snapshot, region.sido),
            ResultChecks {
                rows: refused.rows,
                duplicate_keys: refused.duplicate_active_pnu,
                missing_required: refused.missing_required,
            },
            committed.rows,
        );
        passes.push(json!({
            "edition": region.edition,
            "sido": region.sido,
            "objects": committed.objects,
            "rows": committed.rows,
            "refused_pnu": refused_pnu,
            "seconds": seconds(pass_started),
        }));
    }
    drop(stage);
    for line in checks.pipes_lines(TABLE.as_str()) {
        println!("{line}");
    }
    let changed = !passes.is_empty();
    let summary = json!({
        "job": "run-parcel-boundaries-silver",
        "engine": "duckdb",
        "contract": TABLE,
        "editions": held.keys().collect::<Vec<_>>(),
        "passes": passes,
        "seconds": seconds(started),
        // The unit's limit is set from this: the most its cgroup held this run.
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    println!("parcel-boundaries-silver-summary-json {summary}");
    foundation_publisher_core::pipes::outcome(
        if changed { "changed" } else { "unchanged" },
        // Forward only: an accepted edition's 시도 is loaded once (step 2), so new code owes what is held nothing.
        Some(&code_change::settled(
            summary,
            code_change::rebuild()?.as_deref(),
        )),
    );
    Ok(())
}

#[cfg(test)]
mod tests;
