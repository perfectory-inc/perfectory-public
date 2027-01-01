//! `run-parcel-registry`: the editions `silver.parcel_registry` does not hold yet.
//!
//! Each edition `silver.parcel_boundary` holds is registered in turn, oldest first, one step per
//! region (bootstrap, advance or upgrade, chosen from what the registry as of the edition holds).
//! `DuckDB` inside the publisher builds the step
//! (`foundation_publisher_silver::parcel_registry_stage`) on the registry at the head its pass opened
//! on, and the publisher appends it in the table's one commit of that pass, which records the run's
//! id, so the same step is never appended twice (`silver_load_lane::TablePass`). Which registered
//! edition is served is the place release's choice (`place_id_versions_build`), never this lane's.
//!
//! Before the first step it asks whether the lineage the steps read is the one the lineage lane would
//! derive now ([`lineage_owed`]); while it is not, the run writes nothing and waits. An edition that draws a 동
//! nothing says the origin of is not registered either ([`unknown_origin`]): the edition before it stays served.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};

use anyhow::Context;
use chrono::{DateTime, Duration, Utc};
use foundation_publisher_core::{
    acceptance_gates::threshold, code_change, lakehouse_data_commit::LakehouseDataCommitter, pipes,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    land_transfer_relation_stage::{reads_history, HISTORY_TABLE, RELATION_TABLE},
    parcel_lineage_schedule::{owed, Edition, LineageSources},
    parcel_lineage_stage::link_methods,
    parcel_registry_stage::{
        advance_regions, build_step, editions, ledger_unready, loaded_at, missing_regions,
        relations, unknown_dongs, unregistered_sidos, Pins, StepRequest, UnknownDong,
        BOUNDARY_TABLE, LINEAGE_RUN_TABLE, LINEAGE_TABLE, TABLE,
    },
    process_memory,
};
use foundation_shared_kernel::settings;
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::json;

use crate::silver_load_lane::{contract, head, input_pin, locked, pinned, seconds, TablePass};

/// The AWS lane's work directory (`<env_prefix>_OUTPUT_DIR`, collect_lane.py).
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_PARCEL_REGISTRY_OUTPUT_DIR";
/// No edition is registered with a 동 of unknown origin.
const UNKNOWN_DONG_GATE: &str = "parcel_edition_unknown_dong";

/// A region's 시도, comma-joined by [`advance_regions`].
fn sido(text: &str) -> Vec<String> {
    text.split(',').map(str::to_owned).collect()
}

struct Opened {
    committer: LakehouseDataCommitter,
    catalog: IcebergRestCatalog,
    stage: Mutex<DuckDbParquetStage>,
    pins: Pins,
}

/// The catalog, a stage under `stage_dir`, and the heads of the three tables, pinned once. The catalog is the
/// one the environment names: the current one, or Lakekeeper with the lane's client (#1902's class).
async fn open(stage_dir: &Path) -> anyhow::Result<Opened> {
    let committer = LakehouseDataCommitter::from_env().await?;
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        stage_dir,
        &LakehouseRead::from_env()?,
    )?);
    let pins = Pins {
        registry: head(&catalog, TABLE).await?,
        boundaries: pinned(&catalog, BOUNDARY_TABLE).await?,
        lineage: input_pin(&catalog, LINEAGE_TABLE).await?,
        ledger: input_pin(
            &catalog,
            lakehouse_domain::SILVER_LAND_FOREST_REGISTER.table_name,
        )
        .await?,
        lineage_run: input_pin(&catalog, LINEAGE_RUN_TABLE).await?,
    };
    Ok(Opened {
        committer,
        catalog,
        stage,
        pins,
    })
}

/// What one edition's regions came to.
#[derive(Default)]
struct Registered {
    /// Whether a step appended rows.
    changed: bool,
    /// Each step's summary.
    steps: Vec<serde_json::Value>,
    /// Why the edition's regions wait, when they do.
    waits: Option<String>,
}

/// The lane's command, forward only: the registry's ids are what is served and are never built here
/// from an empty table, so until it holds a snapshot the lane waits. From the newest edition it
/// holds whole, each later one is registered in turn: a region advances over the lineage pair from
/// the edition before (`advance_regions`), so an edition is never skipped, and the first one that
/// cannot be registered whole ends the run.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let stage_dir = PathBuf::from(settings::required(LANE_OUTPUT_ENV)?).join("stage");
    let (editions, whole) = {
        let opened = open(&stage_dir).await?;
        if opened.pins.registry.is_none() {
            println!("parcel-registry-waiting the registry holds no snapshot: it is migrated from Basin, not built here");
            pipes::outcome("waiting", None);
            return Ok(());
        }
        let stage = &*locked(&opened.stage)?;
        let (registry, boundaries) = relations(stage, contract(TABLE.as_str())?, opened.pins)?;
        let editions = editions(stage.connection(), &boundaries)?;
        let mut whole = None;
        for (index, edition) in editions.iter().enumerate().rev() {
            if unregistered_sidos(stage.connection(), &registry, &boundaries, edition)?.is_empty() {
                whole = Some(index);
                break;
            }
        }
        (editions, whole)
    };
    println!(
        "parcel-registry-probe {}",
        json!({"editions": editions, "registered": whole.map(|index| &editions[index])})
    );
    if let Some(why) = lineage_owed(&stage_dir, &editions, whole.unwrap_or(0)).await? {
        println!("parcel-registry-waiting {why}");
        pipes::not_ready(&why);
        pipes::outcome("waiting", None);
        return Ok(());
    }
    let mut changed = false;
    let mut steps = Vec::new();
    for (index, edition) in editions
        .iter()
        .enumerate()
        .skip(whole.map_or(0, |held| held + 1))
    {
        let through = &editions[..=index];
        let registered = register(&stage_dir, edition, through).await?;
        changed |= registered.changed;
        steps.extend(registered.steps);
        if let Some(why) = registered.waits {
            println!("parcel-registry-waiting {why}");
            if !changed {
                pipes::outcome("waiting", None);
                return Ok(());
            }
            break;
        }
    }
    pipes::outcome(
        if changed { "changed" } else { "unchanged" },
        // Forward only: an edition registered under the rules in force (`id_rules_version`) keeps its ids, and one of
        // older rules was unregistered above, so a run that reaches here leaves nothing new code owes.
        Some(&code_change::settled(
            json!({ "steps": steps }),
            code_change::rebuild()?.as_deref(),
        )),
    );
    Ok(())
}

/// Why the lineage must be derived again before an edition after `editions[from]` is registered over it;
/// `None` when it stands, or no edition is left to register.
async fn lineage_owed(
    stage_dir: &Path,
    editions: &[String],
    from: usize,
) -> anyhow::Result<Option<String>> {
    if from + 1 >= editions.len() {
        return Ok(None);
    }
    let opened = open(stage_dir).await?;
    // The lineage's lane reads the movement history into the relation lines first, then derives.
    let history = pinned(&opened.catalog, HISTORY_TABLE).await?;
    let built = opened
        .catalog
        .load_ingested_batch_objects(RELATION_TABLE)
        .await?
        .with_context(|| format!("{RELATION_TABLE} does not exist"))?;
    if !reads_history(&built, history) {
        return Ok(Some(format!(
            "{RELATION_TABLE} was built before {HISTORY_TABLE} changed: run lineage_derive first"
        )));
    }
    let pins = crate::parcel_lineage_derive::pins(&opened.catalog).await?;
    let stage = &*locked(&opened.stage)?;
    owed(
        stage,
        &LineageSources::at(stage, pins)?,
        editions,
        from,
        &link_methods()?,
    )
}

/// Registers `edition` in every region that lacks it; `through` ends with it.
async fn register(
    stage_dir: &Path,
    edition: &str,
    through: &[String],
) -> anyhow::Result<Registered> {
    let to_date = Edition::of_snapshot(edition)?.date;
    let table_contract = contract(TABLE.as_str())?;
    let (missing, waiting, unready) = {
        let opened = open(stage_dir).await?;
        let stage = &*locked(&opened.stage)?;
        // Only the oldest edition issues a region its first ids. A 시도 a later one adds is another's
        // successor (29 and 46 -> 12): it takes their ids over the lineage, or waits for it.
        let missing = if through.len() == 1 {
            missing_regions(stage, table_contract, opened.pins, edition, through)?
        } else {
            Vec::new()
        };
        let waiting = advance_regions(stage, table_contract, opened.pins, edition, through)?;
        // An advance reads the land and forest ledger for the parcels the edition lacks:
        // until one dated on or after the edition is in, every advance waits, and the
        // not-ready check brings the lane back.
        let regions = waiting
            .iter()
            .flat_map(|region| sido(&region.to_sido))
            .collect::<Vec<_>>();
        let unready = if regions.is_empty() {
            None
        } else {
            ledger_unready(stage, opened.pins, &to_date, &regions)?
        };
        (missing, waiting, unready)
    };
    let mut registered = Registered::default();
    let request = |to_sido| StepRequest {
        to_snapshot: edition.to_owned(),
        to_date: to_date.clone(),
        to_sido,
        from_sido: None,
        from_snapshot: None,
        bootstrap: false,
    };
    for (to_sido, _) in missing {
        let request = StepRequest {
            bootstrap: true,
            ..request(vec![to_sido])
        };
        registered.add(step(stage_dir, &request, through).await?);
    }
    if let Some(why) = unready {
        registered.ask_again(why);
        return Ok(registered);
    }
    if !waiting.is_empty() {
        // Not asked again by the clock: what ends the wait is a record, and its arrival starts the lane.
        registered.waits = unknown_origin(stage_dir, edition).await?;
        if registered.waits.is_some() {
            return Ok(registered);
        }
    }
    for region in waiting {
        let request = StepRequest {
            from_sido: Some(sido(&region.from_sido)),
            from_snapshot: Some(region.from_snapshot),
            ..request(sido(&region.to_sido))
        };
        registered.add(step(stage_dir, &request, through).await?);
    }
    let opened = open(stage_dir).await?;
    let stage = &*locked(&opened.stage)?;
    let (registry, boundaries) = relations(stage, table_contract, opened.pins)?;
    let left = unregistered_sidos(stage.connection(), &registry, &boundaries, edition)?;
    if !left.is_empty() {
        registered.ask_again(format!(
            "{edition} has no lineage pair to register 시도 {} over",
            left.join(", ")
        ));
    }
    Ok(registered)
}

/// Why `edition` is not registered while nothing says where one of its 동 came from ([`unknown_dongs`]); `None`
/// when all are told.
///
/// Either way the registry's check says so ([`UNKNOWN_DONG_GATE`]). A refusal names the edition's wait and its day, so
/// the alarm of a failed check, sent again for a name it has not told, is sent once a day the lane runs.
async fn unknown_origin(stage_dir: &Path, edition: &str) -> anyhow::Result<Option<String>> {
    let table_contract = contract(TABLE.as_str())?;
    let opened = open(stage_dir).await?;
    let history = pinned(&opened.catalog, HISTORY_TABLE).await?;
    let stage = &*locked(&opened.stage)?;
    let dongs = unknown_dongs(stage, table_contract, opened.pins, history, edition)?;
    let (_, boundaries) = relations(stage, table_contract, opened.pins)?;
    // A day of the wait is one of the Korean calendar, the first the day the edition came in.
    let day = |at: DateTime<Utc>| (at + Duration::hours(9)).date_naive();
    let days = day(Utc::now()) - day(loaded_at(stage.connection(), &boundaries, edition)?);
    let waits = waits_for(
        &Edition::of_snapshot(edition)?.name,
        &dongs,
        days.num_days() + 1,
    );
    pipes::gate_verdict(
        UNKNOWN_DONG_GATE,
        TABLE.as_str(),
        threshold(UNKNOWN_DONG_GATE, "unknown_dongs")?
            .admits(f64::from(u32::try_from(dongs.len())?)),
        [
            ("edition".to_owned(), json!(edition)),
            ("unknown_dongs".to_owned(), json!(dongs)),
        ]
        .into_iter()
        .chain(waits.iter().map(|why| ("names".to_owned(), json!(why)))),
    )?;
    Ok(waits)
}

/// What the alarm says of an edition that waits: its 동 of most parcels, how many more, and since when.
///
/// One name of the check, so it holds no `, `.
fn waits_for(edition: &str, dongs: &[UnknownDong], days: i64) -> Option<String> {
    let (most, others) = dongs.split_first()?;
    let place = most.name.as_ref().map_or_else(
        || most.code.clone(),
        |name| format!("{name}({})", most.code),
    );
    let others = if others.is_empty() {
        String::new()
    } else {
        let lots: i64 = others.iter().map(|dong| dong.lots).sum();
        format!(" 외 {}곳 {lots}필지", others.len())
    };
    Some(format!(
        "{edition} 지적도 등록 {days}일째 기다림: 어디서 왔는지 기록이 없는 동 {place} {}필지{others}",
        most.lots
    ))
}

impl Registered {
    /// The edition's regions wait for `why`, and the not-ready check brings the lane back until they do not.
    fn ask_again(&mut self, why: String) {
        pipes::not_ready(&why);
        self.waits = Some(why);
    }

    fn add(&mut self, (appended, summary): (bool, serde_json::Value)) {
        self.changed |= appended;
        self.steps.push(summary);
    }
}

/// Builds and appends the step of `request` and prints the summary line; whether it appended, and the
/// summary.
async fn step(
    stage_dir: &Path,
    request: &StepRequest,
    through: &[String],
) -> anyhow::Result<(bool, serde_json::Value)> {
    let started = Instant::now();
    let opened = open(stage_dir).await?;
    let table_contract = contract(TABLE.as_str())?;
    // A table is born on its first commit, as the Spark job made it.
    opened
        .committer
        .create_table_if_absent(table_contract)
        .await?;
    // The step is built on the registry at the head its commit is made on.
    let mut pass = TablePass::open(
        &opened.catalog,
        Some(&opened.committer),
        &opened.stage,
        table_contract,
        false,
    )
    .await?;
    let pins = Pins {
        registry: pass.head(),
        ..opened.pins
    };
    // One instant for the step, to the second, as the Spark job took one.
    let recorded_at = DateTime::from_timestamp(Utc::now().timestamp(), 0)
        .context("the clock names no instant")?;
    let step = build_step(
        &*locked(&opened.stage)?,
        table_contract,
        pins,
        request,
        through,
        recorded_at,
    )?;
    // Recorded by the run's id: the same inputs give the same id, and a step the table already
    // holds appends nothing. A step with no row writes nothing at all.
    let appended = if step.rows > 0 {
        pass.add(
            &opened.stage,
            std::slice::from_ref(&step.derivation_run_id),
            Some("registry_staged"),
        )?;
        pass.commit(&opened.committer, &opened.stage)
            .await?
            .appended
    } else {
        false
    };
    drop(opened.stage);
    let mut summary = json!({
        "job": "parcel_registry_to_silver",
        "engine": "duckdb",
        "mode": step.mode.name(),
        "rows": step.rows,
        "snapshot_parcels": step.snapshot_parcels,
        "derivation_run_id": step.derivation_run_id,
        "appended": appended,
        "to_snapshot_id": request.to_snapshot,
        "seconds": seconds(started),
        // The unit's limit is set from this: the most its cgroup held this run.
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    for (name, value) in &step.counts {
        summary[name] = json!(value);
    }
    println!("parcel-registry-summary-json {summary}");
    Ok((appended, summary))
}

#[cfg(test)]
mod tests {
    use super::{waits_for, UnknownDong};

    /// The alarm takes a check's names apart at `, ` and tells one it has not told: what a wait says is one of them,
    /// and another each day.
    #[test]
    fn what_a_wait_says_is_one_name_and_another_each_day() {
        let dong = |code: &str, name: Option<&str>, lots| UnknownDong {
            code: code.to_owned(),
            name: name.map(str::to_owned),
            lots,
        };
        assert_eq!(waits_for("202612", &[], 1), None);
        let one = [dong("9999940100", Some("가상리"), 120)];
        assert_eq!(
            waits_for("202612", &one, 1).as_deref(),
            Some("202612 지적도 등록 1일째 기다림: 어디서 왔는지 기록이 없는 동 가상리(9999940100) 120필지")
        );
        assert_ne!(waits_for("202612", &one, 1), waits_for("202612", &one, 2));
        let three = [
            dong("9999940100", None, 120),
            dong("9999940200", Some("가상동"), 30),
            dong("9999940300", None, 5),
        ];
        assert_eq!(
            waits_for("202612", &three, 3).as_deref(),
            Some("202612 지적도 등록 3일째 기다림: 어디서 왔는지 기록이 없는 동 9999940100 120필지 외 2곳 35필지")
        );
    }
}
