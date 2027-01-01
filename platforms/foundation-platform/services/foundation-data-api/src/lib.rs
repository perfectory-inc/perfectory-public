//! The public data API (domain 1): one service behind the edge. It answers from the serving files in the work store, one
//! edition of them a request (`serving`), beside the search engine of its task.
//!
//! It runs in the search task beside Meilisearch and cloudflared and listens on the task's loopback
//! only: the tunnel is its one way in. What the engine starts from the task's init container leaves on the
//! shared volume (`config/search-index.contract.json`'s `serving_files`).

mod answers;
mod building_sites;
mod closed;
mod complex_deals;
mod complexes;
mod deal_map;
mod deal_regions;
mod deal_rows;
mod deals;
mod edition;
mod factory_points;
mod industries;
mod init;
pub mod lot;
mod nearby;
mod parcel;
mod queryables;
mod refusal;
mod regions;
mod routes;
mod search;
mod serving;

use std::{path::Path, sync::Arc};

use anyhow::Context;
use axum::http::HeaderName;
use foundation_outbox::object_storage::{SaidNames, WorkStoreSettings};
use foundation_publisher_core::serving_edition;
use foundation_shared_kernel::{panics::in_background, settings::non_blank};
use meilisearch_sdk::client::Client;
use serde::Deserialize;

pub use building_sites::{BuildingSite, BuildingSites, SiteLot};
pub use complex_deals::InsideDeals;
pub use deal_regions::{DealRegion, RegionChoice};
pub use deals::{Deal, DealsResponse};
pub use init::{init, InitSettings};
pub use routes::openapi_document;
pub use search::{LotHit, NameHit, SearchGroup, SearchParams, SearchResponse};

/// The index's one declaration, shared with the sync that fills it.
const INDEX_CONTRACT: &str = include_str!("../../../config/search-index.contract.json");
/// The edge contract: where a parcel's baked document is served.
const CONNECTIONS_CONTRACT: &str = include_str!("../../../config/r2-connections.contract.json");

/// What the service reads of the index contract.
#[derive(Debug, Deserialize)]
struct IndexContract {
    index: String,
    search_only_uid: String,
    kinds: Vec<String>,
    serving_files: ServingFiles,
    roads: Roads,
}

impl IndexContract {
    fn read() -> anyhow::Result<Self> {
        serde_json::from_str(INDEX_CONTRACT)
            .context("config/search-index.contract.json is not the index's shape")
    }
}

/// The roads the index names.
#[derive(Debug, Deserialize)]
struct Roads {
    kind: String,
}

#[derive(Debug, Deserialize)]
struct ServingFiles {
    search_key: String,
    /// The words said for a region's names (`경북` for `경상북도`, a former name for the one in force), as the engine
    /// knows them.
    said_names: String,
}

/// What the service reads of the edge contract: the parcel lane's host and document prefix.
#[derive(Debug, Deserialize)]
struct ConnectionsContract {
    parcel_by_pnu_gateway: ParcelGateway,
}

#[derive(Debug, Deserialize)]
struct ParcelGateway {
    public_hostname: String,
    request_path: GatewayPath,
}

#[derive(Debug, Deserialize)]
struct GatewayPath {
    prefix: String,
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
    /// The work store the serving files lie in.
    #[arg(long = "copy-store", env = "FOUNDATION_PLATFORM_DATA_API_COPY_STORE", value_parser = non_blank)]
    pub copy_store: String,
    /// The work store's Region.
    #[arg(long = "copy-region", env = "FOUNDATION_PLATFORM_DATA_API_COPY_REGION", value_parser = non_blank)]
    pub copy_region: String,
    /// The prefix the names' snapshot is under.
    #[arg(long = "copy-prefix", env = "FOUNDATION_PLATFORM_DATA_API_COPY_PREFIX", value_parser = non_blank)]
    pub copy_prefix: String,
    /// The 시도 the names' snapshot holds (two digits, comma-separated); every one when unset.
    #[arg(long = "sido", env = "FOUNDATION_PLATFORM_DATA_API_SIDO", value_parser = non_blank, value_delimiter = ',')]
    pub sido: Vec<String>,
    /// The host the served documents are read from (`https://…`, no path); the edge contract's when unset.
    #[arg(long = "documents-url", env = "FOUNDATION_PLATFORM_DATA_API_DOCUMENTS_URL", value_parser = non_blank)]
    pub documents_url: Option<String>,
}

impl DataApiSettings {
    /// The store the files come from.
    fn store(&self) -> WorkStoreSettings {
        WorkStoreSettings {
            bucket: self.copy_store.clone(),
            region: self.copy_region.clone(),
        }
    }

    /// The 시도 of the names' snapshot, as its lane names them; none for every one.
    fn scope(&self) -> Vec<String> {
        let mut scope = self.sido.clone();
        scope.sort();
        scope.dedup();
        scope
    }
}

/// The file `name` the init container left in `dir`.
fn left(dir: &Path, name: &str) -> anyhow::Result<Vec<u8>> {
    let path = dir.join(name);
    std::fs::read(&path).with_context(|| format!("the init container left no {}", path.display()))
}

/// The engine beside the service, and the names it was given.
fn engine(contract: &IndexContract, settings: &DataApiSettings) -> anyhow::Result<search::Engine> {
    let (dir, files) = (Path::new(&settings.serving_dir), &contract.serving_files);
    let key = String::from_utf8(left(dir, &files.search_key)?)?;
    let client = Client::new(&settings.search_url, Some(key.trim()))
        .context("the search engine's address is not usable")?;
    let said: SaidNames = serde_json::from_slice(&left(dir, &files.said_names)?)
        .context("the said names are not words and names")?;
    Ok(search::Engine {
        client,
        index: contract.index.as_str().into(),
        kinds: contract.kinds.clone().into(),
        road_kind: contract.roads.kind.as_str().into(),
        synonyms: Arc::new(said),
    })
}

/// The documents the parcels' gateway serves.
fn documents(settings: &DataApiSettings) -> anyhow::Result<building_sites::Documents> {
    let connections: ConnectionsContract = serde_json::from_str(CONNECTIONS_CONTRACT)
        .context("config/r2-connections.contract.json has no parcel gateway")?;
    let gateway = connections.parcel_by_pnu_gateway;
    let public_url = format!("https://{}", gateway.public_hostname);
    building_sites::Documents::open(
        settings.documents_url.as_deref().unwrap_or(&public_url),
        &gateway.request_path.prefix,
    )
}

/// Serves until a stop signal.
///
/// # Errors
/// What the init leaves is missing or unusable, the address does not parse or bind, or the server fails.
pub async fn serve(settings: &DataApiSettings) -> anyhow::Result<()> {
    let contract = IndexContract::read()?;
    let engine = engine(&contract, settings)?;
    let sites = building_sites::Sites {
        documents: documents(settings)?,
        engine: building_sites::engine::Engine::open()?,
    };
    let policy = serving_edition::policy()?;
    let named = routes::Named {
        served: HeaderName::from_bytes(policy.header.as_bytes())?,
        coming: HeaderName::from_bytes(policy.next_header.as_bytes())?,
    };
    let bucket = serving::Bucket::open(&settings.store()).await?;
    let (keeper, serving) = serving::Keeper::new(bucket, closed::object_key()?);
    let router = routes::router(&routes::App {
        serving,
        named,
        engine,
        sites,
        zones: Arc::new(deals::DealZones::open()?),
    })?;
    // Before it listens: the task's health check asks for an answer of an edition, and each refusal is an ERROR line.
    keeper.look().await;
    in_background(keeper.keep());
    service_shell::serve(&settings.listen, router).await
}
