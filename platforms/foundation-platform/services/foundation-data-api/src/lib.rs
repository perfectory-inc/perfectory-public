//! The public data API (domain 1): one service behind the edge, its first route the
//! text search, beside it the place, region and queryables routes.
//!
//! It runs in the search task beside Meilisearch and cloudflared and listens on the task's loopback
//! only: the tunnel is its one way in. What it reads the task's init container leaves on the shared
//! volume (`config/search-index.contract.json`'s `serving_files`).

mod building_sites;
mod closed;
mod complex_deals;
mod complexes;
mod copy;
mod deal_map;
mod deal_regions;
mod deals;
mod edition;
mod editions;
mod factory_points;
mod init;
mod limits;
pub mod lot;
mod maps;
mod nearby;
mod parcel;
pub mod places;
mod queryables;
mod refusal;
pub mod regions;
mod routes;
mod search;
mod serving;

use std::{collections::BTreeMap, net::SocketAddr, path::Path, sync::Arc};

use anyhow::Context;
use axum::{
    extract::{Request, State},
    http::{header, HeaderName, HeaderValue},
    middleware::{from_fn, from_fn_with_state, map_response, Next},
    response::Response,
    routing::get,
    Router,
};
use foundation_outbox::object_storage::{
    names_index, SaidNames, ServingFileKind, WorkStoreSettings, DEAL_YEARS, FACTORY_POINTS,
    NEARBY_COPY, PARCEL_COPY,
};
use foundation_publisher_core::serving_edition::{self, Edition};
use foundation_shared_kernel::{
    industry_codes::{industry_codes, IndustryCodes},
    panics::in_background,
    settings::non_blank,
    stop,
};
use meilisearch_sdk::client::Client;
use serde::Deserialize;
use utoipa::OpenApi;

pub use building_sites::{BuildingSite, BuildingSites, SiteLot};
pub use complex_deals::InsideDeals;
pub use deal_regions::{DealRegion, RegionChoice};
pub use deals::{Deal, DealsResponse};
pub use factory_points::{
    IndustriesResponse, IndustryDivision, IndustryRegion, IndustryRegionsResponse, PopularIndustry,
};
pub use foundation_contracts::deals::{
    AreaPrice, CellDeals, DealCell, DealKind, DealParcels, DealRegionLevel, DealRegionsResponse,
    PriceBasis, RegionDeals, SoldPart, YearDeals, ZoneDeals, ZoneGroup, ZoneGroupDeals,
};
pub use foundation_contracts::factories::{FactoryPoints, Industry};
pub use init::{init, InitSettings};
pub use nearby::{HighwayAccessPoint, HighwayAccessPoints, Nearby, NearestFacility, StoresWithin};
pub use places::{Place, PlaceVersion, NO_PLACE_ID, SIDO_NOT_COVERED};
pub use regions::{FoundRegion, Level, Region, RegionLookupResponse, RegionsResponse};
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
    parcels: ParcelCopy,
    places: PlaceCopy,
    regions: RegionCopy,
    roads: RoadCopy,
    complexes: ComplexCopy,
    deals_by_year: DealYears,
    nearby: nearby::NearbyCopy,
    factory_points: factory_points::FactoryPointTables,
}

impl IndexContract {
    fn read() -> anyhow::Result<Self> {
        serde_json::from_str(INDEX_CONTRACT)
            .context("config/search-index.contract.json is not the index's shape")
    }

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
    /// The words said for a region's names (`경북` for `경상북도`, a former name for the one in force), by the index of
    /// the engine that knows them.
    said_names: String,
    /// The edition the files are of; no such file while none is named.
    edition: String,
    parcels: String,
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
    /// The other codes of the 동 those codes are of, each with every one they are under.
    pub other_codes_table: String,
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
    /// The work store the lanes leave newer copies in; none (a local run) keeps the first ones, of one edition.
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

/// Where the copies that hold a parcel's number come from: places of its own for each edition of the parcels.
#[derive(Debug)]
struct Places {
    parcels: ServingFileKind,
    deal_years: ServingFileKind,
    factory_points: ServingFileKind,
}

impl Places {
    /// Those of `edition`; without one, the places the kinds always had.
    fn of(edition: Option<&Edition>) -> anyhow::Result<Self> {
        let place = |kind: ServingFileKind| match edition {
            Some(edition) => edition.place(&kind),
            None => Ok(kind),
        };
        Ok(Self {
            parcels: place(PARCEL_COPY)?,
            deal_years: place(DEAL_YEARS)?,
            factory_points: place(FACTORY_POINTS)?,
        })
    }

    /// Where each of their copies comes from and lies in `dir`, no table of it named: the registry's of `scope`, the
    /// deals' by year, the facilities' and the factory points' of every 시도.
    fn sources(&self, files: &ServingFiles, dir: &Path, scope: &[String]) -> [copy::Source; 4] {
        let source = |kind: &ServingFileKind, first: String| copy::Source {
            scope: Vec::new(),
            kind: kind.clone(),
            first: dir.join(first),
            in_parts: false,
            tables: Vec::new(),
        };
        let registry = self.parcels.file_as(&PARCEL_COPY, &files.parcels);
        let deals = self.deal_years.file_as(&DEAL_YEARS, &files.deals_by_year);
        let points = self
            .factory_points
            .file_as(&FACTORY_POINTS, &files.factory_points);
        [
            copy::Source {
                scope: scope.to_vec(),
                ..source(&self.parcels, registry)
            },
            copy::Source {
                in_parts: true,
                ..source(&self.deal_years, deals)
            },
            source(&NEARBY_COPY, files.nearby.clone()),
            source(&self.factory_points, points),
        ]
    }
}

/// The names this task's search engine was given.
struct Names {
    /// The index of the names of no edition.
    index: String,
    /// Every index of names, an edition's each, with the words said for the regions in it.
    said: BTreeMap<String, SaidNames>,
}

impl Names {
    /// The index of the edition whose copies come from `places`, and its words.
    fn of(&self, places: &Places) -> anyhow::Result<(Arc<str>, Arc<SaidNames>)> {
        let index = names_index(&self.index, &places.parcels);
        let words = self
            .said
            .get(&index)
            .with_context(|| format!("this task's engine was given no index {index}"))?;
        Ok((index.into(), Arc::new(words.clone())))
    }
}

impl DataApiSettings {
    /// The store newer copies come from; `None` when no work store is set.
    fn store(&self) -> Option<copy::Store> {
        Some(copy::Store {
            settings: WorkStoreSettings {
                bucket: self.copy_store.clone()?,
                region: self.copy_region.clone()?,
            },
            prefix: self.copy_prefix.clone()?,
        })
    }

    /// The 시도 of the registry's copy, as its lane names them; none for every one.
    fn scope(&self) -> Vec<String> {
        let mut scope = self.sido.clone();
        scope.sort();
        scope.dedup();
        scope
    }
}

/// What every request reads: of one edition of the parcels.
#[derive(Clone)]
pub struct AppState {
    /// The edition; none while the parcel gateway names none.
    edition: Option<Arc<Edition>>,
    /// The header every answer names it in.
    named: Option<(HeaderName, HeaderValue)>,
    copies_from: Arc<Places>,
    search: Client,
    names: Arc<Names>,
    /// The index of the edition's names.
    index: Arc<str>,
    kinds: Arc<[String]>,
    copy: copy::Copy,
    /// The deals of each kind; none until their lane's first run.
    deal_years: copy::Copy,
    /// The facilities' copy; none until their lane's first run.
    nearby: copy::Copy,
    /// The registered factories as points; none until their lane's first run.
    factory_points: copy::Copy,
    copy_tables: Arc<[String]>,
    /// The volume the copies lie on, what each is called there, and the 시도 the registry's holds.
    dir: Arc<Path>,
    files: Arc<ServingFiles>,
    scope: Arc<[String]>,
    release: Option<Arc<str>>,
    parcel_table: Arc<str>,
    road_kind: Arc<str>,
    road_table: Arc<str>,
    complex_table: Arc<str>,
    complex_region_table: Arc<str>,
    deal_kinds: Arc<[String]>,
    placed_table: Arc<str>,
    mapped_table: Arc<str>,
    deal_zones: Arc<deals::DealZones>,
    nearby_tables: Arc<nearby::NearbyCopy>,
    factory_point_tables: Arc<factory_points::FactoryPointTables>,
    industries: Arc<IndustryCodes>,
    parcel_unit: Arc<str>,
    parcel_status: Arc<str>,
    places: Arc<PlaceCopy>,
    regions: Arc<RegionCopy>,
    documents: building_sites::Documents,
    queryables: Arc<[u8]>,
    /// The words said for the regions in that index.
    synonyms: Arc<SaidNames>,
}

impl AppState {
    /// The state from `settings`: the search-only key and the parcel copy the init left.
    ///
    /// # Errors
    /// The contract does not read, the key file is missing, or the engine's address or the parcel
    /// copy is unusable.
    pub fn open(settings: &DataApiSettings) -> anyhow::Result<Self> {
        let contract = IndexContract::read()?;
        let dir = Path::new(&settings.serving_dir);
        let left = |file: &str| {
            let path = dir.join(file);
            std::fs::read(&path)
                .with_context(|| format!("the init container left no {}", path.display()))
        };
        let copy_tables = contract.copy_tables().map(str::to_owned);
        let files = contract.serving_files;
        let key = String::from_utf8(left(&files.search_key)?)?;
        let search = Client::new(&settings.search_url, Some(key.trim()))
            .context("the search engine's address is not usable")?;
        let names = Names {
            index: contract.index,
            said: serde_json::from_slice(&left(&files.said_names)?)
                .context("the said names are not words and names by index")?,
        };
        let edition: Option<Edition> = dir
            .join(&files.edition)
            .exists()
            .then(|| {
                serde_json::from_slice(&left(&files.edition)?)
                    .context("the copies' edition does not read")
            })
            .transpose()?;
        let copies_from = Places::of(edition.as_ref())?;
        let (index, synonyms) = names.of(&copies_from)?;
        let copy = copy::Copy::open()?;
        let connections: ConnectionsContract = serde_json::from_str(CONNECTIONS_CONTRACT)
            .context("config/r2-connections.contract.json has no parcel gateway")?;
        let gateway = connections.parcel_by_pnu_gateway;
        let public_url = format!("https://{}", gateway.public_hostname);
        let documents = building_sites::Documents::open(
            settings.documents_url.as_deref().unwrap_or(&public_url),
            &gateway.request_path.prefix,
        )?;
        let state = Self {
            named: edition.as_ref().map(named).transpose()?,
            edition: edition.map(Arc::new),
            copies_from: Arc::new(copies_from),
            search,
            names: Arc::new(names),
            index,
            kinds: contract.kinds.into(),
            deal_years: copy.beside(),
            nearby: copy.beside(),
            factory_points: copy.beside(),
            copy,
            copy_tables: copy_tables.into(),
            dir: dir.into(),
            files: Arc::new(files),
            scope: settings.scope().into(),
            release: settings.release.as_deref().map(Into::into),
            parcel_table: contract.parcels.table.into(),
            road_kind: contract.roads.kind.into(),
            road_table: contract.roads.table.into(),
            complex_table: contract.complexes.table.into(),
            complex_region_table: contract.complexes.regions_table.into(),
            deal_kinds: contract.deals_by_year.kinds.into_keys().collect(),
            placed_table: contract.deals_by_year.placed.table.into(),
            mapped_table: contract.deals_by_year.mapped.into(),
            deal_zones: Arc::new(deals::DealZones::open()?),
            nearby_tables: Arc::new(contract.nearby),
            factory_point_tables: Arc::new(contract.factory_points),
            industries: Arc::new(industry_codes()?),
            parcel_unit: contract.parcels.unit.into(),
            parcel_status: contract.parcels.status.into(),
            places: Arc::new(contract.places),
            regions: Arc::new(contract.regions),
            documents,
            queryables: queryables::document()?,
            synonyms,
        };
        for (copy, source) in state.copies() {
            if !copy.serve_first(&source)? {
                tracing::warn!(path = %source.first.display(), "no such copy yet: nothing is answered from it");
            }
        }
        Ok(state)
    }

    /// The state of `edition`, on the same engines: a copy both editions have at one place is shared, another is not open
    /// yet ([`Self::copies`]).
    ///
    /// # Errors
    /// It names a record that is not of its kind, or this task's search engine has no names of it.
    fn of_edition(&self, edition: &Edition) -> anyhow::Result<Self> {
        let copies_from = Places::of(Some(edition))?;
        let (index, synonyms) = self.names.of(&copies_from)?;
        let (now, then) = (&*self.copies_from, &copies_from);
        let copy = self.copy.apart(now.parcels.name == then.parcels.name);
        let beside = |held: &copy::Copy, now: &ServingFileKind, then: &ServingFileKind| {
            if now.name == then.name {
                copy.sharing(held)
            } else {
                copy.beside()
            }
        };
        Ok(Self {
            named: Some(named(edition)?),
            edition: Some(Arc::new(edition.clone())),
            index,
            synonyms,
            deal_years: beside(&self.deal_years, &now.deal_years, &then.deal_years),
            nearby: copy.sharing(&self.nearby),
            factory_points: beside(
                &self.factory_points,
                &now.factory_points,
                &then.factory_points,
            ),
            copy,
            copies_from: Arc::new(copies_from),
            ..self.clone()
        })
    }
}

/// The header an answer of `edition` names it in.
fn named(edition: &Edition) -> anyhow::Result<(HeaderName, HeaderValue)> {
    Ok((
        HeaderName::from_bytes(serving_edition::policy()?.header.as_bytes())?,
        HeaderValue::from_str(&edition.name)?,
    ))
}

impl AppState {
    /// The name of its edition, empty while there is none.
    fn edition_name(&self) -> &str {
        self.edition
            .as_ref()
            .map_or("", |edition| edition.name.as_str())
    }

    /// Serves the copy at `path` from the next request on, as a newer one the lane left is; a request already reading
    /// ends on the copy it began with.
    ///
    /// # Errors
    /// The copy does not open or lacks a table the service reads: the one in service stays.
    pub fn serve_copy(&self, path: &Path) -> anyhow::Result<()> {
        let tables: Vec<&str> = self.copy_tables.iter().map(String::as_str).collect();
        self.copy.serve(path, &tables)
    }

    /// Each copy it answers from with where that comes from and lies, and the tables it reads of it.
    fn copies(&self) -> [(copy::Copy, copy::Source); 4] {
        let [registry, deals, nearby, points] =
            self.copies_from
                .sources(&self.files, &self.dir, &self.scope);
        let read = |copy: &copy::Copy, source: copy::Source, tables: Vec<String>| {
            (copy.clone(), copy::Source { tables, ..source })
        };
        let near = self.nearby_tables.tables().map(str::to_owned).to_vec();
        let made = self.factory_point_tables.tables();
        [
            read(&self.copy, registry, self.copy_tables.to_vec()),
            read(&self.deal_years, deals, self.deal_kinds.to_vec()),
            read(&self.nearby, nearby, near),
            read(
                &self.factory_points,
                points,
                made.map(str::to_owned).to_vec(),
            ),
        ]
    }
}

/// Answers "unchanged" to who holds this release's answer from the copies in service, reading none of them.
async fn unless_changed(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let edition = state.release.as_deref().zip(state.copy.edition());
    match edition {
        Some((release, copies)) => {
            let edition = format!("{release} {} {copies}", state.edition_name());
            foundation_http_validators::validate_edition(&edition, request, next).await
        }
        None => next.run(request).await,
    }
}

/// The routes, answered from one edition.
pub fn router(state: AppState) -> Router {
    let (edition, named): (Arc<str>, _) = (state.edition_name().into(), state.named.clone());
    let routes = Router::new()
        // Above the layer, the routes the copies alone answer; below it, those that ask something else too.
        .route("/v1/places/{place_id}", get(places::place))
        .route("/v1/places/{place_id}/nearby", get(nearby::nearby))
        .route("/v1/places:lookup", get(places::lookup))
        .route("/v1/deals", get(deals::deals))
        .route("/v1/deals/regions", get(deal_map::deal_regions))
        .route("/v1/deals/cells/14/{x}/{y}", get(deal_map::deal_cell))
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
        .with_state(state);
    limits::within_limits(routes)
        // The edge keeps each body and asks again with its tag (foundation_http_validators).
        .layer(from_fn(move |request: Request, next: Next| {
            let edition = Arc::clone(&edition);
            async move { foundation_http_validators::validate_in(&edition, request, next).await }
        }))
        .layer(map_response(move |mut response: Response| {
            let named = named.clone();
            async move {
                response.headers_mut().extend(named);
                response
            }
        }))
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
        places::place,
        places::lookup,
        building_sites::building_sites,
        nearby::nearby,
        deals::deals,
        deal_map::deal_regions,
        deal_map::deal_cell,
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
        DealRegion,
        RegionChoice,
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

/// The `OpenAPI` document the routes declare, with what each section of a parcel says ([`parcel::sections`]).
///
/// # Errors
/// A section's folder says what the routes do not answer.
pub fn openapi_document() -> anyhow::Result<serde_json::Value> {
    let mut document = serde_json::to_value(DataApiDocument::openapi())?;
    parcel::sections::describe(&mut document)?;
    Ok(document)
}

/// The routes answered from the serving files in the work store, kept on the edition in service.
async fn serving_routes(work_store: &WorkStoreSettings) -> anyhow::Result<Router> {
    let bucket = serving::Bucket::open(work_store).await?;
    let (keeper, serving) = serving::Keeper::new(bucket, closed::object_key()?);
    in_background(keeper.keep());
    let policy = serving_edition::policy()?;
    let named = routes::Named {
        served: HeaderName::from_bytes(policy.header.as_bytes())?,
        coming: HeaderName::from_bytes(policy.next_header.as_bytes())?,
    };
    Ok(routes::router(serving, named))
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
    let store = settings.store();
    let mut app = editions::follow(state, store.clone())?;
    if let Some(store) = store {
        app = serving_routes(&store.settings).await?.fallback_service(app);
    }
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
