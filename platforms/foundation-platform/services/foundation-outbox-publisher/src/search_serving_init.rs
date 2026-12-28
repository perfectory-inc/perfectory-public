//! The start of a data API task (`init-search-serving`, its init container): the shared volume gets the index lane's
//! `DuckDB` copy, the names' snapshot the task's engine starts from, the search-only key that is in it and the words said
//! for the regions, which the lane read from that same engine.
//!
//! The deals' and the facilities' files are their own lanes' (`deals_sync`, `nearby_facilities_sync`,
//! `factory_points_sync`); a task starts without one until its lane's first run.
//!
//! The copies are those of the edition of the parcels in service (`serving_edition`), which it leaves beside them: the
//! service says it in every answer, and opens the next one itself. The gateway that tells it must answer: a task begun
//! without knowing would answer from an edition the other doors no longer read.
//!
//! It takes the lane's files and writes none, and reads nothing of the lakehouse. A scope with no file yet (a new one)
//! is answered from the one written last under another, until the lane's first run writes its own, and an engine
//! release the lane has not run yet starts from the release before's. With none at all it fails, so the deployment
//! rolls back and the old task answers (2026-12-22: started without one, places and regions were 503 for hours).

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _};
use foundation_outbox::object_storage::{
    names_index, names_snapshot, settle_parts, write_record, ServingFileKind, DEAL_YEARS,
    FACTORY_POINTS, NEARBY_COPY, PARCEL_COPY,
};
use foundation_publisher_core::serving_edition;
use foundation_shared_kernel::settings;
use hmac::{Hmac, Mac as _};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;
use sha2::Sha256;

use crate::{
    deals_sync::YearAbout,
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

/// Leaves the nation's file of `kind` at `path` with its record beside it, and says what the record says about it and its
/// size; none when its lane has written none yet.
async fn take_file<T: DeserializeOwned + Serialize + Send + Sync>(
    kind: ServingFileKind,
    path: &Path,
) -> anyhow::Result<Option<(T, u64)>> {
    let store = serving_store::<T>(&[], kind).await?;
    let Some(record) = store.record().await? else {
        return Ok(None);
    };
    store.take(&record, path).await?;
    write_record(&record, &path.with_extension("json"))?;
    Ok(Some((record.about, record.bytes)))
}

/// Leaves the nation's deals by year at `kind` in `dir` with their record, and says how many they are and their size; none
/// when their lane has written none yet.
async fn take_deals(kind: ServingFileKind, dir: &Path) -> anyhow::Result<Option<(usize, u64)>> {
    let store = serving_store::<YearAbout>(&[], kind).await?;
    let Some(record) = store.parts().await? else {
        return Ok(None);
    };
    store.take_parts(&record, dir).await?;
    settle_parts(dir, &record)?;
    let parts = || record.parts.values();
    Ok(Some((
        parts().map(|part| part.about.deals).sum(),
        parts().map(|part| part.bytes).sum(),
    )))
}

/// Fills one task's volume.
///
/// # Errors
/// A setting is missing, no scope has a copy or a snapshot, or the parcel gateway or the work store refuses.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let scope = run_scope()?;
    let dir = PathBuf::from(settings::required(SERVING_DIR_ENV)?);
    let files = &contract.serving_files;
    // An edition is of the whole nation's copies.
    let edition = if scope.is_empty() {
        serving_edition::read().await?.map(|file| file.in_service)
    } else {
        None
    };
    let place = |kind: ServingFileKind| match &edition {
        Some(edition) => edition.place(&kind),
        None => Ok(kind),
    };
    let parcels = place(PARCEL_COPY)?;
    let store = serving_store::<CopyAbout>(&scope, parcels.clone()).await?;
    let copy = store
        .record_to_serve()
        .await?
        .context("no scope has a copy in the work store: the index lane writes it")?;
    let path = dir.join(parcels.file_as(&PARCEL_COPY, &files.parcels));
    store.take(&copy, &path).await?;
    // Which copy it is, for the service that follows the store's record from here.
    write_record(&copy, &path.with_extension("json"))?;

    let years = place(DEAL_YEARS)?;
    let years_dir = dir.join(years.file_as(&DEAL_YEARS, &files.deals_by_year));
    let deals = take_deals(years, &years_dir).await?;
    let nearby = take_file::<NearbyAbout>(NEARBY_COPY, &dir.join(&files.nearby)).await?;
    let points = place(FACTORY_POINTS)?;
    let points_path = dir.join(points.file_as(&FACTORY_POINTS, &files.factory_points));
    let points = take_file::<PointsAbout>(points, &points_path).await?;

    let kind = names_snapshot(&settings::required(ENGINE_IMAGE_ENV)?)?;
    let snapshots = serving_store::<NamesAbout>(&scope, kind).await?;
    let names = snapshots.names_to_serve().await?.context(
        "no scope has a snapshot of the names in the work store: the index lane writes it",
    )?;
    snapshots
        .take(&names, Path::new(&settings::required(SNAPSHOT_ENV)?))
        .await?;
    let (names_key, names_bytes, names_held) = (names.key, names.bytes, names.about.names);
    // The words of that snapshot: the service reads a typed address by the ones its engine was given.
    let said = names.about.said_by_index(&contract.index);
    let index = names_index(&contract.index, &parcels);
    ensure!(
        said.get(&index).is_some_and(|said| !said.is_empty()),
        "{names_key} says no words for the regions in the index {index}: the index lane writes a new one"
    );
    let leave = |file: &str, bytes: Vec<u8>| {
        std::fs::write(dir.join(file), bytes)
            .with_context(|| format!("failed to leave {file} in {}", dir.display()))
    };
    leave(&files.said_names, serde_json::to_vec(&said)?)?;
    if let Some(edition) = &edition {
        leave(&files.edition, serde_json::to_vec(edition)?)?;
    }
    let key = search_only_key(&settings::required(KEY_ENV)?, &contract.search_only_uid)?;
    leave(&files.search_key, key.into_bytes())?;
    println!(
        "search-serving {}",
        json!({"edition": edition.map(|edition| edition.name), "scope": scope,
               "copy": copy.key, "parcels": copy.about.parcels,
               "snapshot": names_key, "names": names_held, "indexes": said.keys().collect::<Vec<_>>(),
               "deals_by_year": deals.map(|(deals, _)| deals), "nearby": nearby.as_ref().map(|(nearby, _)| &nearby.rows),
               "factory_points": points.as_ref().map(|(points, _)| points.points),
               // What the task's volume holds: twice the edition's while the next one is open beside it.
               "bytes": {"parcels": copy.bytes, "snapshot": names_bytes, "deals_by_year": deals.map(|(_, bytes)| bytes),
                         "nearby": nearby.map(|(_, bytes)| bytes), "factory_points": points.map(|(_, bytes)| bytes)}})
    );
    Ok(())
}
