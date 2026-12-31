//! The start of a task (`init`, its init container): the shared volume gets the copies the service answers from, the names'
//! snapshot the engine beside it starts from, the search-only key that is in it and the words said for the regions, which
//! the index lane read from that same engine.
//!
//! Each kind of copy is its own lane's; a task starts without one of the kinds beside the registry's until its lane's
//! first run.
//!
//! The copies are those of the edition of the parcels in service (`serving_edition`), which it leaves beside them: the
//! service says it in every answer, and opens the next one itself. The gateway that tells it must answer: a task begun
//! without knowing would answer from an edition the other doors no longer read.
//!
//! It takes the lanes' files and writes none, and reads nothing of the lakehouse. A scope with no file yet (a new one)
//! is answered from the one written last under another, until the lane's first run writes its own, and an engine
//! release the lane has not run yet starts from the release before's. With none at all it fails, so the deployment
//! rolls back and the old task answers (2026-12-22: started without one, places and regions were 503 for hours).

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _};
use foundation_outbox::object_storage::{
    names_index, names_snapshot, search_only_key, write_record, NamesAbout, ServingFileStore,
};
use foundation_publisher_core::serving_edition;
use foundation_shared_kernel::settings::non_blank;

use crate::{copy, DataApiSettings, IndexContract, Places};

/// What the init is told beside the service's own settings.
#[derive(clap::Args)]
pub struct InitSettings {
    /// The image of the engine beside the service: a snapshot is of one release.
    #[arg(long = "engine-image", env = "FOUNDATION_PLATFORM_SEARCH_INDEX_ENGINE_IMAGE", value_parser = non_blank)]
    engine_image: String,
    /// Where that engine finds the snapshot it starts from (its `MEILI_IMPORT_SNAPSHOT`).
    #[arg(
        long = "import-snapshot",
        env = "FOUNDATION_PLATFORM_SEARCH_INDEX_IMPORT_SNAPSHOT"
    )]
    import_snapshot: PathBuf,
    /// The engine's master key; the service is given the search-only key worked out from it.
    #[arg(long = "engine-key", env = "FOUNDATION_PLATFORM_SEARCH_INDEX_API_KEY", value_parser = non_blank, hide_env_values = true)]
    engine_key: String,
}

/// Fills one task's volume.
///
/// # Errors
/// No work store is set, no scope has a copy or a snapshot, or the parcel gateway or the work store refuses.
pub async fn init(settings: &DataApiSettings, start: &InitSettings) -> anyhow::Result<()> {
    let contract = IndexContract::read()?;
    let files = &contract.serving_files;
    let store = settings
        .store()
        .context("no work store is set: the copies the lanes left are there")?;
    let dir = Path::new(&settings.serving_dir);
    let scope = settings.scope();
    // An edition is of the whole nation's copies.
    let edition = if scope.is_empty() {
        serving_edition::read().await?.map(|file| file.in_service)
    } else {
        None
    };
    let places = Places::of(edition.as_ref())?;
    for source in places.sources(files, dir, &scope) {
        ensure!(
            copy::leave(&store, &source).await? || source.kind != places.parcels,
            "no scope has a copy in the work store: the index lane writes it"
        );
    }

    let kind = names_snapshot(&start.engine_image)?;
    let snapshots: ServingFileStore<NamesAbout> =
        ServingFileStore::open(&store.settings, &store.prefix, &scope, kind).await?;
    let names = snapshots.names_to_serve().await?.context(
        "no scope has a snapshot of the names in the work store: the index lane writes it",
    )?;
    snapshots.take(&names, &start.import_snapshot).await?;
    let (snapshot, bytes, held) = (names.key, names.bytes, names.about.names);
    // The words of that snapshot: the service reads a typed address by the ones its engine was given.
    let said = names.about.said_by_index(&contract.index);
    let index = names_index(&contract.index, &places.parcels);
    ensure!(
        said.get(&index).is_some_and(|said| !said.is_empty()),
        "{snapshot} says no words for the regions in the index {index}: the index lane writes a new one"
    );
    write_record(&said, &dir.join(&files.said_names))?;
    if let Some(edition) = &edition {
        write_record(edition, &dir.join(&files.edition))?;
    }
    let key = search_only_key(&start.engine_key, &contract.search_only_uid)?;
    let left = dir.join(&files.search_key);
    std::fs::write(&left, key).with_context(|| format!("failed to leave {}", left.display()))?;
    tracing::info!(edition = ?edition.map(|edition| edition.name), ?scope, %snapshot, bytes, names = held, indexes = ?said.keys(), "the volume holds what the service and its engine start from");
    Ok(())
}
