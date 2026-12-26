//! The start of a data API task (`init-search-serving`, its init container): the shared volume gets the index lane's
//! `DuckDB` copy, the names' snapshot the task's engine starts from, the search-only key that is in it and the words said
//! for the regions, which the lane read from that same engine.
//!
//! The deals' and the facilities' files are their own lanes' (`factory_deals_sync`, `deals_sync`,
//! `nearby_facilities_sync`, `factory_points_sync`); a task starts without one until its lane's first run.
//!
//! It takes the lane's files and writes none, and reads nothing of the lakehouse. A scope with no file yet (a new one)
//! is answered from the one written last under another, until the lane's first run writes its own, and an engine
//! release the lane has not run yet starts from the release before's. With none at all it fails, so the deployment
//! rolls back and the old task answers (2026-12-22: started without one, places and regions were 503 for hours).

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _};
use foundation_outbox::object_storage::{
    names_snapshot, settle_parts, write_record, ServingFileKind, DEAL_COPY, DEAL_YEARS,
    FACTORY_POINTS, NEARBY_COPY, PARCEL_COPY,
};
use foundation_shared_kernel::settings;
use hmac::{Hmac, Mac as _};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;
use sha2::Sha256;

use crate::{
    deals_sync::YearAbout,
    factory_deals_sync::DealsAbout,
    factory_points_sync::PointsAbout,
    nearby_facilities_sync::NearbyAbout,
    search_name_index_sync::{
        index_contract, run_scope, serving_store, CopyAbout, NamesAbout, ENGINE_IMAGE_ENV, KEY_ENV,
    },
};

/// The volume the service reads.
const SERVING_DIR_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_SERVING_DIR";
/// Where the engine beside it finds the snapshot it starts from (its `MEILI_IMPORT_SNAPSHOT`).
const SNAPSHOT_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_IMPORT_SNAPSHOT";

/// The engine's key of `uid` under `master_key`, which a snapshot carries by its `uid` alone: the hexadecimal
/// HMAC-SHA256 of the uid (Meilisearch docs, Keys API). The image check asks the engine with it.
pub fn search_only_key(master_key: &str, uid: &str) -> anyhow::Result<String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(master_key.as_bytes())?;
    mac.update(uid.as_bytes());
    Ok(format!("{:x}", mac.finalize().into_bytes()))
}

/// Leaves the nation's file of `kind` at `path` with its record beside it, and says what the record says about it; none
/// when its lane has written none yet.
async fn take_file<T: DeserializeOwned + Serialize + Send + Sync>(
    kind: ServingFileKind,
    path: &Path,
) -> anyhow::Result<Option<T>> {
    let store = serving_store::<T>(&[], kind).await?;
    let Some(record) = store.record().await? else {
        return Ok(None);
    };
    store.take(&record, path).await?;
    write_record(&record, &path.with_extension("json"))?;
    Ok(Some(record.about))
}

/// Leaves the nation's deals of each kind and year in `dir` with their record, and says how many they are; none when
/// their lane has written none yet.
async fn take_deals(dir: &Path) -> anyhow::Result<Option<usize>> {
    let store = serving_store::<YearAbout>(&[], DEAL_YEARS).await?;
    let Some(record) = store.parts().await? else {
        return Ok(None);
    };
    store.take_parts(&record, dir).await?;
    settle_parts(dir, &record)?;
    Ok(Some(
        record.parts.values().map(|part| part.about.deals).sum(),
    ))
}

/// Fills one task's volume.
///
/// # Errors
/// A setting is missing, no scope has a copy or a snapshot, or the work store refuses.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let scope = run_scope()?;
    let dir = PathBuf::from(settings::required(SERVING_DIR_ENV)?);
    let store = serving_store::<CopyAbout>(&scope, PARCEL_COPY).await?;
    let copy = store
        .record_to_serve()
        .await?
        .context("no scope has a copy in the work store: the index lane writes it")?;
    let path = dir.join(&contract.serving_files.parcels);
    store.take(&copy, &path).await?;
    // Which copy it is, for the service that follows the store's record from here.
    write_record(&copy, &path.with_extension("json"))?;

    let files = &contract.serving_files;
    let deals = take_file::<DealsAbout>(DEAL_COPY, &dir.join(&files.deals)).await?;
    let deals_by_year = take_deals(&dir.join(&files.deals_by_year)).await?;
    let nearby = take_file::<NearbyAbout>(NEARBY_COPY, &dir.join(&files.nearby)).await?;
    let points = take_file::<PointsAbout>(FACTORY_POINTS, &dir.join(&files.factory_points)).await?;

    let kind = names_snapshot(&settings::required(ENGINE_IMAGE_ENV)?)?;
    let snapshots = serving_store::<NamesAbout>(&scope, kind).await?;
    let names = snapshots.names_to_serve().await?.context(
        "no scope has a snapshot of the names in the work store: the index lane writes it",
    )?;
    snapshots
        .take(&names, Path::new(&settings::required(SNAPSHOT_ENV)?))
        .await?;
    // The words of that snapshot: the service reads a typed address by the ones its engine was given.
    ensure!(
        !names.about.said.is_empty(),
        "{} is of a run before the lane said the regions' words: the index lane writes a new one",
        names.key
    );
    let said = dir.join(&contract.serving_files.said_names);
    std::fs::write(&said, serde_json::to_vec(&names.about.said)?)
        .with_context(|| format!("failed to leave the said names in {}", said.display()))?;
    let key = search_only_key(&settings::required(KEY_ENV)?, &contract.search_only_uid)?;
    std::fs::write(dir.join(&contract.serving_files.search_key), key)
        .with_context(|| format!("failed to leave the search key in {}", dir.display()))?;
    println!(
        "search-serving {}",
        json!({"copy": copy.key, "parcels": copy.about.parcels, "snapshot": names.key, "names": names.about.names, "scope": scope,
               "deals": deals.map(|deals| deals.deals), "deals_by_year": deals_by_year, "nearby": nearby.map(|nearby| nearby.rows),
               "factory_points": points.map(|points| points.points)})
    );
    Ok(())
}
