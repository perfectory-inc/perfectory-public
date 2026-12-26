//! The public data API (domain 1): one service behind the edge, its first route the
//! text search, beside it the place, region and queryables routes.
//!
//! It runs in the search task beside Meilisearch and cloudflared and listens on the task's loopback
//! only: the tunnel is its one way in. What it reads the task's init container leaves on the shared
//! volume (`config/search-index.contract.json`'s `serving_files`).

mod building_sites;
mod complex_deals;
mod copy;
mod deal_map;
mod deal_regions;
mod deals;
mod factory_deals;
mod factory_points;
pub mod lot;
mod nearby;
pub mod places;
mod queryables;
pub mod regions;
mod search;

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::Context;
use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{from_fn, from_fn_with_state, map_response, Next},
    response::Response,
    routing::get,
    Router,
};
use foundation_outbox::object_storage::{
    settled_parts, WorkStoreSettings, DEAL_COPY, DEAL_YEARS, FACTORY_POINTS, NEARBY_COPY,
    PARCEL_COPY,
};
use foundation_publisher_silver::industry_codes::{industry_codes, IndustryCodes};
use foundation_shared_kernel::settings::non_blank;
use meilisearch_sdk::client::Client;
use serde::Deserialize;
use tower_http::timeout::TimeoutLayer;
use utoipa::OpenApi;

pub use building_sites::{BuildingSite, BuildingSites, SiteLot};
pub use complex_deals::InsideDeals;
pub use deal_map::{
    CellDeals, DealCell, DealParcels, DealRegionLevel, DealRegionsResponse, RegionDeals,
};
pub use deal_regions::{DealRegion, RegionChoice};
pub use deals::{
    AreaPrice, Deal, DealKind, DealsResponse, PriceBasis, SoldPart, YearDeals, ZoneDeals,
    ZoneGroup, ZoneGroupDeals,
};
pub use factory_deals::{DealYear, FactoryDeal, FactoryDealsResponse};
pub use factory_points::{
    FactoryPoints, IndustriesResponse, Industry, IndustryDivision, IndustryRegion,
    IndustryRegionsResponse, PopularIndustry,
};
pub use nearby::{HighwayAccessPoint, HighwayAccessPoints, Nearby, NearestFacility, StoresWithin};
pub use places::{Place, PlaceVersion, NO_PLACE_ID, SIDO_NOT_COVERED};
pub use regions::{FoundRegion, Level, Region, RegionLookupResponse, RegionsResponse};
pub use search::{LotHit, NameHit, SearchGroup, SearchParams, SearchResponse};

/// The index's one declaration, shared with the sync that fills it.
const INDEX_CONTRACT: &str = include_str!("../../../config/search-index.contract.json");
/// The edge contract: where a parcel's baked document is served.
const CONNECTIONS_CONTRACT: &str = include_str!("../../../config/r2-connections.contract.json");

/// The longest a request takes, its wait for a turn included; the read it waits on is stopped (`copy::Opened::read`).
const REQUEST_LIMIT: Duration = Duration::from_secs(3);

/// What the service reads of the index contract.
#[derive(Debug, Deserialize)]
struct IndexContract {
    index: String,
    kinds: Vec<String>,
    serving_files: ServingFiles,
    parcels: ParcelCopy,
    places: PlaceCopy,
    regions: RegionCopy,
    roads: RoadCopy,
    complexes: ComplexCopy,
    deals: DealCopy,
    deals_by_year: DealYears,
    nearby: nearby::NearbyCopy,
    factory_points: factory_points::FactoryPointTables,
}

impl IndexContract {
    /// Every table of the copy the service reads: a copy without one is not served.
    fn copy_tables(&self) -> [&str; 7] {
        [
            &self.parcels.table,
            &self.places.current_table,
            &self.places.versions_table,
            &self.places.codes_table,
            &self.regions.table,
            &self.regions.moves_table,
            &self.roads.table,
        ]
    }
}

/// The copy's tables of the edges of the industrial complexes' boundaries and of the 법정동 they stand in.
#[derive(Debug, Deserialize)]
struct ComplexCopy {
    table: String,
    regions_table: String,
}

/// The table of the factory deals, in a copy of its own (`serving_files.deals`).
#[derive(Debug, Deserialize)]
struct DealCopy {
    table: String,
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

/// The roads the index names and the copy's table of their building numbers.
#[derive(Debug, Deserialize)]
struct RoadCopy {
    kind: String,
    table: String,
}

#[derive(Debug, Deserialize)]
struct ServingFiles {
    search_key: String,
    /// The words said for a region's names (`경북` for `경상북도`, a former name for the one in force).
    said_names: String,
    parcels: String,
    deals: String,
    deals_by_year: String,
    nearby: String,
    factory_points: String,
}

#[derive(Debug, Deserialize)]
struct ParcelCopy {
    table: String,
    unit: String,
    status: String,
}

/// The registry tables of the copy the place routes read.
#[derive(Debug, Deserialize)]
pub struct PlaceCopy {
    /// Every place's current row, by the registry contract's rule.
    pub current_table: String,
    /// Every version the registry appended.
    pub versions_table: String,
    /// Every parcel code's place, as the one PNU-to-place rule gives it, sorted by code.
    pub codes_table: String,
}

/// The region tables of the copy.
#[derive(Debug, Deserialize)]
pub struct RegionCopy {
    /// The regions in force with their names.
    pub table: String,
    /// The codes the code-current read model says moved, and where.
    pub moves_table: String,
    /// The status of a move that ends in one code.
    pub current_status: String,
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
    /// The work store the index lane leaves newer copies in; none (a local run) keeps the first copy.
    #[arg(long = "copy-store", env = "FOUNDATION_PLATFORM_DATA_API_COPY_STORE", value_parser = non_blank, requires_all = ["copy_region", "copy_prefix"])]
    pub copy_store: Option<String>,
    /// The work store's Region.
    #[arg(long = "copy-region", env = "FOUNDATION_PLATFORM_DATA_API_COPY_REGION", value_parser = non_blank)]
    pub copy_region: Option<String>,
    /// The prefix every scope's copy is under.
    #[arg(long = "copy-prefix", env = "FOUNDATION_PLATFORM_DATA_API_COPY_PREFIX", value_parser = non_blank)]
    pub copy_prefix: Option<String>,
    /// The 시도 the copy holds (two digits, comma-separated); every one when unset.
    #[arg(long = "sido", env = "FOUNDATION_PLATFORM_DATA_API_SIDO", value_parser = non_blank, value_delimiter = ',')]
    pub sido: Vec<String>,
    /// The host the served documents are read from (`https://…`, no path); the edge contract's when unset.
    #[arg(long = "documents-url", env = "FOUNDATION_PLATFORM_DATA_API_DOCUMENTS_URL", value_parser = non_blank)]
    pub documents_url: Option<String>,
    /// The release this runs, by its image: with the copies' own bytes it says whether an answer can have changed. Unset
    /// (a local run), every answer is computed and tagged by its body.
    #[arg(long = "release", env = "FOUNDATION_PLATFORM_DATA_API_RELEASE", value_parser = non_blank)]
    pub release: Option<String>,
}

/// What every request reads.
#[derive(Clone)]
pub struct AppState {
    search: Client,
    index: Arc<str>,
    kinds: Arc<[String]>,
    copy: copy::Copy,
    /// The factory deals' copy; none until their lane's first run.
    deals: copy::Copy,
    /// The deals of each kind and year; none until their lane's first run.
    deal_years: copy::Copy,
    /// The facilities' copy; none until their lane's first run.
    nearby: copy::Copy,
    /// The registered factories as points; none until their lane's first run.
    factory_points: copy::Copy,
    copy_tables: Arc<[String]>,
    first_copy: Arc<Path>,
    first_deals: Arc<Path>,
    first_deal_years: Arc<Path>,
    first_nearby: Arc<Path>,
    first_factory_points: Arc<Path>,
    release: Option<Arc<str>>,
    parcel_table: Arc<str>,
    road_kind: Arc<str>,
    road_table: Arc<str>,
    complex_table: Arc<str>,
    complex_region_table: Arc<str>,
    deal_table: Arc<str>,
    deal_kinds: Arc<[String]>,
    placed_table: Arc<str>,
    mapped_table: Arc<str>,
    nearby_tables: Arc<nearby::NearbyCopy>,
    factory_point_tables: Arc<factory_points::FactoryPointTables>,
    industries: Arc<IndustryCodes>,
    parcel_unit: Arc<str>,
    parcel_status: Arc<str>,
    places: Arc<PlaceCopy>,
    regions: Arc<RegionCopy>,
    document_base: Arc<str>,
    documents: building_sites::Documents,
    queryables: Arc<[u8]>,
    synonyms: Arc<std::collections::BTreeMap<String, Vec<String>>>,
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
        let said_path = dir.join(&contract.serving_files.said_names);
        let said = std::fs::read(&said_path).with_context(|| {
            format!(
                "no said names at {}: the init container writes them",
                said_path.display()
            )
        })?;
        let search = Client::new(&settings.search_url, Some(key.trim()))
            .context("the search engine's address is not usable")?;
        let parcels_path = dir.join(&contract.serving_files.parcels);
        let copy_tables: Arc<[String]> = contract.copy_tables().map(str::to_owned).into();
        let copy = copy::Copy::open()?;
        if parcels_path.exists() {
            copy.serve(&parcels_path, &contract.copy_tables())?;
        } else {
            tracing::warn!(path = %parcels_path.display(), "no registry copy: lot numbers, road addresses, places and regions are not answered");
        }
        let deals_path = dir.join(&contract.serving_files.deals);
        let deals = beside(&copy, &deals_path, &[&contract.deals.table])?;
        let deal_years_dir = dir.join(&contract.serving_files.deals_by_year);
        let deal_years = copy.beside();
        let placed_table = contract.deals_by_year.placed.table.into();
        let mapped_table = contract.deals_by_year.mapped.into();
        let deal_kinds: Arc<[String]> = contract.deals_by_year.kinds.into_keys().collect();
        if let Some(record) = settled_parts::<serde_json::Value>(&deal_years_dir) {
            let kinds: Vec<&str> = deal_kinds.iter().map(String::as_str).collect();
            deal_years.serve_parts(&deal_years_dir, &record, &kinds)?;
        } else {
            tracing::warn!(path = %deal_years_dir.display(), "no deals by year: none are answered");
        }
        let nearby_path = dir.join(&contract.serving_files.nearby);
        let nearby = beside(&copy, &nearby_path, &contract.nearby.tables())?;
        let points_path = dir.join(&contract.serving_files.factory_points);
        let factory_points = beside(&copy, &points_path, &contract.factory_points.tables())?;
        let connections: ConnectionsContract = serde_json::from_str(CONNECTIONS_CONTRACT)
            .context("config/r2-connections.contract.json has no parcel gateway")?;
        let gateway = connections.parcel_by_pnu_gateway;
        let public_url = format!("https://{}", gateway.public_hostname);
        let documents = building_sites::Documents::open(
            settings.documents_url.as_deref().unwrap_or(&public_url),
            &gateway.request_path.prefix,
        )?;
        Ok(Self {
            search,
            index: contract.index.into(),
            kinds: contract.kinds.into(),
            copy,
            deals,
            deal_years,
            nearby,
            factory_points,
            copy_tables,
            first_copy: parcels_path.into(),
            first_deals: deals_path.into(),
            first_deal_years: deal_years_dir.into(),
            first_nearby: nearby_path.into(),
            first_factory_points: points_path.into(),
            release: settings.release.as_deref().map(Into::into),
            parcel_table: contract.parcels.table.into(),
            road_kind: contract.roads.kind.into(),
            road_table: contract.roads.table.into(),
            complex_table: contract.complexes.table.into(),
            complex_region_table: contract.complexes.regions_table.into(),
            deal_table: contract.deals.table.into(),
            deal_kinds,
            placed_table,
            mapped_table,
            nearby_tables: Arc::new(contract.nearby),
            factory_point_tables: Arc::new(contract.factory_points),
            industries: Arc::new(industry_codes()?),
            parcel_unit: contract.parcels.unit.into(),
            parcel_status: contract.parcels.status.into(),
            places: Arc::new(contract.places),
            regions: Arc::new(contract.regions),
            document_base: format!("{public_url}{}", gateway.request_path.prefix).into(),
            documents,
            queryables: queryables::document()?,
            synonyms: Arc::new(
                serde_json::from_slice(&said).context("the said names are not words and names")?,
            ),
        })
    }
}

impl AppState {
    /// Serves the copy at `path` from the next request on, as a newer one the lane left is; a request already reading
    /// ends on the copy it began with.
    ///
    /// # Errors
    /// The copy does not open or lacks a table the service reads: the one in service stays.
    pub fn serve_copy(&self, path: &Path) -> anyhow::Result<()> {
        let tables: Vec<&str> = self.copy_tables.iter().map(String::as_str).collect();
        self.copy.serve(path, &tables)
    }

    /// Where newer copies come from: the registry's of the settings' 시도, the deals', the deals' by year,
    /// the facilities' and the factory points' of every one; `None` when the settings name no work store.
    fn copy_sources(&self, settings: &DataApiSettings) -> Option<[copy::Source; 5]> {
        let mut scope = settings.sido.clone();
        scope.sort();
        scope.dedup();
        let registry = copy::Source {
            store: WorkStoreSettings {
                bucket: settings.copy_store.clone()?,
                region: settings.copy_region.clone()?,
            },
            prefix: settings.copy_prefix.clone()?,
            scope,
            kind: PARCEL_COPY,
            first: self.first_copy.to_path_buf(),
            in_parts: false,
        };
        let deals = copy::Source {
            scope: Vec::new(),
            kind: DEAL_COPY,
            first: self.first_deals.to_path_buf(),
            ..registry.clone()
        };
        let deal_years = copy::Source {
            kind: DEAL_YEARS,
            first: self.first_deal_years.to_path_buf(),
            in_parts: true,
            ..deals.clone()
        };
        let nearby = copy::Source {
            kind: NEARBY_COPY,
            first: self.first_nearby.to_path_buf(),
            ..deals.clone()
        };
        let factory_points = copy::Source {
            kind: FACTORY_POINTS,
            first: self.first_factory_points.to_path_buf(),
            ..deals.clone()
        };
        Some([registry, deals, deal_years, nearby, factory_points])
    }
}

/// The file at `path` with its `tables`, served beside `copy`; empty when its lane has written none yet.
fn beside(copy: &copy::Copy, path: &Path, tables: &[&str]) -> anyhow::Result<copy::Copy> {
    let file = copy.beside();
    if path.exists() {
        file.serve(path, tables)?;
    } else {
        tracing::warn!(path = %path.display(), "no such file yet: nothing is answered from it");
    }
    Ok(file)
}

/// Answers "unchanged" to who holds this release's answer from the copies in service, reading none of them.
async fn unless_changed(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let edition = state.release.as_deref().zip(state.copy.edition());
    match edition {
        Some((release, copies)) => {
            let edition = format!("{release} {copies}");
            foundation_http_validators::validate_edition(&edition, request, next).await
        }
        None => next.run(request).await,
    }
}

/// The routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        // Above the layer, the routes the copies alone answer; below it, those that ask something else too.
        .route("/v1/places/{place_id}", get(places::place))
        .route("/v1/places/{place_id}/nearby", get(nearby::nearby))
        .route("/v1/places:lookup", get(places::lookup))
        .route("/v1/deals", get(deals::deals))
        .route("/v1/deals/regions", get(deal_map::deal_regions))
        .route("/v1/deals/cells/14/{x}/{y}", get(deal_map::deal_cell))
        .route("/v1/factory-deals", get(factory_deals::factory_deals))
        .route("/v1/factories/points", get(factory_points::factory_points))
        .route("/v1/industries", get(factory_points::industries))
        .route(
            "/v1/industries/regions",
            get(factory_points::industry_regions),
        )
        .route("/v1/queryables", get(queryables::queryables))
        .route("/v1/regions", get(regions::regions))
        .route("/v1/regions:lookup", get(regions::region_lookup))
        .route_layer(from_fn_with_state(state.clone(), unless_changed))
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/search", get(search::search))
        .route(
            "/v1/places/{place_id}/building-sites",
            get(building_sites::building_sites),
        )
        .with_state(state)
        .layer(TimeoutLayer::with_status_code(
            StatusCode::SERVICE_UNAVAILABLE,
            REQUEST_LIMIT,
        ))
        // A 503 says when to ask again.
        .layer(map_response(|mut response: Response| async move {
            if response.status() == StatusCode::SERVICE_UNAVAILABLE {
                let after = HeaderValue::from_static("2");
                response.headers_mut().insert(header::RETRY_AFTER, after);
            }
            response
        }))
        // The edge keeps each body and asks again with its tag (foundation_http_validators).
        .layer(from_fn(foundation_http_validators::validate))
}

/// The `OpenAPI` document of the routes (`generated/openapi/data.v1.json`).
#[derive(OpenApi)]
#[openapi(
    info(title = "Perfectory data API", version = "1"),
    paths(
        search::search,
        places::place,
        places::lookup,
        building_sites::building_sites,
        nearby::nearby,
        deals::deals,
        deal_map::deal_regions,
        deal_map::deal_cell,
        factory_deals::factory_deals,
        factory_points::factory_points,
        factory_points::industries,
        factory_points::industry_regions,
        queryables::queryables,
        regions::regions,
        regions::region_lookup
    ),
    components(schemas(
        SearchResponse,
        SearchGroup,
        NameHit,
        LotHit,
        Place,
        PlaceVersion,
        BuildingSites,
        BuildingSite,
        SiteLot,
        Nearby,
        NearestFacility,
        HighwayAccessPoints,
        HighwayAccessPoint,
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
        FactoryDealsResponse,
        DealRegion,
        RegionChoice,
        DealYear,
        FactoryDeal,
        FactoryPoints,
        Industry,
        IndustriesResponse,
        PopularIndustry,
        IndustryDivision,
        IndustryRegionsResponse,
        IndustryRegion,
        RegionsResponse,
        RegionLookupResponse,
        FoundRegion,
        Region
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
/// The address does not parse or bind, or the server fails.
pub async fn serve(settings: &DataApiSettings) -> anyhow::Result<()> {
    let state = AppState::open(settings)?;
    let address: SocketAddr = settings
        .listen
        .parse()
        .with_context(|| format!("{} is not an address to listen on", settings.listen))?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "the data API listens");
    if let Some([registry, deals, deal_years, nearby, factory_points]) =
        state.copy_sources(settings)
    {
        tokio::spawn(copy::follow(
            state.copy.clone(),
            registry,
            state.copy_tables.to_vec(),
        ));
        tokio::spawn(copy::follow(
            state.deals.clone(),
            deals,
            vec![state.deal_table.to_string()],
        ));
        tokio::spawn(copy::follow(
            state.deal_years.clone(),
            deal_years,
            state.deal_kinds.to_vec(),
        ));
        tokio::spawn(copy::follow(
            state.nearby.clone(),
            nearby,
            state.nearby_tables.tables().map(str::to_owned).to_vec(),
        ));
        tokio::spawn(copy::follow(
            state.factory_points.clone(),
            factory_points,
            state
                .factory_point_tables
                .tables()
                .map(str::to_owned)
                .to_vec(),
        ));
    }
    axum::serve(listener, router(state))
        .with_graceful_shutdown(foundation_shared_kernel::stop::stopped())
        .await?;
    Ok(())
}
