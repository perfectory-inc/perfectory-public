//! The public data API (root ADR-0655, domain 1): one service behind the edge, its first route the
//! text search (root ADR-0657).
//!
//! It runs in the search task beside Meilisearch and cloudflared and listens on the task's loopback
//! only: the tunnel is its one way in. What it reads the task's init container leaves on the shared
//! volume (`config/search-index.contract.json`'s `serving_files`).

pub mod lot;
mod search;

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Context;
use axum::{routing::get, Router};
use foundation_shared_kernel::settings::non_blank;
use meilisearch_sdk::client::Client;
use serde::Deserialize;
use utoipa::OpenApi;

pub use search::{LotHit, NameHit, SearchGroup, SearchParams, SearchResponse};

/// The index's one declaration, shared with the sync that fills it (root ADR-0657 §2).
const INDEX_CONTRACT: &str = include_str!("../../../config/search-index.contract.json");

/// What the service reads of the index contract.
#[derive(Debug, Deserialize)]
struct IndexContract {
    index: String,
    kinds: Vec<String>,
    serving_files: ServingFiles,
    parcels: ParcelCopy,
}

#[derive(Debug, Deserialize)]
struct ServingFiles {
    search_key: String,
    parcels: String,
}

#[derive(Debug, Deserialize)]
struct ParcelCopy {
    table: String,
}

/// The service's settings.
#[derive(Debug, clap::Args)]
pub struct DataApiSettings {
    /// Where the service listens: the task's loopback, which cloudflared reaches.
    #[arg(long = "listen", env = "FOUNDATION_PLATFORM_DATA_API_LISTEN", value_parser = non_blank, default_value = "127.0.0.1:8080")]
    pub listen: String,
    /// The search engine beside it.
    #[arg(long = "search-url", env = "FOUNDATION_PLATFORM_DATA_API_SEARCH_URL", value_parser = non_blank)]
    pub search_url: String,
    /// The shared volume the init container wrote.
    #[arg(long = "serving-dir", env = "FOUNDATION_PLATFORM_DATA_API_SERVING_DIR", value_parser = non_blank)]
    pub serving_dir: String,
}

/// What every request reads.
#[derive(Clone)]
pub struct AppState {
    search: Client,
    index: Arc<str>,
    kinds: Arc<[String]>,
    parcels: Option<Arc<Mutex<duckdb::Connection>>>,
    parcel_table: Arc<str>,
}

impl AppState {
    /// The state from `settings`: the search-only key and the parcel copy the init left.
    ///
    /// # Errors
    /// The contract does not read, the key file is missing, or the engine's address or the parcel
    /// copy is unusable.
    pub fn open(settings: &DataApiSettings) -> anyhow::Result<Self> {
        let contract: IndexContract = serde_json::from_str(INDEX_CONTRACT)
            .context("config/search-index.contract.json is not the index's shape")?;
        let dir = PathBuf::from(&settings.serving_dir);
        let key_path = dir.join(&contract.serving_files.search_key);
        let key = std::fs::read_to_string(&key_path).with_context(|| {
            format!(
                "no search key at {}: the init container writes it",
                key_path.display()
            )
        })?;
        let search = Client::new(&settings.search_url, Some(key.trim()))
            .context("the search engine's address is not usable")?;
        let parcels_path = dir.join(&contract.serving_files.parcels);
        let parcels = if parcels_path.exists() {
            let config = duckdb::Config::default().access_mode(duckdb::AccessMode::ReadOnly)?;
            let connection = duckdb::Connection::open_with_flags(&parcels_path, config)
                .with_context(|| {
                    format!("failed to open the parcel copy {}", parcels_path.display())
                })?;
            Some(Arc::new(Mutex::new(connection)))
        } else {
            tracing::warn!(path = %parcels_path.display(), "no parcel copy: lot numbers are not answered");
            None
        };
        Ok(Self {
            search,
            index: contract.index.into(),
            kinds: contract.kinds.into(),
            parcels,
            parcel_table: contract.parcels.table.into(),
        })
    }
}

/// The routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/search", get(search::search))
        .with_state(state)
}

/// The `OpenAPI` document of the routes (`docs/openapi/data.v1.json`, root ADR-0655 decision 7).
#[derive(OpenApi)]
#[openapi(
    info(title = "Perfectory data API", version = "1"),
    paths(search::search),
    components(schemas(SearchResponse, SearchGroup, NameHit, LotHit))
)]
struct DataApiDocument;

/// The `OpenAPI` document the routes declare.
#[must_use]
pub fn openapi_document() -> utoipa::openapi::OpenApi {
    DataApiDocument::openapi()
}

/// Resolves when the task is asked to stop: ECS sends SIGTERM, a terminal Ctrl-C.
async fn stopped() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Serves until a stop signal.
///
/// # Errors
/// The address does not parse or bind, or the server fails.
pub async fn serve(settings: &DataApiSettings) -> anyhow::Result<()> {
    let state = AppState::open(settings)?;
    let address: SocketAddr = settings
        .listen
        .parse()
        .with_context(|| format!("{} is not an address to listen on", settings.listen))?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "the data API listens");
    axum::serve(listener, router(state))
        .with_graceful_shutdown(stopped())
        .await?;
    Ok(())
}
