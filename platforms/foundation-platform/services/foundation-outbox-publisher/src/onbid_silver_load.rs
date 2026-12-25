//! `load-data-go-kr-onbid-silver`: the Silver half of 차세대 온비드 public sale.
//!
//! the AWS lane's `run-onbid-public-auction-silver` runs it after `plan-silver-load-objects` fetched, per table, the Bronze
//! objects its commits do not record; the run's objects are one pass. For each
//! object, oldest first, `DuckDB` inside the publisher builds its rows
//! (`foundation_publisher_silver::onbid_silver_stage`), compared with the table's rows the pass shows
//! it (the head its table's pass opened on and the rows the objects before it added), and adds them
//! to its table's pass: an item list's changed conditions, placed on the served parcels
//! (`place_identity_stage`, the code first, then the address), and the removal markers of a complete
//! list; every other table's changed keys. Then each table commits
//! once (`silver_load_lane::TablePass`), recording every object of the pass even when it holds no
//! row. It was the Spark job `data_go_kr_onbid.py`. The last stdout line
//! is `data-go-kr-onbid-summary-json {json}`, the one the Spark job printed.
//! `run-onbid-public-auction-silver` is the AWS lane's one command (`silver_load_lane::run_passes`
//! over the same plans).

use std::{
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::Context;
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    dataset_folders,
    dataset_object::LandedObject,
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    onbid_silver_stage::{
        compared_changes, plan_dirs, planned_objects, read_object, OnbidSource, PlannedObject,
        Role, ROLES,
    },
    place_identity_stage::{self, PlacePins, TITLE_TABLE},
    process_memory,
    silver_changes::removal_changes_of,
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::gold_versions_support::served_edition;
use crate::silver_load_lane::{contract, locked, seconds, LanePlan, PlanSource, TablePass};
use crate::stage_beside_folder::{beside_folder, beyond_the_parcel};
use foundation_shared_kernel::settings;

const PLAN_ROOT_ENV: &str = "FOUNDATION_PLATFORM_ONBID_PLAN_ROOT";
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_ONBID_PUBLIC_AUCTION_SILVER_OUTPUT_DIR";

/// `place_rows` of the rows `onbid_rows` holds now: their source PNU and the item name (the address
/// the provider writes first), numbered.
fn into_place_rows(stage: &DuckDbParquetStage, keep: bool) -> anyhow::Result<()> {
    let insert = if keep {
        "INSERT INTO place_rows SELECT (SELECT count(*) FROM place_rows) + row_number() OVER (), pnu, item_name, cltr_mng_no, pbct_cdtn_no FROM onbid_rows"
    } else {
        "CREATE OR REPLACE TEMP TABLE place_rows AS SELECT row_number() OVER () AS _row, pnu, item_name AS address, cltr_mng_no, pbct_cdtn_no FROM onbid_rows"
    };
    stage.connection().execute_batch(insert)?;
    Ok(())
}

/// What `object` adds to its table beside `current`, the table's rows as its pass shows them: the relation of the rows to
/// add, after the object's summary line. `rederives`: the pass reads its objects again under a new code version.
///
/// An item list is placed on the parcels on the stage.
fn changed(
    stage: &DuckDbParquetStage,
    source: &OnbidSource,
    object: &PlannedObject,
    (current, rederives): (&str, bool),
    ingested_at: chrono::DateTime<chrono::Utc>,
) -> anyhow::Result<(Value, &'static str)> {
    let table_contract = contract(object.role.table())?;
    let read = read_object(stage, source, table_contract, object, ingested_at)?;
    let mut line = json!({
        "object": object.object_key,
        "role": object.role.name(),
        "rows": read.rows,
        "unrepresented_fields": read.unrepresented_fields,
        "unreadable_answers": read.unreadable_answers,
    });
    let staged = match object.role {
        Role::ItemList => {
            into_place_rows(stage, false)?;
            let grades = place_identity_stage::place(stage)?;
            stage.connection().execute_batch(
                "CREATE OR REPLACE TEMP TABLE onbid_staged AS \
                 SELECT r.* REPLACE (p.pnu AS pnu, p.pnu_basis AS pnu_basis, p.pnu_unresolved_reason AS pnu_unresolved_reason, \
                                     p.register_pnu AS register_pnu) \
                 FROM onbid_rows r JOIN place_rows x USING (cltr_mng_no, pbct_cdtn_no) JOIN place_result p ON p._row = x._row",
            )?;
            let (changes, removed) = removal_changes_of(
                stage,
                table_contract,
                Some(current),
                ("onbid_staged", "onbid_changes"),
                read.complete,
                (
                    &object.object_key,
                    &object.source_snapshot_id,
                    ingested_at.timestamp(),
                ),
            )?;
            line["complete"] = json!(read.complete);
            line["source_coded"] = json!(stage.connection().query_row(
                "SELECT count(*) FROM onbid_rows WHERE pnu IS NOT NULL",
                [],
                |row| row.get::<_, i64>(0)
            )?);
            line["resolved_by_grade"] = json!(grades);
            line["changes"] = json!(changes);
            line["changes_beyond_the_parcel"] =
                json!(beyond_the_parcel(stage, table_contract, "onbid_changes")?);
            line["removed"] = json!(removed);
            "onbid_changes"
        }
        _ => {
            line["changes"] = json!(compared_changes(stage, table_contract, current, rederives)?);
            "onbid_changed"
        }
    };
    // After the load's own rows are placed: the folder's go through the same tables of the resolver.
    let own = match object.role {
        Role::ItemList => "onbid_staged",
        // The role keeps a file once per round it was asked through; the later line is the current one.
        Role::ItemPhoto => {
            "(FROM onbid_rows QUALIFY row_number() OVER (PARTITION BY cltr_mng_no, sha256 ORDER BY source_line_number DESC) = 1)"
        }
        _ => "onbid_rows",
    };
    let landed = LandedObject {
        path: &object.path,
        object_key: &object.object_key,
        source_snapshot_id: &object.source_snapshot_id,
        ingested_at,
    };
    line["folder"] = dataset_folders::object(object.role.folder())
        .and_then(|folder| beside_folder(stage, folder, own, landed))
        .unwrap_or_else(|error| json!({"refused": format!("{error:#}")}));
    Ok((line, staged))
}

/// The run's pass of each role's table, opened by the first object of the role.
type Passes = std::collections::BTreeMap<Role, TablePass>;

struct Run {
    source: OnbidSource,
    committer: LakehouseDataCommitter,
    catalog: IcebergRestCatalog,
    ingested_at: chrono::DateTime<chrono::Utc>,
}

impl Run {
    /// Adds one object's rows to its table's pass, opened by the role's first object; the summary
    /// line of it.
    async fn load(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        object: &PlannedObject,
        passes: &mut Passes,
    ) -> anyhow::Result<Value> {
        let started = Instant::now();
        let table_contract = contract(object.role.table())?;
        let pass = match passes.entry(object.role) {
            std::collections::btree_map::Entry::Occupied(open) => open.into_mut(),
            std::collections::btree_map::Entry::Vacant(absent) => absent.insert(
                TablePass::open(
                    &self.catalog,
                    Some(&self.committer),
                    stage,
                    table_contract,
                    true,
                )
                .await?,
            ),
        };
        let (mut line, staged) = changed(
            &*locked(stage)?,
            &self.source,
            object,
            (pass.current(), pass.rederives()),
            self.ingested_at,
        )?;
        // Recorded with the pass even when it holds no row; an object the table records already
        // is not taken, its rows are at the head.
        line["appended"] = json!(pass.add(
            stage,
            std::slice::from_ref(&object.object_key),
            Some(staged)
        )?);
        line["seconds"] = json!(seconds(started));
        Ok(line)
    }
}

/// Loads the plans under `PLAN_ROOT` (the host's run) and prints the summary line.
pub(crate) async fn run() -> anyhow::Result<()> {
    load(Path::new(&settings::required(PLAN_ROOT_ENV)?))
        .await
        .map(|_| ())
}

/// The lane's command (`silver_load_lane::run_passes`): the host script's plans, load, late check, outcome line.
///
/// # Errors
/// As `run_passes`.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let (window_days, max_objects) = crate::silver_load_lane::silver_load_settings(
        collect::sources::onbid::CONTRACT,
        "data-go-kr-onbid.contract.json",
    )?;
    let source = OnbidSource::compiled()?;
    let sources = ROLES
        .into_iter()
        .map(|role| {
            Ok(PlanSource {
                table: role.table().to_owned(),
                slugs: vec![source.source_slug(role)?],
                window_days,
                max_objects,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let lane = LanePlan {
        name: "onbid-public-auction-silver",
        sources,
        work: Path::new(&settings::required(LANE_OUTPUT_ENV)?).join("plans"),
        always_load: false,
    };
    // A pass that loaded objects changed the tables (their commits record them).
    crate::silver_load_lane::run_passes(&lane, |plan_root, _| async move {
        load(&plan_root).await.map(Into::into)
    })
    .await
}

/// Loads every object the plans under `plan_root` fetched, commits each table once, and prints the summary line;
/// whether it loaded an object (an object the time budget left is the next pass's).
async fn load(plan_root: &Path) -> anyhow::Result<bool> {
    let started = Instant::now();
    let source = OnbidSource::compiled()?;
    let objects = planned_objects(&plan_dirs(plan_root)?, &source)?;
    let budget = Duration::from_secs(source.run_time_budget_seconds()?);
    let committer = LakehouseDataCommitter::from_env().await?;
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        plan_root,
        &LakehouseRead::from_env()?,
    )?);
    locked(&stage)?
        .connection()
        .execute_batch(&source.values_sql())
        .context("DuckDB refused the Onbid value readers")?;
    // One instant for the run, as the Spark job took one.
    let ingested_at = chrono::Utc::now();
    let mut summary = json!({
        "job": "load-data-go-kr-onbid-silver",
        "engine": "duckdb",
        "status": "loaded",
        "objects": [],
    });
    let run = Run {
        source,
        committer,
        catalog,
        ingested_at,
    };
    if objects.iter().any(|object| object.role == Role::ItemList) {
        // The code becomes the current pnu here; the inputs are read once a run,
        // the parcels cut to the PNUs these objects can ask about.
        let pins = PlacePins::pin(&run.catalog, served_edition(&run.catalog).await?).await?;
        let stage = &*locked(&stage)?;
        // Each input is read once a run; how long each took is in the summary.
        let step = Instant::now();
        place_identity_stage::load_reference(stage, &pins)?;
        let reference_seconds = seconds(step);
        stage.connection().execute_batch(
            "CREATE OR REPLACE TEMP TABLE place_rows (_row BIGINT, pnu VARCHAR, address VARCHAR, cltr_mng_no VARCHAR, pbct_cdtn_no BIGINT)",
        )?;
        let item_contract = contract(Role::ItemList.table())?;
        let step = Instant::now();
        for object in objects
            .iter()
            .filter(|object| object.role == Role::ItemList)
        {
            read_object(stage, &run.source, item_contract, object, ingested_at)?;
            into_place_rows(stage, true)?;
        }
        let item_objects_seconds = seconds(step);
        let step = Instant::now();
        place_identity_stage::offers(stage)?;
        let offers_seconds = seconds(step);
        let step = Instant::now();
        let read =
            place_identity_stage::read_served(stage, &pins, contract(TITLE_TABLE.as_str())?)?;
        summary["place_seconds"] = json!({
            "reference": reference_seconds, "item_objects": item_objects_seconds,
            "offers": offers_seconds, "served_parcels_and_titles": seconds(step),
        });
        summary["parcels_read"] = json!({"asked": read.asked, "held": read.held});
        summary["place_pins"] = json!({
            "code_changes": pins.code_changes, "dong_names": pins.dong_names,
            "parcels": pins.parcels, "titles": pins.titles, "served": pins.served_snapshot_id,
        });
    }
    let mut passes = Passes::new();
    let mut loaded = Vec::with_capacity(objects.len());
    let mut deferred = 0_u64;
    for object in &objects {
        if started.elapsed() >= budget {
            // Not started before the run's time budget: not in the pass, so unrecorded, and the
            // next run's plan owes it.
            deferred += 1;
            continue;
        }
        loaded.push(run.load(&stage, object, &mut passes).await?);
    }
    // Each table's one commit of the pass; each role's plan is decided from its own table.
    for pass in passes.into_values() {
        pass.commit(&run.committer, &stage).await?;
    }
    drop(stage);
    let changed = !loaded.is_empty();
    summary["objects"] = Value::Array(loaded);
    summary["deferred"] = json!(deferred);
    summary["seconds"] = json!(seconds(started));
    // The unit's limit is set from this: the most its cgroup held this run.
    summary["memory_peak_bytes"] = json!(process_memory::cgroup_peak_bytes());
    println!("data-go-kr-onbid-summary-json {summary}");
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use foundation_publisher_silver::silver_load_pass::PassRows;

    use super::*;
    use crate::stage_beside_folder::synthetic;

    /// A run of one object a role, and the run after a code change: what the load runs over the stage for each table, but
    /// for its reads of the catalog.
    #[test]
    fn every_table_goes_through_the_load_beside_its_folder() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(directory.path())?;
        let source = OnbidSource::compiled()?;
        stage.connection().execute_batch(&source.values_sql())?;
        synthetic::reference(&stage)?;
        let ingested_at = chrono::Utc::now();
        let mut objects = Vec::new();
        for role in ROLES {
            let object = PlannedObject {
                object_key: format!("bronze/source=synthetic/{}.gz", role.name()),
                role,
                source_snapshot_id: "20990102T030405Z".to_owned(),
                path: synthetic::landed(
                    directory.path(),
                    &format!("onbid_silver_stage/fixtures/{}.jsonl", role.name()),
                )?,
            };
            if role == Role::ItemList {
                read_object(
                    &stage,
                    &source,
                    contract(role.table())?,
                    &object,
                    ingested_at,
                )?;
                into_place_rows(&stage, false)?;
                place_identity_stage::offers(&stage)?;
                synthetic::served(&stage)?;
            }
            objects.push((
                object,
                PassRows::open(&stage, contract(role.table())?, None)?,
            ));
        }
        let mut differences = Vec::new();
        for rederives in [false, true] {
            for (object, pass) in &objects {
                let (line, staged) = changed(
                    &stage,
                    &source,
                    object,
                    (pass.current(), rederives),
                    ingested_at,
                )?;
                pass.add(&stage, staged)?;
                differences.extend(synthetic::difference(object.role.table(), &line["folder"]));
            }
        }
        assert_eq!(differences, Vec::<String>::new());
        Ok(())
    }
}
