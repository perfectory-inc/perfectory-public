//! The search index follows `gold.search_name`: the names that moved since the index's last sync,
//! never the whole table again.
//!
//! The Dagster asset `search/name_index` runs it after each commit of the table, on an engine of its own
//! (`search_engine`) that starts from the lane's last snapshot. The index remembers the table's `version_seq` it last
//! applied (its document in the sync index); a run reads the keys appended after it, upserts their current rows by the
//! contract's rule and deletes the keys whose current row is gone. With no such document, or another scope, it builds the
//! index from the current rows. The settings are `config/search-index.contract.json`'s and the words said for the
//! regions (`search_said_names`), applied with every change. A run whose index then holds another count than the
//! table's current rows fails.
//!
//! Neither file takes the last one's place with fewer names, parcels or places than the acceptance gate of a table's
//! lost rows admits ([`beside_the_last`]).
//!
//! It leaves the data API's task two files in the work store, one of each per scope: the engine's snapshot, and the
//! service's `DuckDB` copy (`write_parcel_copy`) when the snapshots it is written from moved or a code change asks it
//! whole: written once here, not by every start of the task (`search_serving_init`).
//!
//! A run on a newer place registry than the edition's in service builds another edition (`edition_place`): a copy at a place
//! of its own and an index of its own, both beside those in service, which stand as they are until the switch. The one
//! snapshot holds the index of every edition still read, so a task has the next one's names before it is asked for them.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use foundation_outbox::object_storage::{
    names_index, names_snapshot, ServingFileKind, ServingFileStore, WorkStoreSettings, PARCEL_COPY,
};
use foundation_publisher_core::{acceptance_gates, code_change};
use foundation_publisher_silver::duckdb::Connection;
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead,
};
use foundation_shared_kernel::{pnu::sido_range, settings};
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};
use meilisearch_sdk::{
    client::{Client, SwapIndexes},
    indexes::Index,
    key::{Action, KeyBuilder},
    settings::Settings,
    task_info::TaskInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    edition_place::EditionPlace,
    gold_versions_support::{
        contract as table_contract, fewest_rows, max_row_loss_fraction_of, ROW_LOSS_GATE,
    },
    search_engine::OwnEngine,
    search_said_names::{said_names, Region, SaidNames},
};

/// The index's one declaration.
const INDEX_CONTRACT: &str = include_str!("../../../config/search-index.contract.json");
/// The engine image the data API's task runs (contract `data_api.engine_image`): the run builds the names on an engine
/// of its own of that release and leaves its snapshot in the work store.
pub const ENGINE_IMAGE_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_ENGINE_IMAGE";
/// The engine's key that may write documents and settings.
pub const KEY_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_API_KEY";
/// The 시도 the index holds, two digits each, comma-separated; unset: every 시도.
const SIDO_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_SIDO";
/// Where the run's `DuckDB` stage lives; unset: the system's temporary directory.
pub const WORK_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_WORK_DIR";
/// The work store the lane leaves the copy in (contract `collect.work_store.bucket`).
const COPY_STORE_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_STORE";
/// The work store's Region.
const COPY_REGION_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_REGION";
/// The prefix of the copies in it (contract `data_api.copy_prefix`), one `<scope>/` under it each.
const COPY_PREFIX_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_PREFIX";
/// How long one engine task may take before the run gives up.
const TASK_TIMEOUT: Duration = Duration::from_secs(600);

/// `config/search-index.contract.json`.
#[derive(Debug, Deserialize)]
pub struct IndexContract {
    table: String,
    pub index: String,
    next_index: String,
    sync_index: String,
    sync_document: String,
    primary_key: String,
    batch_documents: usize,
    pub search_only_uid: String,
    /// The indexes that key may ask: the names' of every edition.
    search_only_indexes: String,
    pub serving_files: ServingFiles,
    pub parcels: ParcelCopy,
    places: PlaceCopy,
    pub regions: RegionCopy,
    roads: RoadCopy,
    pub complexes: ComplexCopy,
    pub deals_by_year: DealYears,
    pub nearby: NearbyCopy,
    pub factory_points: FactoryPoints,
    pub settings: Settings,
}

/// The files the init container leaves for the domain-1 service.
#[derive(Debug, Deserialize)]
pub struct ServingFiles {
    pub search_key: String,
    pub said_names: String,
    pub edition: String,
    pub parcels: String,
    pub deals_by_year: String,
    pub nearby: String,
    pub factory_points: String,
}

/// Which registry rows the parcel copy holds, the table their points are read from, and its table.
#[derive(Debug, Deserialize)]
pub struct ParcelCopy {
    pub registry: String,
    unit: String,
    status: String,
    pub markers: String,
    table: String,
}

/// The registry tables the copy also holds for the place routes: every place's current row of the
/// scope and every version the registry appended (its code history), and every parcel code's place
/// as the one PNU-to-place rule gives it over the bridge (`place_id_join::place_ids_sql`), with the
/// other codes of the 동 those codes are of (`place_door::other_codes_sql`).
#[derive(Debug, Deserialize)]
struct PlaceCopy {
    current_table: String,
    versions_table: String,
    bridge: String,
    codes_table: String,
    other_codes_table: String,
}

/// The regions the copy holds: the index table's region names nationwide, less the
/// codes the code-current read model (SSOT item 1) says moved, and those moves.
#[derive(Debug, Deserialize)]
pub struct RegionCopy {
    kind: String,
    pub codes: String,
    pub current_status: String,
    table: String,
    moves_table: String,
}

/// The building numbers of the roads the index names: the road address table they are read from,
/// and the copy's table.
#[derive(Debug, Deserialize)]
struct RoadCopy {
    addresses: String,
    table: String,
}

/// The complexes' boundary table, the tables that say where each is (its address, the names of the 법정동, the factories
/// registered in it), and the copy's tables of its edges and of its 법정동.
#[derive(Debug, Deserialize)]
pub struct ComplexCopy {
    pub shapes: String,
    profiles: String,
    dongs: String,
    factories: String,
    table: String,
    regions_table: String,
}

/// The real transaction table and the data set of each kind of deal the files hold, the kind its files' table's name too
/// (`deals_sync`).
#[derive(Debug, Deserialize)]
pub struct DealYears {
    pub source: String,
    pub kinds: std::collections::BTreeMap<String, String>,
    /// The table of the parts that hold the deals the map shows on their parcels (`deals_sync::mapped`).
    pub mapped: String,
    pub placed: PlacedDeals,
}

/// The part of the deals' files that holds the deals on parcels inside a complex, its table's name too, and what it is
/// read from (`deals_sync::placed`).
#[derive(Debug, Deserialize)]
pub struct PlacedDeals {
    pub table: String,
    pub documents: String,
    pub zonings: String,
    pub official_zone_codes: Vec<String>,
}

/// The tables of the facilities' file (`nearby_facilities_sync`).
#[derive(Debug, Deserialize)]
pub struct NearbyCopy {
    pub facilities: String,
    pub stores: String,
    pub highway_access_points: String,
}

/// The tables the factory points are written from and those of their file (`factory_points_sync`).
#[derive(Debug, Deserialize)]
pub struct FactoryPoints {
    pub factories: String,
    pub parcels: String,
    pub points_table: String,
    pub regions_table: String,
}

/// The snapshots the copy is written from: the registry's, the bridge's, the code-current table's,
/// the road addresses', the parcels' marker points', the complexes' boundaries', their addresses', the 법정동 names' and
/// the registered factories' (0 in a record from before the copy held them).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CopyHeads {
    registry: i64,
    bridge: i64,
    codes: i64,
    addresses: i64,
    #[serde(default)]
    markers: i64,
    #[serde(default)]
    complexes: i64,
    #[serde(default)]
    profiles: i64,
    #[serde(default)]
    dongs: i64,
    #[serde(default)]
    factories: i64,
    /// [`COPY_RULE`] when it was written.
    #[serde(default)]
    rule: i64,
}

/// One more whenever the copy says something else of the same snapshots, so the next run writes it again.
/// 1: a complex's 법정동 are those of its boundary.
const COPY_RULE: i64 = 1;

impl CopyHeads {
    /// The head of `table`, one the copy is written from.
    fn of(self, contract: &IndexContract, table: &str) -> anyhow::Result<i64> {
        let (places, complexes) = (&contract.places, &contract.complexes);
        [
            (&contract.parcels.registry, self.registry),
            (&places.bridge, self.bridge),
            (&contract.regions.codes, self.codes),
            (&contract.roads.addresses, self.addresses),
            (&contract.parcels.markers, self.markers),
            (&complexes.shapes, self.complexes),
            (&complexes.profiles, self.profiles),
            (&complexes.dongs, self.dongs),
            (&complexes.factories, self.factories),
        ]
        .into_iter()
        .find_map(|(name, head)| (name == table).then_some(head))
        .with_context(|| format!("{table} is not pinned"))
    }

    /// Whether a copy written from `held` is not of these. The names' table takes the whole nation again every day it is
    /// read: a 법정동 that moved moves the code-current table too, and that one asks the copy.
    fn moved_from(self, held: Self) -> bool {
        self != Self {
            dongs: self.dongs,
            ..held
        }
    }
}

/// What the copy's record says about it: the parcel codes and the places it holds (no place count in a record written
/// before the lane counted them) and the snapshots it was written from.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct CopyAbout {
    pub parcels: usize,
    #[serde(default)]
    places: Option<usize>,
    heads: CopyHeads,
}

/// The rows of a copy just written: its parcel codes and its places.
#[derive(Clone, Copy, Debug)]
pub struct CopyRows {
    parcels: usize,
    places: usize,
}

/// What the names' snapshot says about itself: the table's commit the index the run filled holds, how many names, and the
/// words said for the regions as its engine holds them (none in a record written before the lane said them).
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NamesAbout {
    version_seq: i64,
    snapshot_id: i64,
    pub names: usize,
    #[serde(default)]
    said: SaidNames,
    /// Those words of each index of names it holds, by the index (none in a record of the days it held one).
    #[serde(default)]
    indexes: BTreeMap<String, SaidNames>,
}

impl NamesAbout {
    /// The words said for the regions in each index the snapshot holds, `index` being the one of no edition.
    pub fn said_by_index(self, index: &str) -> BTreeMap<String, SaidNames> {
        if self.indexes.is_empty() {
            return BTreeMap::from([(index.to_owned(), self.said)]);
        }
        self.indexes
    }
}

/// Where the lane leaves the `kind` of file of its scope.
///
/// # Errors
/// A setting is missing or blank, or the work store cannot be reached.
pub async fn serving_store<T: serde::de::DeserializeOwned + Serialize + Send + Sync>(
    scope: &[String],
    kind: ServingFileKind,
) -> anyhow::Result<ServingFileStore<T>> {
    let settings = WorkStoreSettings {
        bucket: settings::required(COPY_STORE_ENV)?,
        region: settings::required(COPY_REGION_ENV)?,
    };
    let root = settings::required(COPY_PREFIX_ENV)?;
    Ok(ServingFileStore::open(&settings, &root, scope, kind).await?)
}

/// The snapshot of `table` the copy is written from.
pub async fn copy_pin(
    catalog: &lakehouse_infrastructure::IcebergRestCatalog,
    table: &str,
    what: &str,
) -> anyhow::Result<i64> {
    catalog
        .load_input_pin(foundation_publisher_core::lakehouse_catalog::contract_table(table)?)
        .await?
        .with_context(|| format!("{table} does not exist"))?
        .with_context(|| format!("{table} holds no rows to copy {what} from"))
}

/// What the sync index remembers: the table's commit the index holds, over which 시도.
#[derive(Debug, Deserialize, Serialize)]
pub struct SyncState {
    id: String,
    version_seq: i64,
    snapshot_id: i64,
    scope: Vec<String>,
}

/// A name as the index holds it.
#[derive(Debug, Serialize)]
struct NameDocument {
    id: String,
    name_id: String,
    kind: String,
    name: String,
    display_name: String,
    aliases: Vec<String>,
    chosung: String,
    sido: Option<String>,
    sigungu: Option<String>,
    legal_dong_code: Option<String>,
    place_id: Option<String>,
    complex_id: Option<String>,
    #[serde(rename = "_geo", skip_serializing_if = "Option::is_none")]
    geo: Option<Geo>,
    /// The register's words of a factory without a parcel.
    register: Option<Value>,
}

/// A point as the engine's geosearch reads it.
#[derive(Debug, Serialize)]
struct Geo {
    lat: f64,
    lng: f64,
}

/// The index's id of `name_id`: the engine takes only letters, digits, `-` and `_` in an id, and
/// a name id holds a kind, a colon and a source's key.
fn document_id(name_id: &str) -> String {
    Sha256::digest(name_id.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The 시도 of `SIDO_ENV`, sorted; empty for every 시도.
fn scope_from(value: Option<&str>) -> anyhow::Result<Vec<String>> {
    let mut scope: Vec<String> = value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|sido| !sido.is_empty())
        .map(str::to_owned)
        .collect();
    for sido in &scope {
        ensure!(
            sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()),
            "{SIDO_ENV}: {sido:?} is not a 시도 (two digits)"
        );
    }
    scope.sort();
    scope.dedup();
    Ok(scope)
}

/// The names of `scope` as a key filter: a filter keeps whole keys, never some versions of a key.
fn scope_filter(scope: &[String]) -> String {
    if scope.is_empty() {
        return "TRUE".to_owned();
    }
    let listed = scope
        .iter()
        .map(|sido| format!("'{sido}'"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("name_id IN (SELECT name_id FROM search_versions WHERE sido IN ({listed}))")
}

/// The current rows among the keys `filter` keeps, by the table's contract.
fn current_rows(
    connection: &Connection,
    table: &str,
    filter: &str,
) -> anyhow::Result<Vec<NameDocument>> {
    let mut statement = connection.prepare(&current_sql(
        table,
        "name_id, kind, name, display_name, aliases_json, chosung, sido, sigungu, \
         legal_dong_code, place_id, complex_id, lon, lat, register_json",
        filter,
    )?)?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<String>>(7)?,
            row.get::<_, Option<String>>(8)?,
            row.get::<_, Option<String>>(9)?,
            row.get::<_, Option<String>>(10)?,
            row.get::<_, Option<f64>>(11)?,
            row.get::<_, Option<f64>>(12)?,
            row.get::<_, Option<String>>(13)?,
        ))
    })?;
    let mut documents = Vec::new();
    for row in rows {
        let (
            name_id,
            kind,
            name,
            display_name,
            aliases,
            chosung,
            sido,
            sigungu,
            dong,
            place,
            complex,
            lon,
            lat,
            register,
        ) = row?;
        let aliases: Vec<String> = serde_json::from_str(&aliases)
            .with_context(|| format!("{name_id}: aliases_json is not a list of words"))?;
        documents.push(NameDocument {
            id: document_id(&name_id),
            geo: lat.zip(lon).map(|(lat, lng)| Geo { lat, lng }),
            name_id,
            kind,
            name,
            display_name,
            aliases,
            chosung,
            sido,
            sigungu,
            legal_dong_code: dong,
            place_id: place,
            complex_id: complex,
            register: register
                .map(|register| serde_json::from_str(&register))
                .transpose()?,
        });
    }
    Ok(documents)
}

/// `columns` of the current rows `filter` keeps of `search_versions`, the versions of `table`.
fn current_sql(table: &str, columns: &str, filter: &str) -> anyhow::Result<String> {
    Ok(table_contract(table)?
        .current_rows_sql_template()
        .with_context(|| format!("{table} keeps no versions per key"))?
        .replace(CURRENT_ROWS_COLUMNS, columns)
        .replace(CURRENT_ROWS_SOURCE, "search_versions")
        .replace(CURRENT_ROWS_FILTER, filter))
}

/// The keys `filter` keeps that have no current row: their newest version is a removal marker.
fn removed_keys(
    connection: &Connection,
    filter: &str,
    kept: &BTreeSet<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut statement = connection.prepare(&format!(
        "SELECT DISTINCT name_id FROM search_versions WHERE {filter}"
    ))?;
    let keys = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(keys
        .into_iter()
        .filter(|key| !kept.contains(key.as_str()))
        .map(|key| document_id(&key))
        .collect())
}

/// Ranks the registry read into `copy_registry` into its current parcel codes (`copy_parcel_codes`) and every place's
/// current row (`copy_place_current`), one of its scopes at a time: a 시도's, and the 읍면동 places' `national`.
fn rank_registry(connection: &Connection, copy: &ParcelCopy) -> anyhow::Result<()> {
    let template = table_contract(&copy.registry)?
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", copy.registry))?;
    let current = |filter: &str| {
        template
            .replace(CURRENT_ROWS_COLUMNS, "current_code, place_id, status")
            .replace(CURRENT_ROWS_SOURCE, "copy_registry")
            .replace(
                CURRENT_ROWS_FILTER,
                &format!("unit = '{}' AND {filter}", copy.unit),
            )
    };
    let place_current = |filter: &str| {
        template
            .replace(
                CURRENT_ROWS_COLUMNS,
                "unit, scope, place_id, status, current_code, redirect_to, now_at, version_seq",
            )
            .replace(CURRENT_ROWS_SOURCE, "copy_registry")
            .replace(CURRENT_ROWS_FILTER, filter)
    };
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE copy_parcel_codes AS \
           SELECT current_code AS pnu, place_id FROM ({codes}) WHERE FALSE; \
         CREATE OR REPLACE TABLE copy_place_current AS \
           SELECT unit, scope, place_id, status, current_code, redirect_to, now_at, version_seq \
           FROM ({places}) WHERE FALSE;",
        codes = current("FALSE"),
        places = place_current("FALSE"),
    ))?;
    let parts = connection
        .prepare("SELECT DISTINCT scope FROM copy_registry WHERE scope IS NOT NULL ORDER BY scope")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for part in parts {
        let filter = format!("scope = '{}'", part.replace('\'', "''"));
        connection.execute_batch(&format!(
            "INSERT INTO copy_parcel_codes SELECT current_code AS pnu, place_id FROM ({codes}) \
               WHERE status = '{status}' AND current_code IS NOT NULL; \
             INSERT INTO copy_place_current \
               SELECT unit, scope, place_id, status, current_code, redirect_to, now_at, version_seq \
               FROM ({places});",
            codes = current(&filter),
            places = place_current(&filter),
            status = copy.status,
        ))?;
    }
    Ok(())
}

/// Writes the domain-1 service's copy into a fresh `DuckDB` file at `path` (written aside and
/// renamed, so the service never opens half a file), each table read through the reference `source` gives:
/// of the registry at `scope`, the
/// current parcel codes sorted by code, every place's current row and every version; of the
/// index table's names already read (`search_versions`), the regions in force nationwide less the
/// codes the code-current table says moved, and those moves; of the road addresses
/// at `scope`, every building number of a road with the served parcel it stands on; and
/// nationwide the edges of the complexes' boundaries and the 법정동 the complexes are in.
/// Every current row is the table contract's rule.
fn write_parcel_copy(
    connection: &Connection,
    contract: &IndexContract,
    source: &dyn Fn(&str) -> anyhow::Result<String>,
    scope: &[String],
    path: &Path,
) -> anyhow::Result<CopyRows> {
    let copy = &contract.parcels;
    let scoped = if scope.is_empty() {
        String::new()
    } else {
        format!(
            " AND scope IN ({})",
            scope
                .iter()
                .map(|sido| format!("'{sido}'"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    // The registry read once into the work database; its current rows are ranked one scope at a time
    // (the rule's window over the nation at once is the statement duckdb_parquet_stage forbids).
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE copy_registry AS SELECT * FROM {registry} WHERE TRUE{scoped};",
        registry = with_contract_columns(
            connection,
            table_contract(&copy.registry)?,
            &source(&copy.registry)?
        )?,
    ))?;
    rank_registry(connection, copy)?;
    let regions = &contract.regions;
    let codes = source(&regions.codes)?;
    let names = table_contract(&contract.table)?
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", contract.table))?
        .replace(
            CURRENT_ROWS_COLUMNS,
            "legal_dong_code, name, display_name, lat, lon",
        )
        .replace(CURRENT_ROWS_SOURCE, "search_versions")
        .replace(CURRENT_ROWS_FILTER, &format!("kind = '{}'", regions.kind));
    let parts = code_parts(connection, "copy_parcel_codes", "pnu", PLACE_PART_DIGITS)?;
    road_addresses(
        connection,
        &contract.roads.addresses,
        &source(&contract.roads.addresses)?,
        &parts,
    )?;
    let aside = path.with_extension("next");
    let _ = std::fs::remove_file(&aside);
    let aside_sql = aside.to_string_lossy().replace('\'', "''");
    // Smaller row groups than DuckDB's 122,880: a search reads the few rows of one prefix, and the whole group they are in.
    connection.execute_batch(&format!(
        "ATTACH '{aside_sql}' AS parcel_copy (ROW_GROUP_SIZE 16384);"
    ))?;
    write_parcels(
        connection,
        &format!("parcel_copy.{}", copy.table),
        &copy.markers,
        &source(&copy.markers)?,
        &codes,
        &parts,
    )?;
    parcels_have_points(connection, &format!("parcel_copy.{}", copy.table))?;
    connection.execute_batch(&format!(
        "CREATE TABLE parcel_copy.{place_current_table} AS \
           SELECT * FROM copy_place_current ORDER BY place_id; \
         CREATE TABLE parcel_copy.{versions_table} AS \
           SELECT unit, scope, place_id, version_seq, status, current_code, redirect_to, release_id, \
                  strftime(published_at_utc, '%Y-%m-%dT%H:%M:%SZ') AS published_at, \
                  coalesce(row_state = 'removed', false) AS removed \
           FROM copy_registry ORDER BY place_id, version_seq; \
         DROP TABLE copy_registry; DROP TABLE copy_place_current; DROP TABLE copy_parcel_codes;",
        place_current_table = contract.places.current_table,
        versions_table = contract.places.versions_table,
    ))?;
    // Read once the registry's own tables are written and gone: the two are the run's largest.
    hold_bridge(
        connection,
        &contract.places,
        &source(&contract.places.bridge)?,
    )?;
    // Every 시도, whatever the search serves: a listing anywhere asks its PNU's place (coordinator 2026-12-21).
    write_place_of_code(
        connection,
        &format!("parcel_copy.{}", contract.places.codes_table),
        PLACE_PART_DIGITS,
    )?;
    connection.execute_batch(&format!(
        "DROP TABLE {}; CREATE TABLE parcel_copy.{} AS {} ORDER BY code, held;",
        contract.places.bridge.replace('.', "_"),
        contract.places.other_codes_table,
        foundation_publisher_silver::place_door::other_codes_sql(
            &codes,
            &format!("parcel_copy.{}", contract.places.codes_table)
        )
    ))?;
    write_roads(
        connection,
        &format!("parcel_copy.{}", contract.roads.table),
        &format!("parcel_copy.{}", copy.table),
        &parts,
    )?;
    complexes::write(
        connection,
        &contract.complexes,
        source,
        &format!("SELECT code, current_code FROM {codes}"),
        [
            &format!("parcel_copy.{}", copy.table),
            &format!(
                "SELECT DISTINCT road_name, main_no, left(pnu, 10) AS code FROM parcel_copy.{}",
                contract.roads.table
            ),
        ],
        "parcel_copy",
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE serving_region_moves AS \
           SELECT code, current_code, status FROM {codes} \
           WHERE status <> '{in_force}' OR current_code IS DISTINCT FROM code; \
         CREATE TABLE parcel_copy.{moves_table} AS \
           SELECT * FROM serving_region_moves ORDER BY code; \
         CREATE TABLE parcel_copy.{regions_table} AS \
           SELECT n.legal_dong_code AS code, n.name, n.display_name AS full_name, n.lat, n.lon \
           FROM ({names}) n \
           WHERE n.legal_dong_code IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM serving_region_moves m WHERE m.code = n.legal_dong_code) \
           ORDER BY code;",
        in_force = regions.current_status,
        moves_table = regions.moves_table,
        regions_table = regions.table,
    ))?;
    connection.execute_batch("DETACH parcel_copy;")?;
    let (parcels, places): (i64, i64) = {
        let check = Connection::open(&aside)?;
        check.query_row(
            &format!(
                "SELECT (SELECT count(*) FROM {}), (SELECT count(*) FROM {})",
                copy.table, contract.places.current_table
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?
    };
    std::fs::rename(&aside, path)
        .with_context(|| format!("failed to move the parcel copy to {}", path.display()))?;
    Ok(CopyRows {
        parcels: usize::try_from(parcels)?,
        places: usize::try_from(places)?,
    })
}

/// `target`: the current parcel codes (`copy_parcel_codes`) in code order, each with the point its current row of the
/// table `markers` (read from `source`) gives, none when it has none; one 시도 (`parts`) at a time. A marker stands under
/// the number its parcel had when the markers were last built, so a number whose 법정동 `codes` says moved is read by the
/// code in force: without it no parcel of a renumbered 시도 had a point.
fn write_parcels(
    connection: &Connection,
    target: &str,
    markers: &str,
    source: &str,
    codes: &str,
    parts: &[String],
) -> anyhow::Result<()> {
    let points = table_contract(markers)?
        .current_rows_sql_template()
        .with_context(|| format!("{markers} keeps no versions per key"))?
        .replace(CURRENT_ROWS_COLUMNS, "pnu, marker_lat, marker_lon")
        .replace(CURRENT_ROWS_SOURCE, source);
    connection.execute_batch(&format!(
        "CREATE TABLE {target} (pnu VARCHAR, place_id VARCHAR, lat DOUBLE, lon DOUBLE); \
         CREATE OR REPLACE TEMP TABLE marker_moves AS \
           SELECT code, current_code FROM {codes} WHERE current_code <> code;"
    ))?;
    for part in parts {
        // A 시도's range skips the table's other files by their bounds.
        let mut from = vec![part.clone()];
        from.extend(
            connection
                .prepare(
                    "SELECT DISTINCT left(code, 2) FROM marker_moves \
                     WHERE starts_with(current_code, ?) AND NOT starts_with(code, ?) ORDER BY ALL",
                )?
                .query_map([part, part], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?,
        );
        let of_part = from
            .iter()
            .map(|sido| sido_range("pnu", sido).unwrap_or_else(|| in_part("pnu", sido)))
            .collect::<Vec<_>>()
            .join(" OR ");
        // Six decimals, a tenth of a metre: whole doubles take twice the room in the copy every task downloads.
        connection.execute_batch(&format!(
            "INSERT INTO {target} \
               SELECT c.pnu, c.place_id, round(m.at.marker_lat, 6), round(m.at.marker_lon, 6) \
               FROM copy_parcel_codes c LEFT JOIN ( \
                 SELECT coalesce(v.current_code || substr(p.pnu, 11), p.pnu) AS pnu, \
                   arg_min({{'marker_lat': marker_lat, 'marker_lon': marker_lon}}, v.code IS NOT NULL) AS at \
                 FROM ({points}) p LEFT JOIN marker_moves v ON v.code = left(p.pnu, 10) GROUP BY 1) m \
               ON m.pnu = c.pnu \
               WHERE {held} ORDER BY c.pnu;",
            points = points.replace(CURRENT_ROWS_FILTER, &format!("({of_part})")),
            held = in_part("c.pnu", part),
        ))?;
    }
    Ok(())
}

/// Refuses the copy's parcels `table` when more of a 시도's have no point than the gate [`POINT_GATE`] admits.
fn parcels_have_points(connection: &Connection, table: &str) -> anyhow::Result<()> {
    let bound = acceptance_gates::threshold(POINT_GATE, "parcels_without_a_point")?;
    let refused = connection
        .prepare(&format!(
            "SELECT left(pnu, {PLACE_PART_DIGITS}), count(*) FILTER (lat IS NULL), \
               count(*) FILTER (lat IS NULL) / count(*) FROM {table} GROUP BY 1 ORDER BY 1"
        ))?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, f64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|(_, _, share)| !bound.admits(*share))
        .map(|(sido, missing, share)| format!("{missing} parcels of 시도 {sido} ({share:.4})"))
        .collect::<Vec<_>>();
    ensure!(
        refused.is_empty(),
        "no point is held for {} (the acceptance gate {POINT_GATE} admits a share {bound}): the last copy serves; build \
         the markers again first (gold_parcel_marker_versions_build), a parcel newer than their last build has none",
        refused.join(", ")
    );
    Ok(())
}

/// The bridge read from `source` under the name `place_id_join::place_ids_sql` reads it by
/// (`Source::Local`: `namespace.table` as `namespace_table`).
fn hold_bridge(connection: &Connection, places: &PlaceCopy, source: &str) -> anyhow::Result<()> {
    ensure!(
        places.bridge == foundation_publisher_silver::place_id_join::BRIDGE_SOURCE.as_str(),
        "the copy's bridge {} is not the rule's {}",
        places.bridge,
        foundation_publisher_silver::place_id_join::BRIDGE_SOURCE.as_str()
    );
    // A table, not a view: the place rule reads it once per part (`write_place_of_code`), not the lakehouse each time.
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {local} AS SELECT * FROM {source};",
        local = places.bridge.replace('.', "_"),
    ))?;
    Ok(())
}

/// Digits of a code that make one part of `place_of_code`: a 시도. The rule's window over the
/// nation's codes at once ran out of 15.2 GiB (runs 5ec36462, 93f71378, 2026-12-22); a statement
/// of several blocking operators runs over one part (`duckdb_parquet_stage::open_engine`).
const PLACE_PART_DIGITS: usize = 2;
/// The acceptance gate the copy's parcels are held to: the share of a 시도's that have no point.
const POINT_GATE: &str = "search_parcel_point";

/// The first `digits` of every `column` of `source`, in order: the parts a nation is built in. Whatever the codes are:
/// a run does not stop at one it did not expect.
fn code_parts(
    connection: &Connection,
    source: &str,
    column: &str,
    digits: usize,
) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare(&format!(
            "SELECT DISTINCT substr({column}, 1, {digits}) AS part FROM {source} \
             WHERE {column} IS NOT NULL ORDER BY part"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

/// The rows of one part ([`code_parts`]), as a predicate.
fn in_part(column: &str, part: &str) -> String {
    format!("starts_with({column}, '{}')", part.replace('\'', "''"))
}

/// `target`: every parcel code of every 시도 with its place by the one PNU-to-place rule
/// (`place_id_join::place_ids_sql`), built one part (`part_digits` of the code) at a time in code
/// order. The lanes join with the same text, so the lookup and a lane never name two places for
/// one PNU; a place's unit still reads every part's lines (the rule's own `births`).
fn write_place_of_code(
    connection: &Connection,
    target: &str,
    part_digits: usize,
) -> anyhow::Result<()> {
    let bridge = foundation_publisher_silver::place_id_join::BRIDGE_SOURCE
        .as_str()
        .replace('.', "_");
    let parts = code_parts(
        connection,
        &format!("(SELECT code FROM {bridge} WHERE unit = 'parcel')"),
        "code",
        part_digits,
    )?;
    connection.execute_batch(&format!(
        "CREATE TABLE {target} (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR, \
           place_code_until VARCHAR);"
    ))?;
    for part in parts {
        let rule = foundation_publisher_silver::place_id_join::place_ids_sql(
            connection,
            &foundation_publisher_silver::input_source::Source::Local,
            &in_part("code", &part),
        )?;
        connection.execute_batch(&format!(
            "INSERT INTO {target} SELECT pnu, place_id, place_unit, place_code_until \
             FROM ({rule}) ORDER BY pnu;"
        ))?;
    }
    Ok(())
}

/// Leaves `serving_road_addresses`, the current rows of `addresses` (read from `source`) on the served parcels' codes (`parts`,
/// one at a time: the rule is a window).
fn road_addresses(
    connection: &Connection,
    addresses: &str,
    source: &str,
    parts: &[String],
) -> anyhow::Result<()> {
    let template = table_contract(addresses)?
        .current_rows_sql_template()
        .with_context(|| format!("{addresses} keeps no versions per key"))?
        .replace(
            CURRENT_ROWS_COLUMNS,
            "pnu, sigungu_code, road_name, building_main_no, building_sub_no, underground",
        )
        .replace(CURRENT_ROWS_SOURCE, source);
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE serving_road_addresses AS {none};",
        none = template.replace(CURRENT_ROWS_FILTER, "FALSE"),
    ))?;
    for part in parts {
        connection.execute_batch(&format!(
            "INSERT INTO serving_road_addresses {};",
            template.replace(CURRENT_ROWS_FILTER, &in_part("pnu", part))
        ))?;
    }
    Ok(())
}

/// `target`: every building number of a road in `serving_road_addresses` with the parcel of `parcels` it stands on,
/// one of `parts` of the parcel codes at a time, then in the order of the roads' names: a road typed with no region is
/// found without reading the nation's (2026-12-24: by 시군구 it was, on half a CPU the searches beside it share).
fn write_roads(
    connection: &Connection,
    target: &str,
    parcels: &str,
    parts: &[String],
) -> anyhow::Result<()> {
    let rows = |filter: &str| {
        format!(
            "SELECT DISTINCT r.sigungu_code AS sigungu, r.road_name, r.building_main_no AS main_no, \
               r.building_sub_no AS sub_no, r.underground, r.pnu, c.place_id \
             FROM serving_road_addresses r JOIN {parcels} c ON c.pnu = r.pnu \
             WHERE r.road_name <> '' AND {filter}"
        )
    };
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE road_parts AS {};",
        rows("FALSE")
    ))?;
    for part in parts {
        connection.execute_batch(&format!(
            "INSERT INTO road_parts {};",
            rows(&format!(
                "{} AND {}",
                in_part("r.pnu", part),
                in_part("c.pnu", part)
            ))
        ))?;
    }
    connection.execute_batch(&format!(
        "CREATE TABLE {target} AS SELECT * FROM road_parts \
         ORDER BY road_name, sigungu, main_no, sub_no, underground, pnu; \
         DROP TABLE road_parts;"
    ))?;
    Ok(())
}

/// The engine's search-only key over the names' indexes: made once with the contract's uid, found after.
pub async fn search_key(client: &Client, contract: &IndexContract) -> anyhow::Result<String> {
    if let Ok(key) = client.get_key(&contract.search_only_uid).await {
        if key.indexes == [contract.search_only_indexes.as_str()] {
            return Ok(key.key);
        }
        // The indexes of a key cannot be changed; the one made next with its uid is the same to who holds it.
        client.delete_key(&key).await?;
    }
    let mut builder = KeyBuilder::new();
    builder
        .with_action(Action::Search)
        .with_index(&contract.search_only_indexes)
        .with_name("domain-1 search");
    builder.uid = Some(contract.search_only_uid.clone());
    Ok(client
        .create_key(builder)
        .await
        .context("the search engine refused the search-only key")?
        .key)
}

/// Waits for an engine task and refuses one that failed.
pub async fn finished(client: &Client, task: TaskInfo, what: &str) -> anyhow::Result<()> {
    let task = task
        .wait_for_completion(client, None, Some(TASK_TIMEOUT))
        .await
        .with_context(|| format!("the search engine did not finish {what}"))?;
    if task.is_failure() {
        bail!(
            "the search engine refused {what}: {:?}",
            task.unwrap_failure()
        );
    }
    Ok(())
}

/// Adds `documents` to `index` in the contract's batches, all sent before the first is waited for: the engine indexes
/// what waits in its queue together (60,000 names, 2026-12-22: 9.9 s against 28.1 s waiting for each, its peak memory
/// 475 MB against 314 MB). A batch it refuses fails the run, whichever it is.
async fn add(
    client: &Client,
    index: &Index,
    documents: &[NameDocument],
    contract: &IndexContract,
) -> anyhow::Result<()> {
    let mut sent = Vec::new();
    for batch in documents.chunks(contract.batch_documents.max(1)) {
        sent.push(
            index
                .add_or_replace(batch, Some(&contract.primary_key))
                .await
                .context("the search engine refused a batch of names")?,
        );
    }
    for task in sent {
        finished(client, task, "a batch of names").await?;
    }
    Ok(())
}

/// The sync index's record, if the index has one.
async fn state(client: &Client, contract: &IndexContract) -> Option<SyncState> {
    client
        .index(&contract.sync_index)
        .get_document::<SyncState>(&contract.sync_document)
        .await
        .ok()
}

/// Deletes the names' indexes `kept` does not list, each with its sync record, and returns the words said for the regions
/// in each that stays.
async fn keep_indexes(
    client: &Client,
    contract: &IndexContract,
    kept: &[String],
) -> anyhow::Result<BTreeMap<String, SaidNames>> {
    let records = client.index(&contract.sync_index);
    let mut said = BTreeMap::new();
    for index in client.list_all_indexes().await?.results {
        let uid = index.uid.clone();
        if uid == contract.sync_index {
            continue;
        }
        if kept.contains(&uid) {
            said.insert(uid, index.get_synonyms().await?.into_iter().collect());
            continue;
        }
        let task = records.delete_document(&uid).await?;
        finished(client, task, "the record of an edition's names").await?;
        finished(client, index.delete().await?, "an edition's names").await?;
    }
    Ok(said)
}

/// What a run does to the index, read from the table before the engine is touched.
enum Plan {
    /// The index holds the table's newest version: nothing to write.
    Unchanged,
    /// The names appended since the index's record: their current rows and the removed keys.
    Delta {
        current: Vec<NameDocument>,
        gone: Vec<String>,
    },
    /// No record, or another scope: every current row, into the next index.
    Rebuild { current: Vec<NameDocument> },
}

/// What a run read of the table at its head.
struct Reading {
    /// The newest `version_seq`.
    version_seq: i64,
    /// The plan against what the index holds.
    plan: Plan,
    /// How many current names the scope has.
    names: usize,
    /// The words said for the regions, of the whole nation.
    said: SaidNames,
    /// The rows of the copy, when one was written.
    copied: Option<CopyRows>,
}

/// The words said for the 시도 and 시군구 `search_versions` holds.
fn said_regions(connection: &Connection, contract: &IndexContract) -> anyhow::Result<SaidNames> {
    let regions = current_rows(
        connection,
        &contract.table,
        &format!(
            "name_id IN (SELECT name_id FROM search_versions \
             WHERE kind = '{}' AND ends_with(legal_dong_code, '00000'))",
            contract.regions.kind
        ),
    )?;
    Ok(said_names(regions.iter().map(|region| {
        Region {
            name: &region.name,
            former: region.aliases.clone(),
            // Nothing stands above a 시도 (세종 has a 시군구's code).
            sido: region.name == region.display_name,
        }
    })))
}

/// The contract's settings with the words `said` as the engine's synonyms.
pub fn settings_saying(contract: &IndexContract, said: SaidNames) -> Settings {
    contract
        .settings
        .clone()
        .with_synonyms(said.into_iter().collect())
}

/// Reads the table at `head`, and plans against `held`.
fn plan(
    contract: &IndexContract,
    head: i64,
    scope: &[String],
    held: Option<&SyncState>,
    work: &Path,
    parcel_copy: Option<(&Path, CopyHeads)>,
) -> anyhow::Result<Reading> {
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let connection = duck.connection();
    let pinned = table_at(
        &contract.table,
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(connection, table_contract(&contract.table)?, &pinned)?;
    // The table is a few hundred thousand rows: read once.
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE search_versions AS SELECT * FROM {source};"
    ))?;
    let head_seq: i64 = connection.query_row(
        "SELECT coalesce(max(version_seq), 0) FROM search_versions",
        [],
        |row| row.get(0),
    )?;
    let in_scope = scope_filter(scope);
    let expected: i64 = connection.query_row(
        &format!(
            "SELECT count(*) FROM ({})",
            current_sql(&contract.table, "name_id", &in_scope)?
        ),
        [],
        |row| row.get(0),
    )?;
    let expected = usize::try_from(expected)?;
    let held = held.filter(|held| held.scope == scope && held.version_seq <= head_seq);
    let plan = match held {
        Some(held) if held.version_seq == head_seq => Plan::Unchanged,
        Some(held) => {
            let touched = format!(
                "{in_scope} AND name_id IN (SELECT name_id FROM search_versions WHERE version_seq > {})",
                held.version_seq
            );
            let current = current_rows(connection, &contract.table, &touched)?;
            let kept: BTreeSet<&str> = current
                .iter()
                .map(|document| document.name_id.as_str())
                .collect();
            let gone = removed_keys(connection, &touched, &kept)?;
            Plan::Delta { current, gone }
        }
        None => Plan::Rebuild {
            current: current_rows(connection, &contract.table, &in_scope)?,
        },
    };
    let said = said_regions(connection, contract)?;
    let copied = parcel_copy
        .map(|(path, heads)| {
            let pinned = |table: &str| -> anyhow::Result<String> {
                let head = heads.of(contract, table)?;
                let at = table_at(table, lakehouse_infrastructure::SnapshotPin::head(head))?;
                with_contract_columns(connection, table_contract(table)?, &at)
            };
            write_parcel_copy(connection, contract, &pinned, scope, path)
        })
        .transpose()?;
    Ok(Reading {
        version_seq: head_seq,
        plan,
        names: expected,
        said,
        copied,
    })
}

/// Builds the next index from `current` and swaps it in: the served index is never empty.
async fn rebuild(
    client: &Client,
    contract: &IndexContract,
    settings: &Settings,
    current: &[NameDocument],
) -> anyhow::Result<()> {
    if let Ok(stale) = client.get_index(&contract.next_index).await {
        finished(client, stale.delete().await?, "the stale next index").await?;
    }
    let task = client
        .create_index(&contract.next_index, Some(&contract.primary_key))
        .await?;
    finished(client, task, "the next index").await?;
    let next = client.index(&contract.next_index);
    finished(client, next.set_settings(settings).await?, "the settings").await?;
    add(client, &next, current, contract).await?;
    if client.get_index(&contract.index).await.is_err() {
        let task = client
            .create_index(&contract.index, Some(&contract.primary_key))
            .await?;
        finished(client, task, "the index").await?;
    }
    let task = client
        .swap_indexes([&SwapIndexes {
            indexes: (contract.index.clone(), contract.next_index.clone()),
            rename: None,
        }])
        .await?;
    finished(client, task, "the swap").await?;
    finished(client, next.delete().await?, "the old index").await
}

/// What [`fill`] left in an index.
#[derive(Clone, Copy, Debug)]
pub struct Filled {
    /// `unchanged`, `changed` or `rebuilt`.
    pub mode: &'static str,
    /// The names written.
    pub upserted: usize,
    /// The names removed.
    pub deleted: usize,
    /// The names the index holds.
    pub names: usize,
    /// The table's newest `version_seq`, which the index now holds.
    pub version_seq: i64,
}

/// The table's snapshot a run reads, or `None` when it holds no row yet.
///
/// # Errors
/// The table does not exist or the catalog does not answer.
pub async fn table_head(
    catalog: &lakehouse_infrastructure::IcebergRestCatalog,
    contract: &IndexContract,
) -> anyhow::Result<Option<i64>> {
    catalog
        .load_input_pin(
            foundation_publisher_core::lakehouse_catalog::contract_table(&contract.table)?,
        )
        .await?
        .with_context(|| format!("{} does not exist", contract.table))
}

/// Brings the engine's index of `scope` from `held` to the table at `head`, and writes the parcel copy on the way when
/// one is asked (its path and the snapshots it is written from): the rows are read once for both. Returns what the
/// index holds and the copy's rows.
///
/// # Errors
/// The table or the engine cannot be read or written, or the index then holds another count than the table's
/// current rows.
pub async fn fill(
    client: &Client,
    contract: &IndexContract,
    scope: &[String],
    head: i64,
    held: Option<&SyncState>,
    work: &Path,
    parcel_copy: Option<(&Path, CopyHeads)>,
) -> anyhow::Result<(Filled, Option<CopyRows>)> {
    let Reading {
        version_seq,
        plan,
        names: expected,
        said,
        copied,
    } = plan(contract, head, scope, held, work, parcel_copy)?;
    let settings = settings_saying(contract, said);
    let index = client.index(&contract.index);
    let (mode, upserted, deleted) = match plan {
        Plan::Unchanged => ("unchanged", 0, 0),
        Plan::Delta { current, gone } => {
            finished(client, index.set_settings(&settings).await?, "the settings").await?;
            add(client, &index, &current, contract).await?;
            if !gone.is_empty() {
                finished(
                    client,
                    index.delete_documents(&gone).await?,
                    "the removed names",
                )
                .await?;
            }
            ("changed", current.len(), gone.len())
        }
        Plan::Rebuild { current } => {
            rebuild(client, contract, &settings, &current).await?;
            ("rebuilt", current.len(), 0)
        }
    };
    let record = SyncState {
        id: contract.sync_document.clone(),
        version_seq,
        snapshot_id: head,
        scope: scope.to_vec(),
    };
    let task = client
        .index(&contract.sync_index)
        .add_or_replace(&[record], Some("id"))
        .await?;
    finished(client, task, "the sync record").await?;
    let names = index.get_stats().await?.number_of_documents;
    ensure!(
        names == expected,
        "the search index holds {names} names, {} holds {expected} current names of its scope",
        contract.table
    );
    let filled = Filled {
        mode,
        upserted,
        deleted,
        names,
        version_seq,
    };
    Ok((filled, copied))
}

/// Each of `counts` (what is counted, the table it is read from, how many this run holds and how many the scope's last
/// file recorded) beside the last one: refused when the table's bound of the gate [`ROW_LOSS_GATE`] does not admit the
/// loss, so what holds a Gold table to its rows holds the files made of it. A count no last file recorded is compared with
/// nothing, and the summary shows it so (`before` null).
///
/// # Errors
/// A count is past its bound, or the gate's bound is unreadable.
#[allow(clippy::cast_precision_loss)] // counts far below 2^52
pub fn beside_the_last(counts: &[(&str, &str, usize, Option<usize>)]) -> anyhow::Result<Value> {
    let mut shown = serde_json::Map::new();
    let mut lost = Vec::new();
    for (what, table, after, before) in counts {
        let max_loss = max_row_loss_fraction_of(table)?;
        if let Some(before) = before {
            let floor = fewest_rows(u64::try_from(*before)?, max_loss);
            if (*after as f64) < floor {
                lost.push(format!(
                    "{after} {what}, fewer than the {floor:.0} the last file's {before} allow"
                ));
            }
        }
        shown.insert(
            (*what).to_owned(),
            json!({"before": before, "after": after, "max_loss": max_loss}),
        );
    }
    ensure!(
        lost.is_empty(),
        "the search files would hold {} (the acceptance gate {ROW_LOSS_GATE}): neither was left, the last ones serve",
        lost.join("; ")
    );
    Ok(Value::Object(shown))
}

/// `config/search-index.contract.json` as the index's writers read it.
///
/// # Errors
/// The contract is not the index's shape.
pub fn index_contract() -> anyhow::Result<IndexContract> {
    serde_json::from_str(INDEX_CONTRACT)
        .context("config/search-index.contract.json is not the index's shape")
}

/// The 시도 the run's setting names; none for every one.
///
/// # Errors
/// The setting is blank or names something that is not a 시도.
pub fn run_scope() -> anyhow::Result<Vec<String>> {
    scope_from(settings::one(SIDO_ENV)?.as_deref())
}

/// Runs the index lane (`sync-search-names`).
///
/// # Errors
/// A setting is missing or malformed, the lakehouse, the engine or the work store refuses, or the index then holds
/// another count than the table's current rows.
pub async fn run() -> anyhow::Result<()> {
    let mut contract = index_contract()?;
    let scope = run_scope()?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let Some(head) = table_head(&catalog, &contract).await? else {
        foundation_publisher_core::pipes::not_ready(&format!(
            "{} holds no rows yet",
            contract.table
        ));
        foundation_publisher_core::pipes::outcome("waiting", Some(&json!({"head": null})));
        return Ok(());
    };
    // A run under a code change builds both files whole: neither records a code version (code_change::whole).
    let whole = code_change::whole(code_change::rebuild()?.as_deref());
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let heads = CopyHeads {
        registry: copy_pin(&catalog, &contract.parcels.registry, "parcel codes").await?,
        bridge: copy_pin(&catalog, &contract.places.bridge, "places").await?,
        codes: copy_pin(&catalog, &contract.regions.codes, "region moves").await?,
        addresses: copy_pin(&catalog, &contract.roads.addresses, "road addresses").await?,
        markers: copy_pin(&catalog, &contract.parcels.markers, "marker points").await?,
        complexes: copy_pin(&catalog, &contract.complexes.shapes, "complex boundaries").await?,
        profiles: copy_pin(&catalog, &contract.complexes.profiles, "complex addresses").await?,
        dongs: copy_pin(&catalog, &contract.complexes.dongs, "region names").await?,
        factories: copy_pin(&catalog, &contract.complexes.factories, "complex factories").await?,
        rule: COPY_RULE,
    };
    let place = if scope.is_empty() {
        EditionPlace::of(PARCEL_COPY, heads.registry).await?
    } else {
        EditionPlace::always(PARCEL_COPY)
    };
    // The index of the edition this run builds, and its record under that name.
    let of_no_edition = contract.index;
    contract.index = names_index(&of_no_edition, &place.own);
    contract.sync_document.clone_from(&contract.index);
    let engine_image = settings::required(ENGINE_IMAGE_ENV)?;
    let snapshots = serving_store::<NamesAbout>(&scope, names_snapshot(&engine_image)?).await?;
    let last = snapshots.record().await?;
    let home = work.join("engine");
    std::fs::create_dir_all(&home)?;
    // Whatever this run builds, the other editions' names stay in the snapshot; a new engine release takes them over from
    // the release before's, as a task does.
    let import = match snapshots.names_to_serve().await? {
        Some(held) => {
            let path = home.join("last.snapshot");
            snapshots.take(&held, &path).await?;
            Some(path)
        }
        None => None,
    };
    let (engine, client) = OwnEngine::start(
        &engine_image,
        &settings::required(KEY_ENV)?,
        &home,
        import.as_deref(),
    )
    .await?;
    let held = if whole {
        None
    } else {
        state(&client, &contract).await
    };
    let store = serving_store::<CopyAbout>(&scope, place.own.clone()).await?;
    let record = store.record().await?;
    // A new copy when the store's is of other snapshots or a code change asks it whole.
    let copy_path = (whole
        || record
            .as_ref()
            .is_none_or(|held| heads.moved_from(held.about.heads)))
    .then(|| work.join(&contract.serving_files.parcels));
    let (filled, copied) = fill(
        &client,
        &contract,
        &scope,
        head,
        held.as_ref(),
        &work,
        copy_path.as_deref().map(|path| (path, heads)),
    )
    .await?;
    let last_copy = place.before(record.clone()).await?;
    let last_copy = last_copy.as_ref();
    let mut counts = vec![(
        "names",
        contract.table.as_str(),
        filled.names,
        last.as_ref().map(|last| last.about.names),
    )];
    if let Some(copied) = copied {
        let registry = contract.parcels.registry.as_str();
        counts.push((
            "parcels",
            registry,
            copied.parcels,
            last_copy.map(|last| last.about.parcels),
        ));
        counts.push((
            "places",
            registry,
            copied.places,
            last_copy.and_then(|last| last.about.places),
        ));
    }
    // Before either file is left: the data API starts from the newest it finds.
    let beside = beside_the_last(&counts)?;
    let copy = match (&copy_path, copied) {
        (Some(path), Some(CopyRows { parcels, places })) => Some(
            store
                .publish(
                    path,
                    CopyAbout {
                        parcels,
                        places: Some(places),
                        heads,
                    },
                    record.as_ref(),
                )
                .await?,
        ),
        _ => None,
    };
    // The snapshot the tasks start from, with the search-only key in it: a new one when the names or the settings
    // may have moved, and the first of an engine release.
    let snapshot = if filled.mode != "unchanged" || last.is_none() {
        search_key(&client, &contract).await?;
        let kept = place.kept().await?;
        let kept: Vec<String> = kept
            .iter()
            .map(|kind| names_index(&of_no_edition, kind))
            .collect();
        let said = keep_indexes(&client, &contract, &kept).await?;
        finished(&client, client.create_snapshot().await?, "the snapshot").await?;
        let about = NamesAbout {
            version_seq: filled.version_seq,
            snapshot_id: head,
            names: filled.names,
            said: said.get(&contract.index).cloned().unwrap_or_default(),
            indexes: said,
        };
        Some(
            snapshots
                .publish(&engine.snapshot()?, about, last.as_ref())
                .await?,
        )
    } else {
        None
    };
    engine.stop().await?;
    place.clear().await?;
    let summary = json!({
        "table": contract.table, "index": contract.index, "snapshot_id": head, "version_seq": filled.version_seq, "scope": scope,
        "mode": filled.mode, "upserted": filled.upserted, "deleted": filled.deleted, "names": filled.names,
        "parcels": copied.map(|copied| copied.parcels), "beside_the_last": beside, "copy": copy, "snapshot": snapshot,
    });
    println!("search-sync {summary}");
    // Changed names start the data API's new deployment (lane redeploys); a new copy each task takes itself.
    foundation_publisher_core::pipes::outcome(
        if copy.is_none() && snapshot.is_none() {
            "unchanged"
        } else {
            "changed"
        },
        Some(&summary),
    );
    Ok(())
}

pub mod complexes;
#[cfg(test)]
mod tests;
