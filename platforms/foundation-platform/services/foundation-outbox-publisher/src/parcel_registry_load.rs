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
//! derive now ([`lineage_owed`]); while it is not, the run writes nothing and waits.
//!
//! Once the newest edition is registered whole, the lots only the land and forest ledger holds come in beside it
//! ([`add_from_ledger`]).

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};

use anyhow::Context;
use chrono::{DateTime, Utc};
use foundation_publisher_core::{code_change, lakehouse_data_commit::LakehouseDataCommitter};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    land_transfer_relation_stage::{reads_history, HISTORY_TABLE, RELATION_TABLE},
    parcel_lineage_schedule::{owed, Edition, LineageSources},
    parcel_lineage_stage::link_methods,
    parcel_registry_stage::{
        advance_regions, build_step, editions, ledger_regions, ledger_run_id, ledger_unready,
        missing_regions, relations, unregistered_sidos, LedgerSources, Pins, StepRequest,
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
            lakehouse_domain::SILVER_LAND_FOREST_LEDGER.table_name,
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
            foundation_publisher_core::pipes::outcome("waiting", None);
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
        foundation_publisher_core::pipes::not_ready(&why);
        foundation_publisher_core::pipes::outcome("waiting", None);
        return Ok(());
    }
    let mut found = Registered::default();
    for (index, edition) in editions
        .iter()
        .enumerate()
        .skip(whole.map_or(0, |held| held + 1))
    {
        found.absorb(register(&stage_dir, edition, &editions[..=index]).await?);
        if found.waits.is_some() {
            break;
        }
    }
    if found.waits.is_none() {
        found.absorb(add_from_ledger(&stage_dir, &editions).await?);
    }
    let Registered {
        changed,
        steps,
        waits,
    } = found;
    if let Some(why) = waits {
        println!("parcel-registry-waiting {why}");
        foundation_publisher_core::pipes::not_ready(&why);
        if !changed {
            foundation_publisher_core::pipes::outcome("waiting", None);
            return Ok(());
        }
    }
    foundation_publisher_core::pipes::outcome(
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
    let history = pinned(&opened.catalog, HISTORY_TABLE).await?;
    if let Some(why) = relations_behind(&opened.catalog, history).await? {
        return Ok(Some(why));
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

/// Why the relation lines do not say what the movement history at `history` does, or `None` when they do: the
/// lineage's lane reads the history into them first, then derives.
async fn relations_behind(
    catalog: &IcebergRestCatalog,
    history: i64,
) -> anyhow::Result<Option<String>> {
    let built = catalog
        .load_ingested_batch_objects(RELATION_TABLE)
        .await?
        .with_context(|| format!("{RELATION_TABLE} does not exist"))?;
    Ok((!reads_history(&built, history)).then(|| {
        format!(
            "{RELATION_TABLE} was built before {HISTORY_TABLE} changed: run lineage_derive first"
        )
    }))
}

/// Adds the lots only the land and forest ledger holds beside the newest of `editions`, which is registered whole.
///
/// A new lot is in the ledger weeks before an edition draws it. Every table and document of a place is built again when the
/// registry is released, so a region takes its lots once an edition, in the release the edition makes itself.
async fn add_from_ledger(stage_dir: &Path, editions: &[String]) -> anyhow::Result<Registered> {
    let mut added = Registered::default();
    let Some(edition) = editions.last() else {
        return Ok(added);
    };
    let to_date = Edition::of_snapshot(edition)?.date;
    let opened = open(stage_dir).await?;
    let sources = LedgerSources {
        lineage: crate::parcel_lineage_derive::pins(&opened.catalog).await?,
        history: pinned(&opened.catalog, HISTORY_TABLE).await?,
    };
    let recorded = opened
        .catalog
        .load_ingested_batch_objects(TABLE)
        .await?
        .with_context(|| format!("{TABLE} does not exist"))?;
    let (owed, unready) = {
        let stage = &*locked(&opened.stage)?;
        let mut owed = Vec::new();
        for (to_sido, from_sido) in ledger_regions(stage, opened.pins, editions)? {
            let request = StepRequest {
                to_snapshot: edition.clone(),
                to_date: to_date.clone(),
                to_sido: sido(&to_sido),
                from_sido: Some(sido(&from_sido)),
                from_snapshot: None,
                bootstrap: false,
                ledger: Some(sources),
            };
            let run_id = ledger_run_id(&request)?;
            if code_change::owed(&recorded, std::iter::once(run_id.as_str()), None) {
                owed.push(request);
            }
        }
        let regions = owed
            .iter()
            .flat_map(|request| request.to_sido.clone())
            .collect::<Vec<_>>();
        let unready = if regions.is_empty() {
            None
        } else {
            ledger_unready(stage, opened.pins, &to_date, &regions)?
        };
        (owed, unready)
    };
    if owed.is_empty() {
        return Ok(added);
    }
    added.waits = match unready {
        None => relations_behind(&opened.catalog, sources.history).await?,
        unready => unready,
    };
    drop(opened);
    if added.waits.is_none() {
        for request in owed {
            added.add(step(stage_dir, &request, editions).await?);
        }
    }
    Ok(added)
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
        ledger: None,
    };
    for (to_sido, _) in missing {
        let request = StepRequest {
            bootstrap: true,
            ..request(vec![to_sido])
        };
        registered.add(step(stage_dir, &request, through).await?);
    }
    if unready.is_some() {
        registered.waits = unready;
        return Ok(registered);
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
        registered.waits = Some(format!(
            "{edition} has no lineage pair to register 시도 {} over",
            left.join(", ")
        ));
    }
    Ok(registered)
}

impl Registered {
    fn add(&mut self, (appended, summary): (bool, serde_json::Value)) {
        self.changed |= appended;
        self.steps.push(summary);
    }

    /// Takes over what `next` came to.
    fn absorb(&mut self, next: Self) {
        self.changed |= next.changed;
        self.steps.extend(next.steps);
        self.waits = next.waits;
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
