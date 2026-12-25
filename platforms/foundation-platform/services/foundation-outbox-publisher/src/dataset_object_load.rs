//! The Silver loads whose tables are dataset folders read from Bronze (`split: object`).
//!
//! A lane is the folders it loads and the contract of its source: `silver_load_lane::run_passes` plans, per folder, the
//! objects of its Bronze source its table's commits do not record, and [`load`] loads what a pass fetched. Each object's
//! rows (`ObjectDataset::read`) are compared with the table's as the pass shows them to it (the head, and what the
//! objects before it added), oldest run first, and each table commits once, recording every object of the pass even
//! when it holds no row. A folder that names a `parcel` has its rows put on the served parcels, which are read once a
//! pass, cut to those its objects ask about.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{ensure, Context};
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    dataset_folders,
    dataset_object::{LandedObject, ObjectDataset, CHANGES},
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    place_identity_stage::{self, PlacePins, TITLE_TABLE},
    process_memory,
    silver_load_plan::{plan_dirs, planned_objects, PlannedObject},
};
use foundation_shared_kernel::settings;
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::{
    gold_versions_support::served_edition,
    silver_load_lane::{contract, locked, seconds, LanePlan, PlanSource, TablePass},
};

/// A lane whose tables are dataset folders.
struct ObjectLane {
    /// Its subcommand. `code_versions.py` reads it and `folders` here: the lane's version counts its own folders.
    command: &'static str,
    /// The contract of its source, whose `silver_load` bounds a pass.
    contract: &'static str,
    /// Where a run works.
    output: &'static str,
    folders: &'static [&'static str],
}

const ONBID: ObjectLane = ObjectLane {
    command: "run-onbid-public-auction-silver",
    contract: collect::sources::onbid::CONTRACT,
    output: "FOUNDATION_PLATFORM_ONBID_PUBLIC_AUCTION_SILVER_OUTPUT_DIR",
    folders: &[
        "silver/onbid-item-list",
        "silver/onbid-item-bid-result",
        "silver/onbid-item-photo",
        "silver/onbid-item-detail",
        "silver/onbid-item-bid-info",
        "silver/onbid-announcement",
        "silver/onbid-announcement-bid-result",
        "silver/onbid-announcement-detail",
    ],
};

/// The folders of a lane, by their table.
type Folders = BTreeMap<&'static str, &'static ObjectDataset>;

impl ObjectLane {
    /// The name its log lines begin with.
    fn name(&self) -> &'static str {
        self.command.trim_start_matches("run-")
    }

    fn folders(&self) -> anyhow::Result<Folders> {
        self.folders
            .iter()
            .map(|path| {
                let folder = dataset_folders::object(path)?;
                Ok((folder.contract().table_name.as_str(), folder))
            })
            .collect()
    }

    /// How long a pass starts objects for.
    fn time_budget(&self) -> anyhow::Result<Duration> {
        serde_json::from_str::<Value>(self.contract)?["silver_load"]["run_time_budget_seconds"]
            .as_u64()
            .map(Duration::from_secs)
            .with_context(|| {
                format!(
                    "the contract of {} names no silver_load.run_time_budget_seconds",
                    self.name()
                )
            })
    }

    async fn run(&self) -> anyhow::Result<()> {
        let (window_days, max_objects) =
            crate::silver_load_lane::silver_load_settings(self.contract, self.name())?;
        let folders = self.folders()?;
        let budget = self.time_budget()?;
        let lane = LanePlan {
            name: self.name(),
            sources: folders
                .iter()
                .map(|(table, folder)| PlanSource {
                    table: (*table).to_owned(),
                    slugs: vec![folder.source().to_owned()],
                    window_days,
                    max_objects,
                })
                .collect(),
            work: Path::new(&settings::required(self.output)?).join("plans"),
            always_load: false,
        };
        // A pass that loaded objects changed the tables (their commits record them).
        crate::silver_load_lane::run_passes(&lane, |plan_root, _| {
            let folders = &folders;
            async move {
                load(self.name(), folders, budget, &plan_root)
                    .await
                    .map(Into::into)
            }
        })
        .await
    }
}

/// `run-onbid-public-auction-silver`: 차세대 온비드 public sale.
///
/// # Errors
/// As `silver_load_lane::run_passes`.
pub(crate) async fn run_onbid() -> anyhow::Result<()> {
    ONBID.run().await
}

/// The folder `object` is planned for.
fn folder_of(folders: &Folders, object: &PlannedObject) -> anyhow::Result<&'static ObjectDataset> {
    let folder = *folders
        .get(object.table.as_str())
        .with_context(|| format!("no folder of the lane loads {}", object.table))?;
    ensure!(
        object.source == folder.source(),
        "{}: {} does not load into {}",
        object.object_key,
        object.source,
        object.table
    );
    Ok(folder)
}

/// Reads the parcels the rows of `objects` ask about; what it read and from where, for the summary.
async fn read_parcels(
    catalog: &IcebergRestCatalog,
    stage: &Mutex<DuckDbParquetStage>,
    objects: &[(&ObjectDataset, LandedObject<'_>)],
) -> anyhow::Result<Value> {
    let started = Instant::now();
    let pins = PlacePins::pin(catalog, served_edition(catalog).await?).await?;
    let stage = &*locked(stage)?;
    place_identity_stage::load_reference(stage, &pins)?;
    ObjectDataset::ask(stage, objects)?;
    let read = place_identity_stage::read_served(stage, &pins, contract(TITLE_TABLE.as_str())?)?;
    Ok(json!({
        "asked": read.asked, "held": read.held, "seconds": seconds(started),
        "pins": {
            "code_changes": pins.code_changes, "dong_names": pins.dong_names,
            "parcels": pins.parcels, "titles": pins.titles, "served": pins.served_snapshot_id,
        },
    }))
}

/// Loads every object the plans under `plan_root` fetched, commits each table once, and prints the summary line;
/// whether it loaded an object (an object the time budget left is the next pass's).
async fn load(
    name: &str,
    folders: &Folders,
    budget: Duration,
    plan_root: &Path,
) -> anyhow::Result<bool> {
    let started = Instant::now();
    let planned = planned_objects(&plan_dirs(plan_root)?)?;
    // One instant for the pass.
    let ingested_at = chrono::Utc::now();
    let objects = planned
        .iter()
        .map(|object| {
            Ok((
                folder_of(folders, object)?,
                LandedObject {
                    path: &object.path,
                    object_key: &object.object_key,
                    source_snapshot_id: &object.source_snapshot_id,
                    ingested_at,
                },
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        plan_root,
        &LakehouseRead::from_env()?,
    )?);
    let parcels = if objects.iter().any(|(folder, _)| folder.names_a_parcel()) {
        read_parcels(&catalog, &stage, &objects).await?
    } else {
        Value::Null
    };
    let mut passes = BTreeMap::new();
    let mut loaded = Vec::with_capacity(objects.len());
    let mut deferred = 0_u64;
    for (folder, object) in &objects {
        if started.elapsed() >= budget {
            // Not in the pass, so unrecorded: the next pass's plan owes it.
            deferred += 1;
            continue;
        }
        let at = Instant::now();
        let table = folder.contract().table_name.as_str();
        let pass = match passes.entry(table) {
            std::collections::btree_map::Entry::Occupied(open) => open.into_mut(),
            std::collections::btree_map::Entry::Vacant(absent) => absent.insert(
                TablePass::open(&catalog, Some(&committer), &stage, folder.contract(), true)
                    .await?,
            ),
        };
        let (read, changes) = {
            let stage = &*locked(&stage)?;
            let read = folder.read(stage, object)?;
            let changes = folder.changes(stage, object, &read, pass.current(), pass.rederives())?;
            (read, changes)
        };
        // Recorded with the pass even when it holds no row; an object the table records already
        // is not taken, its rows are at the head.
        let appended = pass.add(&stage, &[object.object_key.to_owned()], Some(CHANGES))?;
        loaded.push(json!({
            "object": object.object_key, "table": table,
            "lines": read.lines, "lines_with_rows": read.lines_with_rows, "rows": read.rows, "whole": read.whole,
            "changes": changes.rows, "removed": changes.removed, "appended": appended, "seconds": seconds(at),
        }));
    }
    // Each table's one commit of the pass; each folder's plan is decided from its own table.
    for pass in passes.into_values() {
        pass.commit(&committer, &stage).await?;
    }
    drop(stage);
    let changed = !loaded.is_empty();
    println!(
        "{name}-summary-json {}",
        json!({
            "objects": loaded, "deferred": deferred, "parcels": parcels, "seconds": seconds(started),
            // The job's memory is set from this: the most its cgroup held this run.
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
        })
    );
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use foundation_publisher_silver::silver_load_plan::PlannedObject;

    use super::{folder_of, ObjectLane, ONBID};

    #[test]
    fn a_lane_loads_a_table_from_the_source_its_folder_names_alone() -> anyhow::Result<()> {
        let lanes: [&ObjectLane; 1] = [&ONBID];
        for lane in lanes {
            let folders = lane.folders()?;
            assert_eq!(folders.len(), lane.folders.len(), "{}", lane.command);
            assert!(!lane.time_budget()?.is_zero());
            let sources: BTreeSet<_> = folders.values().map(|folder| folder.source()).collect();
            for (table, folder) in &folders {
                for source in &sources {
                    let object = PlannedObject {
                        source_snapshot_id: "20990102T030405Z".to_owned(),
                        object_key: "an object".to_owned(),
                        table: (*table).to_owned(),
                        source: (*source).to_owned(),
                        path: "a.gz".into(),
                    };
                    let found = folder_of(&folders, &object);
                    assert_eq!(found.is_ok(), *source == folder.source(), "{table}");
                    let other = PlannedObject {
                        table: "silver.another".to_owned(),
                        ..object
                    };
                    assert!(folder_of(&folders, &other).is_err());
                }
            }
        }
        Ok(())
    }
}
