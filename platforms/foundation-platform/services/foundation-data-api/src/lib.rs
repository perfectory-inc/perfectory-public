//! The public data API (domain 1): one service behind the edge. It answers from the serving files in the work store, one
//! edition of them a request (`serving`), beside the search engine and the deals' files of its task.
//!
//! It runs in the search task beside Meilisearch and cloudflared and listens on the task's loopback
//! only: the tunnel is its one way in. What the engine and the deals start from the task's init container leaves on the
//! shared volume (`config/search-index.contract.json`'s `serving_files`).

mod answers;
mod building_sites;
mod closed;
mod complex_deals;
mod complexes;
mod copy;
mod deal_map;
mod deal_regions;
mod deal_years;
mod deals;
mod edition;
mod factory_points;
mod industries;
mod init;
mod limits;
pub mod lot;
mod maps;
mod nearby;
mod parcel;
mod queryables;
mod refusal;
mod regions;
mod routes;
mod search;
mod serving;

use std::{net::SocketAddr, path::Path, sync::Arc};

use anyhow::Context;
use axum::{
    http::{header, HeaderName, HeaderValue},
    middleware::map_response,
    response::Response,
    routing::get,
    Router,
};
use foundation_outbox::object_storage::{SaidNames, WorkStoreSettings};
use foundation_publisher_core::serving_edition;
use foundation_shared_kernel::{panics::in_background, settings::non_blank, stop};
use meilisearch_sdk::client::Client;
use serde::Deserialize;
use utoipa::OpenApi;

pub use building_sites::{BuildingSite, BuildingSites, SiteLot};
pub use complex_deals::InsideDeals;
pub use deal_regions::{DealRegion, RegionChoice};
pub use deals::{Deal, DealsResponse};
pub use foundation_contracts::deals::{
    AreaPrice, CellDeals, DealCell, DealKind, DealParcels, DealRegionLevel, DealRegionsResponse,
    PriceBasis, RegionDeals, SoldPart, YearDeals, ZoneDeals, ZoneGroup, ZoneGroupDeals,
};
pub use foundation_contracts::factories::FactoryPoints;
pub use init::{init, InitSettings};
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
    deals_by_year: DealYears,
}

impl IndexContract {
    fn read() -> anyhow::Result<Self> {
        serde_json::from_str(INDEX_CONTRACT)
            .context("config/search-index.contract.json is not the index's shape")
    }
}

/// The kinds of deal the files by year hold (`serving_files.deals_by_year`), each a table of its name.
#[derive(Debug, Deserialize)]
struct DealYears {
    kinds: std::collections::BTreeMap<String, String>,
    /// The table of the deals on their parcels.
    mapped: String,
    placed: PlacedDeals,
}

/// The part of those files that holds the deals on parcels inside a complex.
#[derive(Debug, Deserialize)]
struct PlacedDeals {
    table: String,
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
    deals_by_year: String,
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
    /// The prefix the deals' files and the names' snapshot are under.
    #[arg(long = "copy-prefix", env = "FOUNDATION_PLATFORM_DATA_API_COPY_PREFIX", value_parser = non_blank)]
    pub copy_prefix: String,
    /// The 시도 the names' snapshot holds (two digits, comma-separated); every one when unset.
    #[arg(long = "sido", env = "FOUNDATION_PLATFORM_DATA_API_SIDO", value_parser = non_blank, value_delimiter = ',')]
    pub sido: Vec<String>,
    /// The host the served documents are read from (`https://…`, no path); the edge contract's when unset.
    #[arg(long = "documents-url", env = "FOUNDATION_PLATFORM_DATA_API_DOCUMENTS_URL", value_parser = non_blank)]
    pub documents_url: Option<String>,
    /// The release this runs, by its image: with the edition and the deals' own bytes it says whether an answer of deals can have changed. Unset
    /// (a local run), every answer is computed and tagged by its body.
    #[arg(long = "release", env = "FOUNDATION_PLATFORM_DATA_API_RELEASE", value_parser = non_blank)]
    pub release: Option<String>,
}

impl DataApiSettings {
    /// The store the files come from.
    fn store(&self) -> copy::Store {
        copy::Store {
            settings: WorkStoreSettings {
                bucket: self.copy_store.clone(),
                region: self.copy_region.clone(),
            },
            prefix: self.copy_prefix.clone(),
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

/// The routes that ask something else beside an edition.
fn beside(
    engine: search::Engine,
    deals: deal_years::Deals,
    documents: building_sites::Documents,
) -> Router {
    let sites = building_sites::Sites {
        documents,
        engine: deals.years.beside(),
    };
    Router::new()
        .route("/v1/search", get(search::search))
        .with_state(engine)
        .route(
            "/v1/places/{place_id}/building-sites",
            get(building_sites::building_sites),
        )
        .with_state(sites)
        .merge(deals.routes())
}

/// The `OpenAPI` document of the routes (`generated/openapi/data.v1.json`).
#[derive(OpenApi)]
#[openapi(
    info(title = "Perfectory data API", version = "1"),
    paths(
        search::search,
        parcel::route::parcel,
        parcel::route::units,
        parcel::route::unit_prices,
        complexes::route::complexes,
        complexes::route::complex,
        edition::edition,
        maps::maps,
        maps::tile,
        parcel::by_place::place,
        parcel::by_place::lookup,
        parcel::by_place::place_nearby,
        building_sites::building_sites,
        nearby::nearby,
        deals::deals,
        deal_map::deal_regions,
        deal_map::deal_cell,
        factory_points::factory_points,
        answers::answer,
        industries::industries,
        industries::industry_regions,
        queryables::queryables,
        regions::regions,
        regions::region_lookup
    ),
    components(schemas(
        SearchResponse,
        SearchGroup,
        NameHit,
        LotHit,
        BuildingSites,
        BuildingSite,
        SiteLot,
        DealsResponse,
        InsideDeals,
        DealKind,
        YearDeals,
        AreaPrice,
        ZoneDeals,
        ZoneGroupDeals,
        ZoneGroup,
        Deal,
        DealRegionsResponse,
        DealRegionLevel,
        RegionDeals,
        DealCell,
        DealParcels,
        CellDeals,
        PriceBasis,
        SoldPart,
        DealRegion,
        RegionChoice,
        FactoryPoints
    ))
)]
struct DataApiDocument;

/// The `OpenAPI` document the routes declare.
#[must_use]
pub fn openapi_document() -> utoipa::openapi::OpenApi {
    DataApiDocument::openapi()
}

/// Serves until a stop signal.
///
/// # Errors
/// What the init leaves is missing or unusable, the address does not parse or bind, or the server fails.
pub async fn serve(settings: &DataApiSettings) -> anyhow::Result<()> {
    let contract = IndexContract::read()?;
    let store = settings.store();
    let dir = Path::new(&settings.serving_dir);
    let deals = deal_years::Deals::open(&contract, dir, settings.release.as_deref())?;
    deals.follow(store.clone());
    let beside = beside(engine(&contract, settings)?, deals, documents(settings)?);

    let bucket = serving::Bucket::open(&store.settings).await?;
    let (keeper, serving) = serving::Keeper::new(bucket, closed::object_key()?);
    in_background(keeper.keep());
    let policy = serving_edition::policy()?;
    let named = routes::Named {
        served: HeaderName::from_bytes(policy.header.as_bytes())?,
        coming: HeaderName::from_bytes(policy.next_header.as_bytes())?,
    };
    let app = routes::router(serving, beside, named);

    let address: SocketAddr = settings
        .listen
        .parse()
        .with_context(|| format!("{} is not an address to listen on", settings.listen))?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "the data API listens");
    // As the services' shell ends each connection of a copy that was asked to stop.
    let app = app.layer(map_response(|mut response: Response| async move {
        if stop::leaving() {
            let headers = response.headers_mut();
            headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
        }
        response
    }));
    axum::serve(listener, app)
        .with_graceful_shutdown(stop::unasked()?)
        .await?;
    Ok(())
}
