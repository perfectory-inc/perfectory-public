//! The start of a data API task (`init-search-serving`, its init container): the shared volume gets the index lane's
//! `DuckDB` copy, the search-only key and the words said for the regions, and the task's empty engine the names.
//!
//! It takes the lane's copy and writes none. A scope with no copy yet (a new one) is answered from the copy written
//! last under another, until the lane's first run writes its own. With none at all it fails, so the deployment rolls
//! back and the old task answers (2026-12-22: started without one, places and regions were 503 for hours).

use std::path::PathBuf;

use anyhow::Context as _;
use foundation_outbox::object_storage::{write_record, PARCEL_COPY};
use foundation_shared_kernel::settings;
use meilisearch_sdk::client::Client;
use serde_json::json;

use crate::search_name_index_sync::{
    fill, index_contract, run_scope, search_key, serving_store, table_head, CopyAbout, KEY_ENV,
    WORK_ENV,
};

/// The task's engine, on its loopback.
const URL_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_URL";
/// The volume the service reads.
const SERVING_DIR_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_SERVING_DIR";

/// Fills one task's volume and engine.
///
/// # Errors
/// A setting is missing, no scope has a copy, or the lakehouse, the engine or the work store refuses.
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

    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let head = table_head(&catalog, &contract)
        .await?
        .context("the names' table holds no snapshot yet")?;
    let client = Client::new(
        settings::required(URL_ENV)?,
        Some(settings::required(KEY_ENV)?),
    )
    .context("the search engine's address is not usable")?;
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let (filled, _) = fill(&client, &contract, &scope, head, None, &work, None).await?;
    // The words the engine itself was given: the service reads a typed address by the same ones.
    let said = client.index(&contract.index).get_synonyms().await?;
    std::fs::write(
        dir.join(&contract.serving_files.said_names),
        serde_json::to_vec(&said)?,
    )
    .with_context(|| format!("failed to leave the said names in {}", dir.display()))?;
    let key = search_key(&client, &contract).await?;
    std::fs::write(dir.join(&contract.serving_files.search_key), key)
        .with_context(|| format!("failed to leave the search key in {}", dir.display()))?;
    println!(
        "search-serving {}",
        json!({"copy": copy.key, "parcels": copy.about.parcels, "names": filled.names, "said": said.len(), "scope": scope})
    );
    Ok(())
}
