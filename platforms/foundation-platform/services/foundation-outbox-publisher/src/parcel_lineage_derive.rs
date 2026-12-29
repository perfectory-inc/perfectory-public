//! `derive-parcel-lineage`: the scheduled parcel lineage derivation.
//!
//! the AWS lane's `run-lineage-stewardship` runs it once a day. For each consecutive pair of the parcel
//! editions the source contract holds it pins the current heads of the inputs once, groups the
//! sido prefixes, and derives each group `silver.parcel_lineage` does not hold yet: `DuckDB` inside
//! the publisher reads the pinned inputs and applies the rules
//! (`foundation_publisher_silver::parcel_lineage_stage`), and the publisher appends the rows in one
//! Iceberg commit per group. It was the Spark jobs `parcel_lineage_scheduled.py`
//! and `parcel_lineage_to_silver.py`.
//!
//! No group starts after the deadline; the next run continues where this one stopped. A vanished
//! 동 code no official pair carries refuses no group: its lots stay unlinked, and the run names the
//! codes and counts the lots (`unpaired`, and the `parcel-lineage-unpaired` lines).
//! The earliest pair's window opens at the start of the history (rules v3).

use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use anyhow::{bail, Context};
use foundation_publisher_core::lakehouse_data_commit::{
    AppendOutcome, DataAppend, LakehouseDataCommitter, TableShape,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    parcel_lineage_schedule::{
        edition_pairs, pair_groups, standing, Edition, LineageSources, Standing, BOUNDARIES_TABLE,
        CODE_CHANGE_TABLE, NUMBER_CHANGE_TABLE, RELATION_TABLE,
    },
    parcel_lineage_stage::{
        derivation_run_id, link_methods, load_inputs, rules_version, run_markers, stage_group,
        LineageGroup, LineagePins, LinkMethod, LINEAGE_RUN_TABLE, LINEAGE_TABLE,
    },
    row_account_count::staged_account,
};
use foundation_shared_kernel::settings;
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::silver_load_lane::pinned;

const SUMMARY_ENV: &str = foundation_shared_kernel::settings::names::PARCEL_LINEAGE_SUMMARY;
const DEADLINE_ENV: &str =
    foundation_shared_kernel::settings::names::PARCEL_LINEAGE_DEADLINE_MINUTES;

/// What one run needs to derive and append a group.
///
/// `DuckDB`'s connection is not shared between threads, so the stage sits behind a lock that is
/// taken for each synchronous step and never held across an await.
struct Run<'a> {
    stage: &'a Mutex<DuckDbParquetStage>,
    committer: &'a LakehouseDataCommitter,
    catalog: &'a IcebergRestCatalog,
    contract: &'a LakehouseTableContract,
    shape: &'a TableShape,
    /// The run markers' table (`silver.parcel_lineage_run`).
    run_contract: &'a LakehouseTableContract,
    run_shape: &'a TableShape,
    /// The link methods in force (`parcel-lineage.contract.json`).
    methods: &'a [LinkMethod],
}

impl Run<'_> {
    fn stage(&self) -> anyhow::Result<MutexGuard<'_, DuckDbParquetStage>> {
        self.stage
            .lock()
            .map_err(|_| anyhow::anyhow!("an earlier step of the derivation panicked"))
    }
}

/// The snapshots the inputs of a pair are read at now.
pub(crate) async fn pins(catalog: &IcebergRestCatalog) -> anyhow::Result<LineagePins> {
    Ok(LineagePins {
        boundaries: pinned(catalog, BOUNDARIES_TABLE).await?,
        code_changes: pinned(catalog, CODE_CHANGE_TABLE).await?,
        relations: pinned(catalog, RELATION_TABLE).await?,
        number_changes: pinned(catalog, NUMBER_CHANGE_TABLE).await?,
    })
}

fn group_json(from_sido: &[String], to_sido: &[String]) -> serde_json::Map<String, Value> {
    let mut group = serde_json::Map::new();
    group.insert("from_sido".to_owned(), json!(from_sido.join(",")));
    group.insert("to_sido".to_owned(), json!(to_sido.join(",")));
    group
}

/// Appends `file` to `table` once, as batch `batch`: whether it was appended now.
async fn append_once(
    run: &Run<'_>,
    table: lakehouse_domain::TableName,
    contract: &LakehouseTableContract,
    file: &foundation_publisher_core::lakehouse_data_commit::StagedFile,
    batch: &str,
) -> anyhow::Result<bool> {
    // The re-run guard, read the way every load reads it, now: an earlier group of
    // this run has moved `main` since the run began.
    let already_ingested = run
        .catalog
        .load_ingested_batch_objects(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?;
    // An events table keeps every row: each row of the file is read and kept, none replaced.
    let account = staged_account(
        &foundation_publisher_silver::duckdb::Connection::open_in_memory()?,
        contract,
        std::slice::from_ref(file),
        None,
    )?;
    let outcome = run
        .committer
        .append(DataAppend {
            table_name: table,
            contract,
            files: std::slice::from_ref(file),
            batch: &[batch.to_owned()],
            already_ingested: &already_ingested,
            summary: std::collections::BTreeMap::new(),
            account: &account,
        })
        .await?;
    Ok(matches!(outcome, AppendOutcome::Appended { .. }))
}

/// Derives one group with `methods` and appends it once, then its run marker; what the summary
/// keeps of it. `derived_at` is an instant before the `pins`: evidence that comes in while the run
/// derives is newer than it, so the next run derives the group again (`standing`).
///
/// With no method there is nothing to read or link: the run is only marked, with no row, so the
/// group's readers stop reading the rows an earlier run made.
async fn derive_one(
    run: &Run<'_>,
    group: &LineageGroup,
    pins: LineagePins,
    methods: &[LinkMethod],
    derived_at: chrono::DateTime<chrono::Utc>,
) -> anyhow::Result<Value> {
    let rules = rules_version(methods);
    let (staged, marker) = {
        let stage = run.stage()?;
        let staged = if methods.is_empty() {
            None
        } else {
            load_inputs(&stage, LAKEHOUSE_CATALOG, group, pins)?;
            Some(stage_group(
                &stage, run.shape, group, pins, methods, derived_at,
            )?)
        };
        let (run_id, rows_by_sido) = match &staged {
            Some(staged) => (
                staged.derivation_run_id.clone(),
                staged.rows_by_sido.clone(),
            ),
            None => (
                derivation_run_id(group, pins, &rules)?,
                group.to_sido.iter().map(|sido| (sido.clone(), 0)).collect(),
            ),
        };
        let (marker_id, query) = run_markers(group, &run_id, &rules, derived_at, &rows_by_sido)?;
        let file = stage.write(run.run_shape, &query, &marker_id)?;
        (staged, (run_id, marker_id, file))
    };
    let (run_id, marker_id, marker_file) = marker;
    let appended = match staged.as_ref().and_then(|staged| staged.file.as_ref()) {
        None => false,
        Some(file) => append_once(run, LINEAGE_TABLE, run.contract, file, &run_id).await?,
    };
    // After the rows: a marker names a run whose rows the table holds.
    let marked = append_once(
        run,
        LINEAGE_RUN_TABLE,
        run.run_contract,
        &marker_file,
        &marker_id,
    )
    .await?;
    let Some(staged) = staged else {
        return Ok(
            json!({"derivation_run_id": run_id, "rows": 0, "appended": false, "marked": marked}),
        );
    };
    Ok(json!({
        "derivation_run_id": staged.derivation_run_id,
        "rows": staged.rows,
        "appended": appended,
        "marked": marked,
        "links_by_relation": staged.summary.links_by_relation,
        "links_by_method": staged.summary.links_by_method,
        "not_linked": staged.summary.not_linked,
        "reconciliation": staged.summary.reconciliation,
        "unpaired": staged.summary.unpaired,
    }))
}

/// One pair's groups: held ones skipped, none started after `deadline`.
async fn run_pair(
    run: &Run<'_>,
    from: &Edition,
    to: &Edition,
    from_start: bool,
    deadline: Instant,
) -> anyhow::Result<Value> {
    // One set of pins per pair: every group of it reads the same inputs.
    let read_at = chrono::Utc::now();
    let pins = pins(run.catalog).await?;
    let (sources, groups) = {
        let stage = run.stage()?;
        let sources = LineageSources::at(&stage, pins)?;
        let groups = pair_groups(&stage, &sources, from, to, from_start)?;
        (sources, groups)
    };
    let Some(groups) = groups else {
        println!(
            "parcel-lineage-waiting {}->{}: {} is not loaded into silver.parcel_boundary yet",
            from.name, to.name, to.name
        );
        return Ok(
            json!({"from": from.name, "to": to.name, "waiting": "not loaded into silver.parcel_boundary"}),
        );
    };
    let (mut derived, mut held, mut deferred) = (vec![], vec![], vec![]);
    for group in groups {
        let mut entry = group_json(&group.from_sido, &group.to_sido);
        let Standing { reaching, owed } = standing(&*run.stage()?, &sources, &group, run.methods)?;
        entry.insert("rules_version".to_owned(), json!(rules_version(&reaching)));
        if owed.is_none() {
            held.push(Value::Object(entry));
        } else if Instant::now() >= deadline {
            deferred.push(Value::Object(entry));
        } else {
            match derive_one(run, &group, pins, &reaching, read_at).await? {
                Value::Object(outcome) => {
                    entry.extend(outcome);
                    derived.push(Value::Object(entry));
                }
                other => bail!("a derivation's outcome is not an object: {other}"),
            }
        }
    }
    Ok(json!({
        "from": from.name, "to": to.name,
        "pins": {
            "boundaries_from": {"table": BOUNDARIES_TABLE, "snapshot_id": pins.boundaries},
            "boundaries_to": {"table": BOUNDARIES_TABLE, "snapshot_id": pins.boundaries},
            "code_changes": {"table": CODE_CHANGE_TABLE, "snapshot_id": pins.code_changes},
            "number_changes": {"table": NUMBER_CHANGE_TABLE, "snapshot_id": pins.number_changes},
            "relations": {"table": RELATION_TABLE, "snapshot_id": pins.relations},
        },
        "derived": derived, "held": held, "deferred": deferred,
    }))
}

/// The lots of every derived group that codes no official pair carries left unlinked.
fn unpaired_lots(pairs: &[Value]) -> u64 {
    pairs
        .iter()
        .flat_map(|pair| pair["derived"].as_array().into_iter().flatten())
        .map(|group| group["unpaired"]["lots"].as_u64().unwrap_or(0))
        .sum()
}

fn count(pairs: &[Value], key: &str) -> usize {
    pairs
        .iter()
        .map(|pair| pair[key].as_array().map_or(0, Vec::len))
        .sum()
}

/// Derives every group of every edition pair the lineage does not hold yet and writes the summary.
pub(crate) async fn run() -> anyhow::Result<()> {
    let summary_path = settings::required(SUMMARY_ENV)?;
    let minutes: f64 = settings::required(DEADLINE_ENV)?
        .parse()
        .with_context(|| format!("{DEADLINE_ENV} must be a number of minutes"))?;
    if !(minutes.is_finite() && minutes > 0.0) {
        bail!("{DEADLINE_ENV} must be positive");
    }
    let deadline = Instant::now() + Duration::from_secs_f64(minutes * 60.0);
    let contract = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == LINEAGE_TABLE)
        .with_context(|| format!("no contract for {LINEAGE_TABLE}"))?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let shape = committer.table_shape(LINEAGE_TABLE).await?;
    let run_contract = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == LINEAGE_RUN_TABLE)
        .with_context(|| format!("no contract for {LINEAGE_RUN_TABLE}"))?;
    committer.create_table_if_absent(run_contract).await?;
    let run_shape = committer.table_shape(LINEAGE_RUN_TABLE).await?;
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let work = Path::new(&summary_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        work,
        &LakehouseRead::from_env()?,
    )?);
    let methods = link_methods()?;
    let run = Run {
        stage: &stage,
        committer: &committer,
        catalog: &catalog,
        contract,
        shape: &shape,
        run_contract,
        run_shape: &run_shape,
        methods: &methods,
    };
    // The editions the collector accepted count as the contract's own.
    let source = crate::vworld_parcel_edition_collect::source_contract_read().await?;
    let mut pairs = Vec::new();
    for (index, (from, to)) in edition_pairs(&source)?.into_iter().enumerate() {
        pairs.push(run_pair(&run, &from, &to, index == 0, deadline).await?);
    }
    drop(stage);
    let waiting = pairs
        .iter()
        .filter(|pair| pair.get("waiting").is_some())
        .map(|pair| {
            format!(
                "{}->{}",
                pair["from"].as_str().unwrap_or_default(),
                pair["to"].as_str().unwrap_or_default()
            )
        })
        .collect::<BTreeSet<_>>();
    let totals = json!({
        "derived": count(&pairs, "derived"),
        "deferred": count(&pairs, "deferred"),
        "unpaired": unpaired_lots(&pairs),
        "waiting": waiting,
        "link_methods": rules_version(&methods),
    });
    let mut summary = json!({"job": "derive-parcel-lineage", "engine": "duckdb", "pairs": pairs});
    if let (Value::Object(summary), Value::Object(totals)) = (&mut summary, totals.clone()) {
        summary.extend(totals);
    }
    std::fs::write(&summary_path, serde_json::to_vec_pretty(&summary)?)
        .with_context(|| format!("cannot write {summary_path}"))?;
    println!("parcel-lineage-scheduled-json {totals}");
    for pair in summary["pairs"].as_array().into_iter().flatten() {
        for group in pair["derived"].as_array().into_iter().flatten() {
            println!(
                "parcel-lineage-group-json {}",
                json!({
                    "from": pair["from"], "to": pair["to"],
                    "from_sido": group["from_sido"], "to_sido": group["to_sido"],
                    "parcels": group["reconciliation"], "links": group["links_by_relation"],
                    "not_linked": group["not_linked"],
                })
            );
            let unpaired = &group["unpaired"];
            if unpaired["lots"].as_u64().unwrap_or(0) == 0 {
                continue;
            }
            println!(
                "parcel-lineage-unpaired {}->{} {}->{}: {} lot(s) of {}",
                pair["from"].as_str().unwrap_or_default(),
                pair["to"].as_str().unwrap_or_default(),
                group["from_sido"].as_str().unwrap_or_default(),
                group["to_sido"].as_str().unwrap_or_default(),
                unpaired["lots"],
                unpaired["codes"]
            );
        }
    }
    Ok(())
}
