//! `run-administrative-boundary`: the AWS lane `admin_boundary_release` (B4c of the Basin move), forward
//! only: a new collection round of the 읍면동 boundaries appended to `silver.administrative_boundary`
//! (`administrative_boundary_stage`). It is steps 1-6 of the host's `admin-boundary-release.sh`; the
//! place-id release (its step 7) is the place-id versions lane's and the tile fold (its step 8) the
//! map-edit fold's.
//!
//! 1. The ledger's objects of the source, each ZIP read once for its member names: the newest round.
//! 2. A round the table holds is done (`unchanged`). A table with no snapshot waits: it is migrated
//!    state, copied from Basin with its history, and never begun here.
//! 3. Each 시도's ZIP is read by the shared shapefile reader (EPSG:4326, the DBF in its `.cst` encoding).
//! 4. The round is merged against the newest code list; a round missing a 시도 waits for its file.
//! 5. Ids: the newest round the table holds, the change table's pairs and corrections, mergers weighed by
//!    the lots each old code held in the served parcel edition.
//! 6. One commit records the round's ZIPs; the rows it appended are counted against the round's.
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
    administrative_boundary_stage::{
        corrected_successors, dong_predecessors, merge_round, newest_round, paired_old_codes,
        resolve_unit_ids, stage_round, zip_features, zip_members, CodeList, Merged, PairInForce,
        LEAF_LEVELS, ROUND_ROWS, SOURCE_SLUG, TABLE,
    },
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    legal_dong_code_change_stage::read_pairs_in_force,
};
use serde_json::{json, Value};

use crate::bronze_ledger_objects::{ledger_from_env, objects_of};
use crate::gold_versions_support::served_edition;
use crate::silver_load_lane::{contract, head, locked, pinned, seconds, TablePass};
use foundation_shared_kernel::settings;

/// The lane's work directory on AWS (collect_lane.py gives `<env_prefix>_OUTPUT_DIR`); the stage lives there.
const WORK_ENV: &str = "FOUNDATION_PLATFORM_ADMIN_BOUNDARY_RELEASE_OUTPUT_DIR";
/// The official code list: its newest snapshot names the 시도, the codes in force and the 시군구 names.
const CODE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
/// The one record of region code changes.
const CHANGE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_CHANGE.table_name;
/// The parcels that weigh a merger: the lots each old code held in the served edition.
const PARCEL_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;

fn literal(text: &str) -> anyhow::Result<&str> {
    ensure!(!text.contains('\''), "{text:?} holds a quote");
    Ok(text)
}

fn finish(outcome: &str, summary: &Value) {
    println!("admin-boundary-release-summary-json {summary}");
    foundation_publisher_core::pipes::outcome(outcome, Some(summary));
}

/// Whether the table holds the round.
fn held(stage: &DuckDbParquetStage, table: &str, snapshot: &str) -> anyhow::Result<bool> {
    let rows: i64 = stage.connection().query_row(
        &format!(
            "SELECT count(*) FROM {table} WHERE source_snapshot_id = '{}'",
            literal(snapshot)?
        ),
        [],
        |row| row.get(0),
    )?;
    Ok(rows > 0)
}

/// The newest snapshot of the code list: code -> (full name, status).
fn code_list(stage: &DuckDbParquetStage, table: &str) -> anyhow::Result<CodeList> {
    let mut statement = stage.connection().prepare(&format!(
        "SELECT DISTINCT region_cd, full_name, status FROM {table} \
         WHERE snapshot_date = (SELECT max(snapshot_date) FROM {table})"
    ))?;
    let mut codes = CodeList::new();
    for row in statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })? {
        let (code, name, status) = row?;
        let held = codes.insert(code.clone(), (name, status));
        ensure!(
            held.is_none(),
            "the newest code list names {code} twice, differently"
        );
    }
    Ok(codes)
}

/// The newest round the table holds (its contract's editions, newest by `ingested_at_utc`): code -> id.
fn previous_ids(
    stage: &DuckDbParquetStage,
    table: &str,
) -> anyhow::Result<(BTreeMap<String, String>, BTreeSet<String>)> {
    let mut statement = stage.connection().prepare(&format!(
        "SELECT canonical_code, administrative_unit_id, source_snapshot_id FROM {table} \
         WHERE ingested_at_utc = (SELECT max(ingested_at_utc) FROM {table})"
    ))?;
    let mut ids = BTreeMap::new();
    let mut rounds = BTreeSet::new();
    for row in statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })? {
        let (code, id, round) = row?;
        ids.insert(code, id);
        rounds.insert(round);
    }
    ensure!(
        rounds.len() <= 1,
        "rounds {rounds:?} are tied as the newest; refusing to pick the ids of one"
    );
    Ok((ids, rounds))
}

/// The change table's 동·리 pairs in force (the shared rule, `legal_dong_code_change_stage`) and the
/// (old, new) of its 동·리 `supersession` rows.
fn change_rows(
    stage: &DuckDbParquetStage,
    table: &str,
) -> anyhow::Result<(Vec<PairInForce>, BTreeSet<(String, String)>)> {
    let levels = LEAF_LEVELS.map(|level| format!("'{level}'")).join(", ");
    let pairs = read_pairs_in_force(stage.connection(), table, &format!("level IN ({levels})"))?;
    let mut statement = stage.connection().prepare(&format!(
        "SELECT DISTINCT old_code, new_code FROM {table} WHERE kind = 'supersession' \
         AND coalesce(old_code, '') <> '' AND coalesce(new_code, '') <> '' AND level IN ({levels})"
    ))?;
    let withdrawn = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok((pairs, withdrawn))
}

/// The lots (distinct 지번) each of `olds` held in the parcel snapshot `snapshot`.
fn lots_before(
    stage: &DuckDbParquetStage,
    table: &str,
    snapshot: &str,
    olds: &BTreeSet<String>,
) -> anyhow::Result<BTreeMap<String, u64>> {
    if olds.is_empty() {
        return Ok(BTreeMap::new());
    }
    ensure!(
        olds.iter()
            .all(|code| code.len() == 10 && code.bytes().all(|b| b.is_ascii_digit())),
        "the change table pairs a code that is not 10 digits"
    );
    let listed = olds
        .iter()
        .map(|code| format!("'{code}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut statement = stage.connection().prepare(&format!(
        "SELECT substr(pnu, 1, 10), count(DISTINCT substr(pnu, 11)) FROM {table} \
         WHERE source_snapshot_id = '{}' AND substr(pnu, 1, 10) IN ({listed}) GROUP BY 1",
        literal(snapshot)?
    ))?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    let mut lots = BTreeMap::new();
    for row in rows {
        let (code, count) = row?;
        lots.insert(code, u64::try_from(count)?);
    }
    // Every weight zero would hand a merger's id to whichever code sorts first.
    ensure!(
        !lots.is_empty(),
        "the parcel snapshot {snapshot} holds no parcel under any of the {} old codes the change table pairs",
        olds.len()
    );
    Ok(lots)
}

/// Appends the newest round when the table does not hold it, and prints the summary line.
///
/// # Errors
/// The ledger, an object, the catalog or the stage cannot be read; a round, its merge or its ids are refused;
/// or the commit is refused.
pub(crate) async fn run() -> anyhow::Result<()> {
    let started = Instant::now();
    let work = PathBuf::from(settings::required(WORK_ENV)?);
    std::fs::create_dir_all(&work)
        .with_context(|| format!("failed to create {}", work.display()))?;
    let objects = objects_of(&ledger_from_env().await?, &[SOURCE_SLUG.to_owned()]).await?;
    // The collected ZIPs are only read: the read-only pair. A few MB each.
    let storage = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("failed to configure the lakehouse reader for the boundary round")?,
    );
    let mut archives = BTreeMap::new();
    let mut members = Vec::new();
    for object in objects.iter().filter(|object| object.key.ends_with(".zip")) {
        let bytes = storage
            .get_object_bytes(&object.key)
            .await
            .with_context(|| format!("failed to read {}", object.key))?;
        members.push((object.key.clone(), zip_members(&bytes)?));
        archives.insert(object.key.clone(), bytes);
    }
    let Some(round) = newest_round(&members)? else {
        finish(
            "unchanged",
            &json!({"reason": "no_round", "zips": members.len()}),
        );
        return Ok(());
    };
    let snapshot = round.snapshot_id();
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        &work,
        &LakehouseRead::from_env()?,
    )?);
    let Some(table_head) = head(&catalog, TABLE).await? else {
        println!("admin-boundary-release-waiting {TABLE} holds no snapshot: it is migrated from Basin, not begun here");
        foundation_publisher_core::pipes::outcome("waiting", None);
        return Ok(());
    };
    let table = table_at(
        TABLE.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(table_head),
    )?;
    if held(&*locked(&stage)?, &table, &snapshot)? {
        finish(
            "unchanged",
            // Forward only: a held round's ids are what later rounds were matched to, so new code owes it nothing.
            &code_change::settled(
                json!({"reason": "already_loaded", "round": round.round}),
                code_change::rebuild()?.as_deref(),
            ),
        );
        return Ok(());
    }
    let code_table = table_at(
        CODE_TABLE.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(pinned(&catalog, CODE_TABLE).await?),
    )?;
    let change_table = table_at(
        CHANGE_TABLE.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(pinned(&catalog, CHANGE_TABLE).await?),
    )?;
    let parcel_table = table_at(
        PARCEL_TABLE.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(pinned(&catalog, PARCEL_TABLE).await?),
    )?;
    let codes = code_list(&*locked(&stage)?, &code_table)?;
    let mut features = BTreeMap::new();
    for (sido, key) in &round.files {
        let bytes = archives
            .remove(key)
            .with_context(|| format!("{key} was not read"))?;
        let read = tokio::task::spawn_blocking(move || zip_features(bytes))
            .await
            .context("failed to join the boundary ZIP read")?
            .with_context(|| format!("failed to read the boundary layer of {key}"))?;
        features.insert(sido.clone(), read);
    }
    drop(archives);
    let (rows, excluded) = match merge_round(&features, &codes)? {
        Merged::Complete { rows, excluded } => (rows, excluded),
        Merged::MissingSido(missing) => {
            println!(
                "admin-boundary-release-waiting round {} has no file for 시도 {missing:?}",
                round.round
            );
            foundation_publisher_core::pipes::outcome("waiting", None);
            return Ok(());
        }
    };
    drop(features);
    let (previous, previous_round) = previous_ids(&*locked(&stage)?, &table)?;
    let (changes, withdrawn) = change_rows(&*locked(&stage)?, &change_table)?;
    let parcels = served_edition(&catalog).await?;
    let lots = lots_before(
        &*locked(&stage)?,
        &parcel_table,
        &parcels,
        &paired_old_codes(&changes),
    )?;
    let predecessors = dong_predecessors(&changes, &lots);
    let corrected = corrected_successors(&changes, &withdrawn);
    let codes_of_round = rows.keys().cloned().collect();
    let (ids, counts) = resolve_unit_ids(&codes_of_round, &predecessors, &previous, &corrected)?;

    let table_contract = contract(TABLE.as_str())?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let mut pass =
        TablePass::open(&catalog, Some(&committer), &stage, table_contract, false).await?;
    let keys = round.files.values().cloned().collect::<Vec<_>>();
    let ingested_at = chrono::Utc::now().timestamp();
    let staged = stage_round(
        &*locked(&stage)?,
        table_contract,
        &rows,
        &ids,
        (&keys.join(","), &snapshot, ingested_at),
    )?;
    pass.add(&stage, &keys, Some(ROUND_ROWS))?;
    let committed = pass.commit(&committer, &stage).await?;
    ensure!(
        committed.rows == staged,
        "the commit appended {} rows of the round's {staged}",
        committed.rows
    );
    finish(
        "changed",
        &json!({
            "job": "run-administrative-boundary",
            "engine": "duckdb",
            "contract": TABLE,
            "round": round.round,
            "source_snapshot_id": snapshot,
            "previous_snapshot_id": previous_round.into_iter().next(),
            "files": round.files,
            "rows": committed.rows,
            "excluded": excluded,
            "ids": counts,
            "predecessors": {"pairs_read": changes.len(), "renumbered": predecessors.len(), "weighed_by": parcels,
                             "corrected": corrected.len()},
            "code_list_codes": codes.len(),
            "seconds": seconds(started),
        }),
    );
    Ok(())
}
