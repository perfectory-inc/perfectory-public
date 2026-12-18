//! `run-map-edit-fold`: the AWS lanes `map_edit_stale` (step `stale`) and `map_edit_ledger` (step `ledger`),
//! each over both polygon units, one writer each of its table (root ADR-0112 §7·§9, ADR-0621, ADR-0618
//! addendum 6). It was the host's `map-edit-fold.sh` up to its Spark job; the served edition is the unit's
//! versions build (`run-gold-versions`), the tiles its tile lane.
//!
//! 1. Outcomes (`stale`): the edits of the unit's served versions table at its head, judged as that head was built
//!    (the pins its commit records, [`map_edit_fold_stage::judge`]); an edit whose outcome changed since
//!    `gold.map_edit_stale` last recorded it gets one row there (root ADR-0621 §5); while the lane's code
//!    moved (`code_change::whole`), every edit does, its outcome judged by the new code. The newly stale ones
//!    are the run's `newly_stale`, which the lane's check reports.
//!
//!    The ledger records each edit as saved: the edits it holds stay as they are under a code change.
//! 2. Edits (`ledger`): the store's unfolded edits in the unit's Silver CRS ([`map_edit_handoff_export::unfolded`]);
//!    the ones `silver.map_edit_ledger` does not hold yet are pinned (the release each was saved over →
//!    that release's served snapshot → the Silver snapshot it was built from → the target's checksum
//!    there, root ADR-0621 §3) and appended once each, in one commit. An edit ledgered under the same
//!    `change_seq` with other content is refused: the ledger is append-only.
//!
//! The served build follows the ledger (its input), the tile lane the served build; the tile release
//! records the fold in the store, which retires the folded edits from the overlay.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use foundation_publisher_core::{
    code_change,
    lakehouse_data_commit::{DataAppend, LakehouseDataCommitter, StagedFile, TableShape},
};
use foundation_publisher_silver::{
    administrative_boundary_served_stage,
    duckdb::{params, Connection},
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    industrial_complex_boundary_served_stage,
    map_edit_fold_stage::{self, LEDGER_TABLE, STALE_TABLE},
    row_account_count::staged_account,
};
use foundation_shared_kernel::settings;
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotSummary};
use serde_json::json;
use uuid::Uuid;

use crate::{
    gold_versions_commit::base,
    gold_versions_support::contract,
    kind_versions_build::{KindBuild, ADMINISTRATIVE_BOUNDARY_BUILD, COMPLEX_BOUNDARY_BUILD},
    map_edit_handoff_export::{self, EditHandoffRow},
    onbid_silver_load::{head, seconds},
};

/// The lane's settings (its contract `env_prefix`).
const ENV: &str = "FOUNDATION_PLATFORM_MAP_EDIT_FOLD";

/// A polygon unit: its Silver CRS, its served versions build and the stage that reads its inputs.
struct Unit {
    name: &'static str,
    srid: i32,
    served: &'static KindBuild,
    silver: &'static str,
    load: fn(&Connection, &BTreeMap<String, i64>) -> anyhow::Result<()>,
}

fn unit(name: &str) -> anyhow::Result<Unit> {
    Ok(match name {
        administrative_boundary_served_stage::UNIT => Unit {
            name: administrative_boundary_served_stage::UNIT,
            srid: administrative_boundary_served_stage::GEOMETRY_SRID,
            served: &ADMINISTRATIVE_BOUNDARY_BUILD,
            silver: administrative_boundary_served_stage::SILVER.as_str(),
            load: administrative_boundary_served_stage::load,
        },
        industrial_complex_boundary_served_stage::UNIT => Unit {
            name: industrial_complex_boundary_served_stage::UNIT,
            srid: industrial_complex_boundary_served_stage::GEOMETRY_SRID,
            served: &COMPLEX_BOUNDARY_BUILD,
            silver: industrial_complex_boundary_served_stage::SILVER.as_str(),
            load: industrial_complex_boundary_served_stage::load,
        },
        // Parcels fold in their own tile lane's prefixes (root ADR-0133).
        other => bail!("{other:?} is not a polygon unit the fold lane folds"),
    })
}

/// The pins the served table's commit `snapshot` was built from: the newest commit at or under it
/// that records them (a compaction records none). `None` when `main` holds no such snapshot.
fn built_from(
    history: &[IcebergSnapshotSummary],
    snapshot: i64,
) -> anyhow::Result<Option<BTreeMap<String, i64>>> {
    let Some(at) = history
        .iter()
        .position(|summary| summary.snapshot_id == snapshot)
    else {
        return Ok(None);
    };
    Ok(base(&history[at..])?.map(|base| base.pins))
}

/// What a ledger row is, apart from which export carried it (`served_gold_common.edit_fingerprint`).
type Fingerprint = (String, String, Option<String>, String, String, String);

fn fingerprint(row: &EditHandoffRow) -> Fingerprint {
    (
        row.feature_id.clone(),
        row.op.clone(),
        row.geometry_checksum_sha256
            .clone()
            .filter(|checksum| !checksum.is_empty()),
        row.properties_json.clone(),
        row.editor.clone(),
        row.edited_at.clone(),
    )
}

/// The ledger's `unit` rows at `snapshot`: change_seq -> fingerprint.
fn ledgered(
    connection: &Connection,
    unit: &str,
    snapshot: Option<i64>,
) -> anyhow::Result<BTreeMap<i64, Fingerprint>> {
    let Some(snapshot) = snapshot else {
        return Ok(BTreeMap::new());
    };
    let mut statement =
        connection.prepare(&format!(
        "SELECT CAST(change_seq AS BIGINT), feature_id, op, nullif(geometry_checksum_sha256, ''), \
                properties_json, editor, edited_at FROM {} WHERE unit = ?",
        table_at(LEDGER_TABLE.as_str(), lakehouse_infrastructure::SnapshotPin::head(snapshot))?
    ))?;
    let rows = statement.query_map(params![unit], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            (
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ),
        ))
    })?;
    let mut held = BTreeMap::new();
    for row in rows {
        let (seq, print) = row?;
        ensure!(
            held.insert(seq, print).is_none(),
            "{LEDGER_TABLE} holds {unit} change {seq} twice"
        );
    }
    Ok(held)
}

/// The edits of `rows` the ledger does not hold (`served_gold_common.new_ledger_rows`).
///
/// # Errors
/// An edit the ledger holds under the same `change_seq` with other content.
fn fresh<'a>(
    held: &BTreeMap<i64, Fingerprint>,
    rows: &'a [EditHandoffRow],
) -> anyhow::Result<Vec<&'a EditHandoffRow>> {
    let mut fresh = Vec::new();
    for row in rows {
        let seq = i64::try_from(row.change_seq)?;
        match held.get(&seq) {
            None => fresh.push(row),
            Some(known) => ensure!(
                *known == fingerprint(row),
                "edit {seq} is already ledgered with different content; the ledger is append-only"
            ),
        }
    }
    Ok(fresh)
}

/// Each fresh edit's pin: (base Silver snapshot, its target's checksum there). An edit whose release
/// names no served snapshot `main` holds has none: it is stale (`pin_unreadable`).
fn pins(
    connection: &Connection,
    unit: &Unit,
    history: &[IcebergSnapshotSummary],
    fresh: &[&EditHandoffRow],
) -> anyhow::Result<BTreeMap<u64, (Option<String>, Option<String>)>> {
    let mut built: BTreeMap<String, Option<BTreeMap<String, i64>>> = BTreeMap::new();
    let mut pinned = BTreeMap::new();
    for row in fresh {
        let gold = row
            .base_served_snapshot_id
            .clone()
            .filter(|snapshot| !snapshot.is_empty());
        let from = match &gold {
            None => None,
            Some(gold) => {
                if !built.contains_key(gold) {
                    let pins = match gold.parse::<i64>() {
                        Ok(snapshot) => built_from(history, snapshot)?,
                        // A Basin-era release names a snapshot no Lakekeeper table has.
                        Err(_) => None,
                    };
                    built.insert(gold.clone(), pins);
                }
                built.get(gold).cloned().flatten()
            }
        };
        let Some(from) = from else {
            pinned.insert(row.change_seq, (None, None));
            continue;
        };
        let silver = from
            .get(unit.silver)
            .copied()
            .with_context(|| format!("the served build records no pin of {}", unit.silver))?;
        (unit.load)(connection, &from)?;
        let checksum: Option<String> = connection
            .query_row(
                "SELECT max(geometry_checksum_sha256) FROM fold_source WHERE feature_id = ?",
                params![row.feature_id],
                |answer| answer.get(0),
            )
            .context("DuckDB failed to read the edit's target at its base")?;
        pinned.insert(row.change_seq, (Some(silver.to_string()), checksum));
    }
    Ok(pinned)
}

/// Stages `rows` with their pins as `ledger_append`, in the ledger contract's columns.
fn stage_ledger_rows(
    connection: &Connection,
    rows: &[&EditHandoffRow],
    pins: &BTreeMap<u64, (Option<String>, Option<String>)>,
    batch: &str,
    ingested_at: i64,
) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE ledger_append (unit VARCHAR, change_seq BIGINT, feature_id VARCHAR, \
           op VARCHAR, geometry_geojson VARCHAR, geometry_wkb BLOB, geometry_srid INTEGER, \
           geometry_checksum_sha256 VARCHAR, properties_json VARCHAR, editor VARCHAR, edited_at VARCHAR, \
           export_batch_id VARCHAR, ingested_at_utc TIMESTAMPTZ, base_release_id VARCHAR, \
           base_source_snapshot_id VARCHAR, base_geometry_checksum_sha256 VARCHAR);",
    )?;
    let mut insert = connection.prepare(
        "INSERT INTO ledger_append VALUES (?, ?, ?, ?, ?, unhex(?), ?, ?, ?, ?, ?, ?, to_timestamp(?), ?, ?, ?)",
    )?;
    for row in rows {
        let (silver, checksum) = pins
            .get(&row.change_seq)
            .cloned()
            .with_context(|| format!("edit {} has no pin", row.change_seq))?;
        insert.execute(params![
            row.unit,
            i64::try_from(row.change_seq)?,
            row.feature_id,
            row.op,
            row.geometry_geojson,
            row.geometry_wkb_hex,
            row.geometry_srid,
            row.geometry_checksum_sha256,
            row.properties_json,
            row.editor,
            row.edited_at,
            batch,
            ingested_at,
            row.base_release_id,
            silver,
            checksum,
        ])?;
    }
    Ok(())
}

/// The edits of the unit whose outcome at the served head differs from what `gold.map_edit_stale`
/// last recorded at `stale` (`served_gold_common.outcome_changes`), every edit when `whole`, as
/// `outcome_changes`, in the stale contract's columns. [`map_edit_fold_stage::judge`] left
/// `edit_outcomes`. Returns the rows and the newly stale edits among them.
fn stage_outcome_changes(
    connection: &Connection,
    unit: &str,
    stale: Option<i64>,
    (silver, batch, judged_at): (i64, &str, i64),
    whole: bool,
) -> anyhow::Result<(u64, u64)> {
    let previous = match stale {
        Some(snapshot) => format!(
            "SELECT change_seq, outcome FROM (SELECT CAST(change_seq AS BIGINT) AS change_seq, outcome, \
               row_number() OVER (PARTITION BY change_seq ORDER BY judged_at_utc DESC, export_batch_id DESC) \
               AS newest FROM {} WHERE unit = '{unit}') WHERE newest = 1",
            table_at(STALE_TABLE.as_str(), lakehouse_infrastructure::SnapshotPin::head(snapshot))?
        ),
        None => "SELECT CAST(NULL AS BIGINT) AS change_seq, CAST(NULL AS VARCHAR) AS outcome WHERE FALSE"
            .to_owned(),
    };
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE outcome_judged AS \
         WITH judged AS ( \
           SELECT change_seq, feature_id, op, reason, \
                  CASE WHEN reason IS NULL THEN 'applied' ELSE 'stale' END AS outcome FROM edit_outcomes) \
         SELECT '{unit}' AS unit, j.change_seq, j.feature_id, j.op, j.outcome, j.reason, \
                '{silver}' AS silver_iceberg_snapshot_id, '{batch}' AS export_batch_id, \
                to_timestamp({judged_at}) AS judged_at_utc, \
                coalesce(p.outcome, 'applied') <> j.outcome AS moved \
         FROM judged j LEFT JOIN ({previous}) p USING (change_seq); \
         CREATE OR REPLACE TEMP TABLE outcome_changes AS \
         SELECT * EXCLUDE (moved) FROM outcome_judged WHERE moved OR {whole};"
    ))?;
    let (changed, newly_stale): (i64, i64) = connection.query_row(
        "SELECT count(*) FILTER (WHERE moved OR ?), count(*) FILTER (WHERE moved AND outcome = 'stale') \
         FROM outcome_judged",
        [whole],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok((u64::try_from(changed)?, u64::try_from(newly_stale)?))
}

/// What an append to `table` needs before its file is staged: the table's shape and the batches `main`
/// records (the re-run guard).
pub(crate) async fn target(
    catalog: &IcebergRestCatalog,
    committer: &LakehouseDataCommitter,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<(TableShape, BTreeSet<String>)> {
    let recorded = catalog
        .load_ingested_batch_objects(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?;
    Ok((committer.table_shape(table).await?, recorded))
}

/// One append of the staged `file` to `table`, recording `batches`, on the head `expected`. No
/// `DuckDB` session is held across it: the session is not `Sync`.
pub(crate) async fn commit(
    committer: &LakehouseDataCommitter,
    table: lakehouse_domain::TableName,
    file: StagedFile,
    (batches, recorded, expected): (&[String], &BTreeSet<String>, Option<i64>),
) -> anyhow::Result<()> {
    // An events table keeps every row: each row of the file is read and kept, none replaced.
    let account = staged_account(
        &Connection::open_in_memory()?,
        contract(table.as_str())?,
        std::slice::from_ref(&file),
        None,
    )?;
    committer
        .append_at_head_keeping_record(
            DataAppend {
                table_name: table,
                contract: contract(table.as_str())?,
                files: &[file],
                batch: batches,
                already_ingested: recorded,
                summary: BTreeMap::new(),
                account: &account,
            },
            expected,
        )
        .await?;
    Ok(())
}

/// The file name of `table`'s rows of `batch`.
fn file_name(table: &str, batch: &str) -> String {
    format!("{}-{batch}", table.replace('.', "-"))
}

/// The polygon units a run folds, in this order (W135).
const UNITS: [&str; 2] = [
    administrative_boundary_served_stage::UNIT,
    industrial_complex_boundary_served_stage::UNIT,
];

/// What a run does, its lane's `{ENV}_STEP` (W135): each table has one writer, so its lane's commits never race.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// The store's new edits into `silver.map_edit_ledger` (lane `map_edit_ledger`, started when the store's head
    /// moves).
    Ledger,
    /// The served heads' outcomes into `gold.map_edit_stale` (lane `map_edit_stale`, started when a served versions
    /// table moves).
    Stale,
}

fn step(name: &str) -> anyhow::Result<Step> {
    match name {
        "ledger" => Ok(Step::Ledger),
        "stale" => Ok(Step::Stale),
        other => bail!("{other:?} is not a fold step (ledger or stale)"),
    }
}

/// Runs its lane's step over each polygon unit.
///
/// # Errors
/// The store, the catalog or the stage cannot be read, an edit is refused, or a commit is refused.
pub(crate) async fn run() -> anyhow::Result<()> {
    let started = Instant::now();
    let step = step(&settings::required(&format!("{ENV}_STEP"))?)?;
    let rebuild = code_change::rebuild()?;
    let whole = code_change::whole(rebuild.as_deref());
    let work = PathBuf::from(settings::required(&format!("{ENV}_OUTPUT_DIR"))?);
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let read = LakehouseRead::from_env()?;
    let mut units = serde_json::Map::new();
    let (mut changed_any, mut newly_stale) = (false, 0);
    for name in UNITS {
        let summary = fold(
            (step, whole),
            &unit(name)?,
            &work.join(name),
            (&catalog, &committer, &read),
        )
        .await?;
        changed_any |= summary["ledgered"].as_u64().unwrap_or(0) > 0
            || summary["outcomes_changed"].as_u64().unwrap_or(0) > 0;
        newly_stale += summary["newly_stale"].as_u64().unwrap_or(0);
        units.insert(name.to_owned(), summary);
    }
    let mut summary = json!({
        "job": "run-map-edit-fold", "engine": "duckdb", "step": format!("{step:?}").to_lowercase(), "units": units,
        "newly_stale": newly_stale, "seconds": seconds(started),
    });
    // A rebuild with nothing to write still finished what its version owed.
    if let (false, Some(version)) = (changed_any, rebuild) {
        summary[code_change::REBUILT_UNDER] = json!(version);
    }
    println!("map-edit-fold-summary-json {summary}");
    foundation_publisher_core::pipes::outcome(
        if changed_any { "changed" } else { "unchanged" },
        Some(&summary),
    );
    Ok(())
}

/// One unit's `step` in its own stage under `work`. Returns its summary.
async fn fold(
    (step, whole): (Step, bool),
    unit: &Unit,
    work: &std::path::Path,
    (catalog, committer, read): (&IcebergRestCatalog, &LakehouseDataCommitter, &LakehouseRead),
) -> anyhow::Result<serde_json::Value> {
    let started = Instant::now();
    std::fs::create_dir_all(work)
        .with_context(|| format!("failed to create {}", work.display()))?;
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, read)?;
    let served = foundation_publisher_core::lakehouse_catalog::contract_table(unit.served.table)?;
    let history = catalog
        .load_main_snapshot_history(served)
        .await?
        .with_context(|| format!("{served} does not exist"))?;
    let batch = format!("map-edit-fold-{}-{}", unit.name, Uuid::now_v7());
    let now = chrono::Utc::now().timestamp();

    // The served head's outcomes.
    let (changed, newly_stale) = match base(&history)? {
        _ if step != Step::Stale => (0, 0),
        None => (0, 0),
        Some(head_build) => {
            (unit.load)(stage.connection(), &head_build.pins)?;
            map_edit_fold_stage::judge(stage.connection())?;
            let silver =
                head_build.pins.get(unit.silver).copied().with_context(|| {
                    format!("{served}'s head records no pin of {}", unit.silver)
                })?;
            let stale_head = head(catalog, STALE_TABLE).await?;
            let counts = stage_outcome_changes(
                stage.connection(),
                unit.name,
                stale_head,
                (silver, &batch, now),
                whole,
            )?;
            if counts.0 > 0 {
                let (shape, recorded) = target(catalog, committer, STALE_TABLE).await?;
                let file = stage.write(
                    &shape,
                    "SELECT * FROM outcome_changes ORDER BY change_seq",
                    &file_name(STALE_TABLE.as_str(), &batch),
                )?;
                commit(
                    committer,
                    STALE_TABLE,
                    file,
                    (std::slice::from_ref(&batch), &recorded, stale_head),
                )
                .await?;
            }
            counts
        }
    };

    // The store's new edits.
    let rows = if step == Step::Ledger {
        map_edit_handoff_export::unfolded(unit.name, unit.srid).await?
    } else {
        Vec::new()
    };
    let ledger_head = head(catalog, LEDGER_TABLE).await?;
    let held = ledgered(stage.connection(), unit.name, ledger_head)?;
    let new = fresh(&held, &rows)?;
    let unpinned = if new.is_empty() {
        0
    } else {
        let (shape, recorded) = target(catalog, committer, LEDGER_TABLE).await?;
        let pinned = pins(stage.connection(), unit, &history, &new)?;
        stage_ledger_rows(stage.connection(), &new, &pinned, &batch, now)?;
        let file = stage.write(
            &shape,
            "SELECT * FROM ledger_append ORDER BY change_seq",
            &file_name(LEDGER_TABLE.as_str(), &batch),
        )?;
        commit(
            committer,
            LEDGER_TABLE,
            file,
            (std::slice::from_ref(&batch), &recorded, ledger_head),
        )
        .await?;
        pinned
            .values()
            .filter(|(silver, _)| silver.is_none())
            .count()
    };
    let through = rows.last().map_or(0, |row| row.change_seq);
    Ok(json!({
        "batch": batch, "pending": rows.len(), "ledgered": new.len(), "unpinned": unpinned,
        "through_change_seq": through, "outcomes_changed": changed, "newly_stale": newly_stale,
        "seconds": seconds(started),
    }))
}

#[cfg(test)]
mod tests;
