//! The Silver loads whose tables are dataset folders read from Bronze (`split: object`).
//!
//! A lane is the folders it loads and the contract of its source: `silver_load_lane::run_passes` plans, per folder, the
//! objects of its Bronze source its table's commits do not record, and [`load`] loads what a pass fetched. Each object's
//! rows (`ObjectDataset::read`) are compared with the table's as the pass shows them to it (the head, and what the
//! objects before it added), oldest run first, and each table commits once, recording every object of the pass even
//! when it holds no row. A folder that names a `parcel` has its rows put on the served parcels, which are read once a
//! pass, cut to those its objects ask about. After its objects such a table follows the 법정동 code changes: when their
//! snapshot is not the one its commits last recorded, the rows a change can move are put on their parcels again
//! (`ObjectDataset::follow`), and the pass records the snapshot even when none moved.

use std::{
    collections::{btree_map::Entry, BTreeMap},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{ensure, Context};
use foundation_publisher_core::{
    lakehouse_catalog::{contract_table, CatalogSettings},
    lakehouse_data_commit::LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    data_go_kr_file_data_stage::{follow_record, last_followed, PlaceInputs},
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

/// The read records of the 사건 문서, the 물건상세 and the PDFs are loaded no more, nor the 감정평가서 index, whose source is asked
/// no more: what they hold stays.
const COURT: ObjectLane = ObjectLane {
    command: "run-court-auction-silver",
    contract: include_str!(
        "../../../datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json"
    ),
    output: "FOUNDATION_PLATFORM_COURT_AUCTION_SILVER_OUTPUT_DIR",
    folders: &[
        "silver/court-auction-code",
        "silver/court-auction-dividend-notice",
        "silver/court-auction-dividend-property",
        "silver/court-auction-sale-notice",
        "silver/court-auction-sale-notice-item",
        "silver/court-auction-case",
        "silver/court-auction-related-case",
        "silver/court-auction-case-property",
        "silver/court-auction-case-party",
        "silver/court-auction-survey",
        "silver/court-auction-survey-property",
        "silver/court-auction-survey-tenant",
        "silver/court-auction-appraisal",
        "silver/court-auction-case-filing",
        "silver/court-auction-case-delivery",
        "silver/court-auction-item-photo",
        "silver/court-auction-item-spec",
        "silver/court-auction-item-schedule",
        "silver/court-auction-item-property",
        "silver/court-auction-item-annex",
        "silver/court-auction-appraisal-point",
        "silver/court-auction-item",
        "silver/court-auction-sale-result",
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

    /// How long a pass starts objects for: as long as it has any, of a contract that names no budget.
    fn time_budget(&self) -> anyhow::Result<Duration> {
        let contract: Value = serde_json::from_str(self.contract)?;
        match &contract["silver_load"]["run_time_budget_seconds"] {
            Value::Null => Ok(Duration::MAX),
            budget => budget
                .as_u64()
                .map(Duration::from_secs)
                .with_context(|| format!("{}: a budget of {budget} seconds", self.name())),
        }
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
                    left_in_bronze: None,
                })
                .collect(),
            work: Path::new(&settings::required(self.output)?).join("plans"),
            // A table on parcels follows the 법정동 code changes, which start the lane as its new Bronze does.
            always_load: folders.values().any(|folder| folder.names_a_parcel()),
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

/// `run-court-auction-silver`: 법원경매정보.
///
/// # Errors
/// As `silver_load_lane::run_passes`.
pub(crate) async fn run_court() -> anyhow::Result<()> {
    COURT.run().await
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
fn read_parcels(
    stage: &DuckDbParquetStage,
    pins: &PlacePins,
    objects: &[(&ObjectDataset, LandedObject<'_>)],
) -> anyhow::Result<Value> {
    let started = Instant::now();
    ObjectDataset::ask(stage, objects)?;
    let read = place_identity_stage::read_served(stage, pins, contract(TITLE_TABLE.as_str())?)?;
    Ok(json!({
        "asked": read.asked, "held": read.held, "seconds": seconds(started),
        "pins": {
            "code_changes": pins.code_changes, "dong_names": pins.dong_names,
            "parcels": pins.parcels, "titles": pins.titles, "served": pins.served_snapshot_id,
        },
    }))
}

/// The tables on parcels whose parcels were last found at another snapshot of the code changes than `now`, and at which;
/// a table no pass has loaded is none of them.
async fn follows_due(
    catalog: &IcebergRestCatalog,
    folders: &Folders,
    now: i64,
) -> anyhow::Result<Vec<(&'static ObjectDataset, Option<i64>)>> {
    let mut due = Vec::new();
    for (table, folder) in folders {
        if !folder.names_a_parcel() {
            continue;
        }
        let Some(recorded) = catalog
            .load_ingested_batch_objects(contract_table(table)?)
            .await?
        else {
            continue;
        };
        let before = last_followed(recorded.iter().map(String::as_str));
        if before != Some(now) {
            due.push((*folder, before));
        }
    }
    Ok(due)
}

/// Each table's pass, by its name.
type Passes = BTreeMap<&'static str, TablePass>;

/// The pass of `folder`'s table, opened by the first who asks for it.
async fn pass_of<'a>(
    passes: &'a mut Passes,
    catalog: &IcebergRestCatalog,
    committer: &LakehouseDataCommitter,
    stage: &Mutex<DuckDbParquetStage>,
    folder: &ObjectDataset,
) -> anyhow::Result<&'a mut TablePass> {
    let contract = folder.contract();
    Ok(match passes.entry(contract.table_name.as_str()) {
        Entry::Occupied(open) => open.into_mut(),
        Entry::Vacant(absent) => {
            absent.insert(TablePass::open(catalog, Some(committer), stage, contract, true).await?)
        }
    })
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
    // Every table a pass puts on parcels is found at one set of pins.
    let pins = if folders.values().any(|folder| folder.names_a_parcel()) {
        Some(PlacePins::pin(&catalog, served_edition(&catalog).await?).await?)
    } else {
        None
    };
    let mut due = Vec::new();
    let mut parcels = Value::Null;
    if let Some(pins) = &pins {
        due = follows_due(&catalog, folders, pins.code_changes).await?;
        let asked = objects.iter().any(|(folder, _)| folder.names_a_parcel());
        let stage = &*locked(&stage)?;
        if asked || !due.is_empty() {
            place_identity_stage::load_reference(stage, pins)?;
        }
        if asked {
            parcels = read_parcels(stage, pins, &objects)?;
        }
    }
    let mut passes = Passes::new();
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
        let pass = pass_of(&mut passes, &catalog, &committer, &stage, folder).await?;
        let (read, changes, moves) = {
            let stage = &*locked(&stage)?;
            let read = folder.read(stage, object)?;
            let changes = folder.changes(stage, object, &read, pass.current(), pass.rederives())?;
            (read, changes, folder.parcel_changes(stage)?)
        };
        // Recorded with the pass even when it holds no row; an object the table records already
        // is not taken, its rows are at the head.
        let appended = pass.add(&stage, &[object.object_key.to_owned()], Some(CHANGES))?;
        loaded.push(json!({
            "object": object.object_key, "table": table,
            "lines": read.lines, "lines_with_rows": read.lines_with_rows, "rows": read.rows, "whole": read.whole,
            "changes": changes.rows, "removed": changes.removed, "parcels": moves, "appended": appended, "seconds": seconds(at),
        }));
    }
    let mut follows = Vec::with_capacity(due.len());
    if let Some(pins) = &pins {
        let places = PlaceInputs {
            pins,
            title_contract: contract(TITLE_TABLE.as_str())?,
        };
        for (folder, before) in due {
            let at = Instant::now();
            let pass = pass_of(&mut passes, &catalog, &committer, &stage, folder).await?;
            let (followed, moves) = {
                let stage = &*locked(&stage)?;
                let followed = folder.follow(stage, places, before, pass.current(), ingested_at)?;
                (followed, folder.parcel_changes(stage)?)
            };
            // Recorded even with no row moved, so the next follow starts from this snapshot.
            let record = follow_record(pins.code_changes, ingested_at);
            let appended = pass.add(&stage, &[record], Some(CHANGES))?;
            follows.push(json!({
                "table": folder.contract().table_name.as_str(), "from": before, "to": pins.code_changes,
                "prefixes": followed.prefixes, "checked": followed.checked, "moved": followed.moved, "parcels": moves,
                "appended": appended, "seconds": seconds(at),
            }));
        }
    }
    // Each table's one commit of the pass; each folder's plan is decided from its own table.
    for pass in passes.into_values() {
        pass.commit(&committer, &stage).await?;
    }
    drop(stage);
    let changed = !(loaded.is_empty() && follows.is_empty());
    println!(
        "{name}-summary-json {}",
        json!({
            "objects": loaded, "deferred": deferred, "parcels": parcels, "follows": follows, "seconds": seconds(started),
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

    use super::{folder_of, ObjectLane, COURT, ONBID};

    #[test]
    fn a_lane_loads_a_table_from_the_source_its_folder_names_alone() -> anyhow::Result<()> {
        let lanes: [&ObjectLane; 2] = [&COURT, &ONBID];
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
