//! The Silver load of the industrial complexes: it was the Spark job
//! `industrial_complex_bronze_to_silver.py`, started by hand.
//!
//! Two commands, run by the AWS lane's `run-industrial-complex-silver` around the two that already build the
//! export:
//!
//! 1. `plan-industrial-complex-silver-inputs` reads the Bronze objects of the export's inputs from
//!    the ledger (it listed R2) and takes the newest landed object of each: the
//!    profile workbook, the ILIS complex list and notice list, the ILIS detail of each complex the
//!    list lacks (the newest per complex), and the V-World district boundary whose `.dbf` is the
//!    district authority. When the table's commits record every one of them
//!    (`load_ingested_batch_objects`), under its key or a key it had before the Bronze epoch, nothing
//!    is owed and nothing is fetched. Otherwise it fetches them into the run's directory under their
//!    own keys (the lakehouse reader key), the layout the two builders read
//!    (`bronze/source=<slug>/…`), and writes `plan.json`.
//! 2. `build-industrial-complex-address-resolution` and `export-industrial-complex-bronze-raw-jsonl`
//!    build the export from that directory, unchanged.
//! 3. `load-industrial-complex-silver` stages the export in `DuckDB`
//!    (`foundation_publisher_silver::industrial_complex_silver_stage`) and appends the complexes that
//!    are new or changed, in one commit that records every input object the table did not record
//!    yet, even when no complex changed: the export is one unit of a one-pass load
//!    (`silver_load_lane::TablePass`). An input an earlier load recorded (the profile
//!    workbook stays the same for months) stays recorded there. The next plan reads the record of
//!    every commit. A run that re-derives under a new code version owes every input not recorded
//!    under that version (`LedgerObject::is_owed`), so new code re-derives the same inputs.
//!
//! The whole input is one workbook of 1,442 complexes and four answers of a few megabytes and one
//! 98 MB boundary archive: one pass, no regional split (the declared exception: kilobytes of rows).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{bail, ensure, Context};
use foundation_outbox::object_storage::R2ObjectStorageConfig;
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::{
    code_change, lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    industrial_complex_silver_stage::{stage_export, CHANGED_ROWS, TABLE},
    row_account_count::add_held,
};
use lakehouse_domain::SILVER_INDUSTRIAL_COMPLEXES;
use serde_json::{json, Value};

use crate::bronze_ledger_objects::{ledger_from_env, objects_of, LedgerObject};
use crate::public_data_control_support::write_json_file;
use crate::silver_load_lane::{locked, TablePass};
use foundation_shared_kernel::settings;

const PREFIX: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_SILVER";
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_SILVER_OUTPUT_DIR";
const PLAN_SCHEMA: &str = "foundation-platform.industrial_complex_silver_inputs.v1";

/// One input of the export: a Bronze source and how its newest object is chosen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Input {
    pub(crate) source_slug: &'static str,
    /// The object's file extension (`zip`, `json`): the builders look objects up by it.
    pub(crate) extension: &'static str,
    /// Whether the source holds one object per complex (`complex=<code>` in its key), the newest of
    /// each taken, rather than one newest object.
    pub(crate) per_complex: bool,
}

/// What the export is built from (`build-industrial-complex-address-resolution` reads them all).
pub(crate) const INPUTS: [Input; 5] = [
    Input {
        source_slug: "vworldkr__industrial_complex_profile",
        extension: "zip",
        per_complex: false,
    },
    Input {
        source_slug: "industrylandorkr__industrial_complex_list",
        extension: "json",
        per_complex: false,
    },
    Input {
        source_slug: "industrylandorkr__industrial_complex_notice",
        extension: "json",
        per_complex: false,
    },
    Input {
        source_slug: "industrylandorkr__industrial_complex_detail",
        extension: "json",
        per_complex: true,
    },
    Input {
        source_slug: "vworldkr__boundary_sigungu",
        extension: "zip",
        per_complex: false,
    },
];

/// The `complex=<code>` segment of a per-complex key.
fn complex_of(key: &str) -> Option<&str> {
    key.split('/')
        .find_map(|segment| segment.strip_prefix("complex="))
        .filter(|code| !code.is_empty())
}

/// The newest object of `input` among `listed` (its own source), or of each complex: newest by when
/// it landed (its ledger row, which a re-key keeps), then by key.
///
/// # Errors
/// A source with no object of its extension: the export cannot be built without it.
pub(crate) fn newest<'a>(
    input: &Input,
    listed: &'a [LedgerObject],
) -> anyhow::Result<Vec<&'a LedgerObject>> {
    let suffix = format!(".{}", input.extension);
    let mut chosen: BTreeMap<&str, &LedgerObject> = BTreeMap::new();
    for object in listed
        .iter()
        .filter(|object| object.key.to_ascii_lowercase().ends_with(&suffix))
    {
        let group = if input.per_complex {
            match complex_of(&object.key) {
                Some(code) => code,
                None => continue,
            }
        } else {
            ""
        };
        let newer = chosen
            .get(group)
            .is_none_or(|held| (object.landed_at, &object.key) > (held.landed_at, &held.key));
        if newer {
            chosen.insert(group, object);
        }
    }
    // The detail source may be empty: the bulk list carried every complex.
    if chosen.is_empty() && !input.per_complex {
        bail!(
            "Bronze holds no .{} object of {}; the industrial-complex export cannot be built without it",
            input.extension,
            input.source_slug
        );
    }
    Ok(chosen.into_values().collect())
}

/// Where a key lands in the run's directory: under its own key, the layout the builders read.
fn mirror_path(root: &Path, key: &str) -> anyhow::Result<PathBuf> {
    ensure!(
        key.starts_with("bronze/source=")
            && key.split('/').all(|segment| !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '='))),
        "{key} is not a Bronze object key this load fetches"
    );
    Ok(root.join(key))
}

/// `plan-industrial-complex-silver-inputs`: chooses the inputs, asks the table, fetches what is
/// owed and writes `plan.json` in `..._WORK_DIR`. Its last stdout line says `owed` or `unchanged`.
///
/// # Errors
/// The ledger, R2 or the catalog cannot be read, a source has no object, or a file cannot be
/// written.
pub(crate) async fn plan() -> anyhow::Result<()> {
    plan_in(&PathBuf::from(settings::required(&format!(
        "{PREFIX}_WORK_DIR"
    ))?))
    .await
}

async fn plan_in(work: &Path) -> anyhow::Result<()> {
    let storage = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("the industrial-complex Silver plan reads R2 with the lakehouse reader key")?,
    );
    let ledger = ledger_from_env().await?;
    let slugs = INPUTS
        .iter()
        .map(|input| input.source_slug.to_owned())
        .collect::<Vec<_>>();
    let listed = objects_of(&ledger, &slugs).await?;
    ledger.close().await;
    let mut chosen = Vec::new();
    for input in &INPUTS {
        let own = listed
            .iter()
            .filter(|object| object.source_slug == input.source_slug)
            .cloned()
            .collect::<Vec<_>>();
        for object in newest(input, &own)? {
            chosen.push((input.source_slug, object.clone()));
        }
    }
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let recorded = catalog
        .load_ingested_batch_objects(TABLE)
        .await?
        .with_context(|| format!("{TABLE} does not exist"))?;
    let derivation = code_change::rebuild()?;
    let unrecorded = chosen
        .iter()
        .filter(|(_, object)| object.is_owed(&recorded, derivation.as_deref()))
        .map(|(_, object)| object.key.clone())
        .collect::<Vec<_>>();
    let owed = !unrecorded.is_empty();
    let bronze_root = work.join("bronze-root");
    let mut objects = Vec::with_capacity(chosen.len());
    for (slug, object) in &chosen {
        let key = &object.key;
        let path = mirror_path(&bronze_root, key)?;
        if owed {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            let bytes = storage
                .get_object_bytes(key)
                .await
                .with_context(|| format!("failed to read {key}"))?;
            std::fs::write(&path, &bytes)
                .with_context(|| format!("failed to write {}", path.display()))?;
        }
        objects.push(json!({"source_slug": slug, "object_key": key}));
    }
    let boundary = chosen
        .iter()
        .find(|(slug, _)| *slug == "vworldkr__boundary_sigungu")
        .map(|(_, object)| object.key.clone())
        .context("no district boundary was chosen")?;
    let plan = json!({
        "schema_version": PLAN_SCHEMA,
        "table": TABLE,
        "owed": owed,
        "unrecorded": unrecorded,
        "bronze_root": "bronze-root",
        "sigungu_authority": format!("bronze-root/{boundary}"),
        "objects": objects,
    });
    write_json_file(&work.join("plan.json"), &plan)?;
    println!(
        "industrial-complex-silver-plan {}",
        json!({"owed": owed, "inputs": chosen.len(), "unrecorded": plan["unrecorded"]})
    );
    Ok(())
}

/// The input keys a plan chose, each once.
pub(crate) fn planned_keys(plan: &Value) -> anyhow::Result<Vec<String>> {
    ensure!(
        plan["schema_version"] == PLAN_SCHEMA,
        "not a {PLAN_SCHEMA} plan"
    );
    let mut keys = BTreeSet::new();
    for object in plan["objects"]
        .as_array()
        .context("the plan lists no objects")?
    {
        let key = object["object_key"]
            .as_str()
            .context("a planned object has no key")?;
        ensure!(keys.insert(key.to_owned()), "the plan names {key} twice");
    }
    ensure!(!keys.is_empty(), "the plan names no input");
    Ok(keys.into_iter().collect())
}

/// `load-industrial-complex-silver`: stages `..._EXPORT_PATH` and, with `..._LIVE_WRITE=1`, appends
/// what changed, recording every input of `..._WORK_DIR/plan.json`. Without it nothing is committed:
/// every row of the export is written to `verdict-rows.parquet` in the work directory, for the
/// engine verdict to compare with the table (the code that would commit is the code that stages).
/// The last stdout line is `industrial-complex-silver-summary-json {json}`.
///
/// # Errors
/// The plan or the export cannot be read, a gate refuses the export, or the commit fails.
pub(crate) async fn load() -> anyhow::Result<()> {
    let work = PathBuf::from(settings::required(&format!("{PREFIX}_WORK_DIR"))?);
    let export = PathBuf::from(settings::required(&format!("{PREFIX}_EXPORT_PATH"))?);
    let live = settings::one_switch(&format!("{PREFIX}_LIVE_WRITE"))?.unwrap_or(false);
    load_from(&work, &export, live).await.map(|_| ())
}

/// The AWS lane's one command: the host script's four steps in one process over one
/// run directory, then the outcome line (`unchanged` when every input is recorded or no complex changed).
///
/// # Errors
/// As the four steps.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let work = PathBuf::from(settings::required(LANE_OUTPUT_ENV)?).join("run");
    match std::fs::remove_dir_all(&work) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(error).with_context(|| format!("failed to clear {}", work.display()));
        }
        _ => {}
    }
    std::fs::create_dir_all(&work)
        .with_context(|| format!("failed to create {}", work.display()))?;
    plan_in(&work).await?;
    let plan: Value = serde_json::from_slice(&std::fs::read(work.join("plan.json"))?)?;
    // Every input ends recorded under the run's code version: before this run, or by its commit.
    let summary = code_change::settled(json!({}), code_change::rebuild()?.as_deref());
    if plan["owed"] != Value::Bool(true) {
        foundation_publisher_core::pipes::outcome("unchanged", Some(&summary));
        return Ok(());
    }
    let authority = plan["sigungu_authority"]
        .as_str()
        .context("the plan names no sigungu authority")?;
    let bronze = work.join("bronze-root");
    let resolution = work.join("address-resolution.jsonl");
    let export = work.join("export.jsonl");
    crate::industrial_complex_address_resolution_build::run_in(
        &bronze,
        &work.join(authority),
        &resolution,
        &work.join("address-resolution-summary.json"),
    )?;
    crate::industrial_complex_bronze_raw_jsonl_export::run_in(
        &bronze,
        &resolution,
        &export,
        &work.join("export-summary.json"),
    )?;
    // A commit that only records the inputs changes no row a reader sees: what reads the table is not woken.
    let changed = load_from(&work, &export, true).await?;
    foundation_publisher_core::pipes::outcome(
        if changed == 0 { "unchanged" } else { "changed" },
        Some(&summary),
    );
    Ok(())
}

/// Stages `export`, appends the changed complexes (when `live`) and prints the summary line; the changed rows.
async fn load_from(work: &Path, export: &Path, live: bool) -> anyhow::Result<u64> {
    let plan: Value = serde_json::from_slice(
        &std::fs::read(work.join("plan.json"))
            .with_context(|| format!("cannot read the plan in {}", work.display()))?,
    )?;
    let batch = planned_keys(&plan)?;
    let committer = if live {
        Some(LakehouseDataCommitter::from_env().await?)
    } else {
        None
    };
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let read = LakehouseRead::from_env()?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(work, &read)?);
    let mut pass = TablePass::open(
        &catalog,
        committer.as_ref(),
        &stage,
        &SILVER_INDUSTRIAL_COMPLEXES,
        true,
    )
    .await?;
    let head = pass.head();
    let staged = {
        let stage = locked(&stage)?;
        let staged = stage_export(&stage, &SILVER_INDUSTRIAL_COMPLEXES, export, pass.current())?;
        add_held(
            stage.connection(),
            &SILVER_INDUSTRIAL_COMPLEXES,
            "complex_rows",
            pass.said(),
        )?;
        if committer.is_none() {
            let target = work.join("verdict-rows.parquet");
            let text = target
                .to_str()
                .context("the work path must be UTF-8")?
                .replace('\\', "/");
            ensure!(
                !text.contains('\''),
                "the work path must not contain a quote"
            );
            stage
                .connection()
                .execute_batch(&format!(
                    "COPY (SELECT * FROM complex_rows) TO '{text}' (FORMAT parquet)"
                ))
                .context("DuckDB could not write the verdict rows")?;
        }
        staged
    };
    pass.add(&stage, &batch, Some(CHANGED_ROWS))?;
    let appended = match &committer {
        None => false,
        Some(committer) => pass.commit(committer, &stage).await?.appended,
    };
    drop(stage);
    let status = match (live, appended) {
        (false, _) => "dry_run",
        (true, true) => "loaded",
        (true, false) => "already_loaded",
    };
    let summary = json!({
        "job": "load-industrial-complex-silver",
        "engine": "duckdb",
        "status": status,
        "inputs": batch,
        "head": head,
        "rows": staged.rows,
        "changed_rows": staged.changed,
        "appended": appended,
    });
    println!("industrial-complex-silver-summary-json {summary}");
    Ok(staged.changed)
}

#[cfg(test)]
mod tests;
