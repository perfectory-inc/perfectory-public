//! The search index follows `gold.search_name`: the names that moved since the index's last sync,
//! never the whole table again.
//!
//! The Dagster asset `search/name_index` runs it after each commit of the table, on an engine of its own
//! (`search_engine`) that starts from the lane's last snapshot. The index remembers the table's `version_seq` it last
//! applied (the sync index's one document); a run reads the keys appended after it, upserts their current rows by the
//! contract's rule and deletes the keys whose current row is gone. With no snapshot, or another scope, it builds the
//! index from the current rows. The settings are `config/search-index.contract.json`'s and the words said for the
//! regions (`search_said_names`), applied with every change. A run whose index then holds another count than the
//! table's current rows fails.
//!
//! It leaves the data API's task two files in the work store, one of each per scope: the engine's snapshot, and the
//! service's `DuckDB` copy (`write_parcel_copy`) when the snapshots it is written from moved or a code change asks it
//! whole: written once here, not by every start of the task (`search_serving_init`).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use foundation_outbox::object_storage::{
    names_snapshot, ServingFileKind, ServingFileStore, WorkStoreSettings, PARCEL_COPY,
};
use foundation_publisher_core::code_change;
use foundation_publisher_silver::duckdb::Connection;
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead,
};
use foundation_shared_kernel::settings;
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};
use meilisearch_sdk::{
    client::{Client, SwapIndexes},
    indexes::Index,
    key::{Action, KeyBuilder},
    settings::Settings,
    task_info::TaskInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    gold_versions_support::contract as table_contract,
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
    pub serving_files: ServingFiles,
    parcels: ParcelCopy,
    places: PlaceCopy,
    regions: RegionCopy,
    roads: RoadCopy,
    pub settings: Settings,
}

/// The files the init container leaves for the domain-1 service.
#[derive(Debug, Deserialize)]
pub struct ServingFiles {
    pub search_key: String,
    pub said_names: String,
    pub parcels: String,
}

/// Which registry rows the parcel copy holds, and its table.
#[derive(Debug, Deserialize)]
struct ParcelCopy {
    registry: String,
    unit: String,
    status: String,
    table: String,
}

/// The registry tables the copy also holds for the place routes: every place's current row of the
/// scope and every version the registry appended (its code history), and every parcel code's place
/// as the one PNU-to-place rule gives it over the bridge (`place_id_join::place_ids_sql`).
#[derive(Debug, Deserialize)]
struct PlaceCopy {
    current_table: String,
    versions_table: String,
    bridge: String,
    codes_table: String,
}

/// The regions the copy holds: the index table's region names nationwide, less the
/// codes the code-current read model (SSOT item 1) says moved, and those moves.
#[derive(Debug, Deserialize)]
struct RegionCopy {
    kind: String,
    codes: String,
    current_status: String,
    table: String,
    moves_table: String,
    /// The former names a region's row does not hold yet, by its name now.
    former_names: BTreeMap<String, Vec<String>>,
}

/// The building numbers of the roads the index names: the road address table they are read from,
/// and the copy's table.
#[derive(Debug, Deserialize)]
struct RoadCopy {
    addresses: String,
    table: String,
}

/// The snapshots the copy is written from: the registry's, the bridge's, the code-current table's
/// and the road addresses'.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CopyHeads {
    registry: i64,
    bridge: i64,
    codes: i64,
    addresses: i64,
}

/// What the copy's record says about it: the parcel codes it holds and the snapshots it was written from.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct CopyAbout {
    pub parcels: usize,
    heads: CopyHeads,
}

/// What the names' snapshot says about itself: the table's commit it holds, how many names, and the words said for
/// the regions as its engine holds them (none in a record written before the lane said them).
#[derive(Clone, Debug, Deserialize, Serialize)]
struct NamesAbout {
    version_seq: i64,
    snapshot_id: i64,
    names: usize,
    #[serde(default)]
    said: SaidNames,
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
async fn copy_pin(
    catalog: &lakehouse_infrastructure::IcebergRestCatalog,
    table: &str,
    what: &str,
) -> anyhow::Result<i64> {
    catalog
        .load_input_pin(foundation_publisher_core::lakehouse_catalog::contract_table(table)?)
        .await?
        .with_context(|| format!("{table} does not exist"))?
        .with_context(|| format!("{table} holds no snapshot to copy {what} from"))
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
    let template = table_contract(table)?
        .current_rows_sql_template()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    let query = template
        .replace(
            CURRENT_ROWS_COLUMNS,
            "name_id, kind, name, display_name, aliases_json, chosung, sido, sigungu, \
             legal_dong_code, place_id, complex_id, lon, lat",
        )
        .replace(CURRENT_ROWS_SOURCE, "search_versions")
        .replace(CURRENT_ROWS_FILTER, filter);
    let mut statement = connection.prepare(&query)?;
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
        });
    }
    Ok(documents)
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
                "unit, scope, place_id, status, current_code, redirect_to, version_seq",
            )
            .replace(CURRENT_ROWS_SOURCE, "copy_registry")
            .replace(CURRENT_ROWS_FILTER, filter)
    };
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE copy_parcel_codes AS \
           SELECT current_code AS pnu, place_id FROM ({codes}) WHERE FALSE; \
         CREATE OR REPLACE TABLE copy_place_current AS \
           SELECT unit, scope, place_id, status, current_code, redirect_to, version_seq \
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
               SELECT unit, scope, place_id, status, current_code, redirect_to, version_seq \
               FROM ({places});",
            codes = current(&filter),
            places = place_current(&filter),
            status = copy.status,
        ))?;
    }
    Ok(())
}

/// Writes the domain-1 service's copy into a fresh `DuckDB` file at `path` (written aside and
/// renamed, so the service never opens half a file): of the registry at `head` and `scope`, the
/// current parcel codes sorted by code, every place's current row and every version; of the
/// index table's names already read (`search_versions`), the regions in force nationwide less the
/// codes the code-current table at `codes_head` says moved, and those moves; of the road addresses
/// at their head and `scope`, every building number of a road with the served parcel it stands on.
/// Every current row is the table contract's rule.
fn write_parcel_copy(
    connection: &Connection,
    contract: &IndexContract,
    heads: CopyHeads,
    scope: &[String],
    path: &Path,
) -> anyhow::Result<usize> {
    let copy = &contract.parcels;
    let pinned = table_at(
        &copy.registry,
        lakehouse_infrastructure::SnapshotPin::head(heads.registry),
    )?;
    let source = with_contract_columns(connection, table_contract(&copy.registry)?, &pinned)?;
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
        "CREATE OR REPLACE TABLE copy_registry AS SELECT * FROM {source} WHERE TRUE{scoped};"
    ))?;
    rank_registry(connection, copy)?;
    let regions = &contract.regions;
    let codes_pinned = table_at(
        &regions.codes,
        lakehouse_infrastructure::SnapshotPin::head(heads.codes),
    )?;
    let codes = with_contract_columns(connection, table_contract(&regions.codes)?, &codes_pinned)?;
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
    road_addresses(connection, &contract.roads, heads.addresses, &parts)?;
    let aside = path.with_extension("next");
    let _ = std::fs::remove_file(&aside);
    let aside_sql = aside.to_string_lossy().replace('\'', "''");
    connection.execute_batch(&format!(
        "ATTACH '{aside_sql}' AS parcel_copy; \
         CREATE TABLE parcel_copy.{table} AS SELECT * FROM copy_parcel_codes ORDER BY pnu; \
         CREATE TABLE parcel_copy.{place_current_table} AS \
           SELECT * FROM copy_place_current ORDER BY place_id; \
         CREATE TABLE parcel_copy.{versions_table} AS \
           SELECT unit, scope, place_id, version_seq, status, current_code, redirect_to, release_id, \
                  strftime(published_at_utc, '%Y-%m-%dT%H:%M:%SZ') AS published_at, \
                  coalesce(row_state = 'removed', false) AS removed \
           FROM copy_registry ORDER BY place_id, version_seq; \
         DROP TABLE copy_registry; DROP TABLE copy_place_current; DROP TABLE copy_parcel_codes;",
        table = copy.table,
        place_current_table = contract.places.current_table,
        versions_table = contract.places.versions_table,
    ))?;
    // Read once the registry's own tables are written and gone: the two are the run's largest.
    pin_bridge(connection, &contract.places, heads.bridge)?;
    // Every 시도, whatever the search serves: a listing anywhere asks its PNU's place (coordinator 2026-12-21).
    write_place_of_code(
        connection,
        &format!("parcel_copy.{}", contract.places.codes_table),
        PLACE_PART_DIGITS,
    )?;
    connection.execute_batch(&format!(
        "DROP TABLE {};",
        contract.places.bridge.replace('.', "_")
    ))?;
    write_roads(
        connection,
        &format!("parcel_copy.{}", contract.roads.table),
        &format!("parcel_copy.{}", copy.table),
        &parts,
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
           ORDER BY code; \
         DETACH parcel_copy;",
        in_force = regions.current_status,
        moves_table = regions.moves_table,
        regions_table = regions.table,
    ))?;
    let rows: i64 = {
        let check = Connection::open(&aside)?;
        check.query_row(&format!("SELECT count(*) FROM {}", copy.table), [], |row| {
            row.get(0)
        })?
    };
    std::fs::rename(&aside, path)
        .with_context(|| format!("failed to move the parcel copy to {}", path.display()))?;
    Ok(usize::try_from(rows)?)
}

/// The bridge at `head` under the name `place_id_join::place_ids_sql` reads it by
/// (`Source::Local`: `namespace.table` as `namespace_table`).
fn pin_bridge(connection: &Connection, places: &PlaceCopy, head: i64) -> anyhow::Result<()> {
    ensure!(
        places.bridge == foundation_publisher_silver::place_id_join::BRIDGE_SOURCE.as_str(),
        "the copy's bridge {} is not the rule's {}",
        places.bridge,
        foundation_publisher_silver::place_id_join::BRIDGE_SOURCE.as_str()
    );
    let pinned = table_at(
        &places.bridge,
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(connection, table_contract(&places.bridge)?, &pinned)?;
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
            &foundation_publisher_silver::parcel_nearby_stage::Source::Local,
            &in_part("code", &part),
        )?;
        connection.execute_batch(&format!(
            "INSERT INTO {target} SELECT pnu, place_id, place_unit, place_code_until \
             FROM ({rule}) ORDER BY pnu;"
        ))?;
    }
    Ok(())
}

/// Leaves `serving_road_addresses`, the road addresses' current rows at `head` on the served parcels' codes (`parts`,
/// one at a time: the rule is a window), and the macro that reads them (`search_road_addresses`).
fn road_addresses(
    connection: &Connection,
    roads: &RoadCopy,
    head: i64,
    parts: &[String],
) -> anyhow::Result<()> {
    let pinned = table_at(
        &roads.addresses,
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(connection, table_contract(&roads.addresses)?, &pinned)?;
    let template = table_contract(&roads.addresses)?
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", roads.addresses))?
        .replace(
            CURRENT_ROWS_COLUMNS,
            "pnu, sigungu_code, road_name, building_main_no, building_sub_no, underground",
        )
        .replace(CURRENT_ROWS_SOURCE, &source);
    connection.execute_batch(&format!(
        "{roads_sql}\n\
         CREATE OR REPLACE TEMP TABLE serving_road_addresses AS {none};",
        roads_sql = foundation_publisher_silver::search_name_stage::ROADS_SQL,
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
            "SELECT r.sigungu, r.road_name, r.main_no, r.sub_no, r.underground, r.pnu, c.place_id \
             FROM search_road_addresses('serving_road_addresses') r JOIN {parcels} c ON c.pnu = r.pnu \
             WHERE {filter}"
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

/// The engine's search-only key over the index: made once with the contract's uid, found after.
pub async fn search_key(client: &Client, contract: &IndexContract) -> anyhow::Result<String> {
    if let Ok(key) = client.get_key(&contract.search_only_uid).await {
        return Ok(key.key);
    }
    let mut builder = KeyBuilder::new();
    builder
        .with_action(Action::Search)
        .with_index(&contract.index)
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
    /// The parcel codes of the copy, when one was written.
    parcels: Option<usize>,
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
            former: region
                .aliases
                .iter()
                .chain(
                    contract
                        .regions
                        .former_names
                        .get(&region.name)
                        .into_iter()
                        .flatten(),
                )
                .cloned()
                .collect(),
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
    let whole = current_rows(connection, &contract.table, &in_scope)?;
    let expected = whole.len();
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
        None => Plan::Rebuild { current: whole },
    };
    let said = said_regions(connection, contract)?;
    let parcels = parcel_copy
        .map(|(path, heads)| write_parcel_copy(connection, contract, heads, scope, path))
        .transpose()?;
    Ok(Reading {
        version_seq: head_seq,
        plan,
        names: expected,
        said,
        parcels,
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

/// The table's snapshot a run reads, or `None` when it holds none yet.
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
/// index holds and the copy's parcel codes.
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
) -> anyhow::Result<(Filled, Option<usize>)> {
    let Reading {
        version_seq,
        plan,
        names: expected,
        said,
        parcels,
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
    Ok((filled, parcels))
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
    let contract = index_contract()?;
    let scope = run_scope()?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let Some(head) = table_head(&catalog, &contract).await? else {
        println!(
            "search-sync {} holds no snapshot yet: nothing to index",
            contract.table
        );
        foundation_publisher_core::pipes::outcome("unchanged", Some(&json!({"head": null})));
        return Ok(());
    };
    // A run under a code change builds both files whole: neither records a code version (code_change::whole).
    let whole = code_change::whole(code_change::rebuild()?.as_deref());
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let engine_image = settings::required(ENGINE_IMAGE_ENV)?;
    let snapshots = serving_store::<NamesAbout>(&scope, names_snapshot(&engine_image)?).await?;
    let last = snapshots.record().await?;
    let home = work.join("engine");
    std::fs::create_dir_all(&home)?;
    let import = match &last {
        Some(last) if !whole => {
            let path = home.join("last.snapshot");
            snapshots.take(last, &path).await?;
            Some(path)
        }
        _ => None,
    };
    let (engine, client) = OwnEngine::start(
        &engine_image,
        &settings::required(KEY_ENV)?,
        &home,
        import.as_deref(),
    )
    .await?;
    let held = if import.is_some() {
        state(&client, &contract).await
    } else {
        None
    };
    let store = serving_store::<CopyAbout>(&scope, PARCEL_COPY).await?;
    let record = store.record().await?;
    let heads = CopyHeads {
        registry: copy_pin(&catalog, &contract.parcels.registry, "parcel codes").await?,
        bridge: copy_pin(&catalog, &contract.places.bridge, "places").await?,
        codes: copy_pin(&catalog, &contract.regions.codes, "region moves").await?,
        addresses: copy_pin(&catalog, &contract.roads.addresses, "road addresses").await?,
    };
    // A new copy when the store's is of other snapshots or a code change asks it whole.
    let copy_path = (whole || record.as_ref().is_none_or(|held| held.about.heads != heads))
        .then(|| work.join(&contract.serving_files.parcels));
    let (filled, parcels) = fill(
        &client,
        &contract,
        &scope,
        head,
        held.as_ref(),
        &work,
        copy_path.as_deref().map(|path| (path, heads)),
    )
    .await?;
    let copy = match (&copy_path, parcels) {
        (Some(path), Some(parcels)) => Some(
            store
                .publish(path, CopyAbout { parcels, heads }, record)
                .await?,
        ),
        _ => None,
    };
    // The snapshot the tasks start from, with the search-only key in it: a new one when the names or the settings
    // may have moved, and the first of an engine release.
    let snapshot = if filled.mode != "unchanged" || last.is_none() {
        search_key(&client, &contract).await?;
        finished(&client, client.create_snapshot().await?, "the snapshot").await?;
        let about = NamesAbout {
            version_seq: filled.version_seq,
            snapshot_id: head,
            names: filled.names,
            said: client
                .index(&contract.index)
                .get_synonyms()
                .await?
                .into_iter()
                .collect(),
        };
        Some(snapshots.publish(&engine.snapshot()?, about, last).await?)
    } else {
        None
    };
    engine.stop().await?;
    let summary = json!({
        "table": contract.table, "snapshot_id": head, "version_seq": filled.version_seq, "scope": scope,
        "mode": filled.mode, "upserted": filled.upserted, "deleted": filled.deleted, "names": filled.names,
        "parcels": parcels, "copy": copy, "snapshot": snapshot,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_id_is_letters_and_digits_and_the_same_for_one_name() {
        let id = document_id("factory:9999910100100010000:가상공업");
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(id, document_id("factory:9999910100100010000:가상공업"));
        assert_ne!(id, document_id("factory:9999910100100010000:나상정밀"));
    }

    /// The bridge's parcel lines (place id, code, valid from, valid to), as the rule reads them.
    fn bridge(
        connection: &Connection,
        lines: &[(&str, &str, &str, Option<&str>)],
    ) -> anyhow::Result<()> {
        let rows: Vec<String> = lines
            .iter()
            .map(|(id, code, from, to)| {
                format!(
                    "('parcel', '99', '{id}', '{code}', '{from}', {}, 'synthetic-release', TIMESTAMP '2099-01-01')",
                    to.map_or_else(|| "NULL".to_owned(), |to| format!("'{to}'"))
                )
            })
            .collect();
        connection.execute_batch(&format!(
            "CREATE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, \
               code VARCHAR, valid_from VARCHAR, valid_to VARCHAR, release_id VARCHAR, \
               published_at_utc TIMESTAMP); \
             INSERT INTO gold_place_id_bridge VALUES {};",
            rows.join(", ")
        ))?;
        Ok(())
    }

    #[test]
    fn the_copys_place_of_a_code_is_the_one_rule_and_carries_no_split() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        bridge(
            &connection,
            &[
                // today's code
                ("p1", "9999910101100010000", "2020-01-01", None),
                // a code change: the same land, the same place under both codes
                (
                    "p2",
                    "9999920101100020000",
                    "2020-01-01",
                    Some("2024-01-01"),
                ),
                ("p2", "9999910101100020000", "2024-01-01", None),
                // an interim id the official link replaced: the official place holds the code now
                (
                    "i3",
                    "9999910101100030000",
                    "2024-01-01",
                    Some("2025-01-01"),
                ),
                ("p3", "9999910101100030000", "2025-01-01", None),
                // a split: the old code keeps its closed place, never the parcels it became
                (
                    "p4",
                    "9999910101100040000",
                    "2020-01-01",
                    Some("2025-06-01"),
                ),
                ("p5", "9999910101100041000", "2025-06-01", None),
                ("p6", "9999910101100042000", "2025-06-01", None),
            ],
        )?;
        // Parts of 7 digits, so p2's two codes fall in two parts.
        write_place_of_code(&connection, "place_of_code", 7)?;
        let place = |pnu: &str| -> anyhow::Result<Option<(String, Option<String>)>> {
            let mut statement = connection
                .prepare("SELECT place_id, place_code_until FROM place_of_code WHERE pnu = ?")?;
            let mut rows = statement.query_map([pnu], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(rows.next().transpose()?)
        };
        let named = |id: &str, until: Option<&str>| Some((id.to_owned(), until.map(str::to_owned)));
        assert_eq!(place("9999910101100010000")?, named("p1", None));
        assert_eq!(
            place("9999920101100020000")?,
            named("p2", Some("2024-01-01"))
        );
        assert_eq!(place("9999910101100020000")?, named("p2", None));
        assert_eq!(place("9999910101100030000")?, named("p3", None));
        assert_eq!(
            place("9999910101100040000")?,
            named("p4", Some("2025-06-01"))
        );
        assert_eq!(place("9999910101100041000")?, named("p5", None));
        assert_eq!(place("9999910101100099000")?, None);
        let codes: i64 =
            connection.query_row("SELECT count(*) FROM place_of_code", [], |row| row.get(0))?;
        assert_eq!(codes, 7, "one row per code");
        let unit_length =
            foundation_publisher_core::by_pnu_gateway_contract::section_pack_policy()?
                .unit_prefix_length;
        let unit: String = connection.query_row(
            "SELECT place_unit FROM place_of_code WHERE pnu = '9999910101100020000'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(
            unit,
            "9999920101100020000"[..unit_length],
            "a place's unit is its birth code's, read from another part"
        );
        Ok(())
    }

    /// 2026-12-22: the first nationwide run took every scope for a 시도 and stopped at the 읍면동 places' `national`.
    #[test]
    fn the_registry_is_ranked_in_every_scope_it_holds() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE copy_registry (unit VARCHAR, scope VARCHAR, place_id VARCHAR, status VARCHAR, \
               current_code VARCHAR, redirect_to VARCHAR, release_id VARCHAR, published_at_utc TIMESTAMP, \
               row_digest VARCHAR, version_seq BIGINT, row_state VARCHAR); \
             INSERT INTO copy_registry VALUES \
               ('parcel', '99', 'p1', 'current', '9999910101100010000', NULL, 'r1', TIMESTAMP '2099-01-01', 'a', 1, NULL), \
               ('parcel', '99', 'p1', 'current', '9999910101100020000', NULL, 'r2', TIMESTAMP '2099-01-02', 'b', 2, NULL), \
               ('parcel', '99', 'p2', 'redirected', NULL, 'p1', 'r2', TIMESTAMP '2099-01-02', 'c', 2, NULL), \
               ('admin', 'national', 'd1', 'current', '9999910100', NULL, 'r1', TIMESTAMP '2099-01-01', 'd', 1, NULL);",
        )?;
        rank_registry(&connection, &index_contract()?.parcels)?;
        let rows = |sql: &str| -> anyhow::Result<Vec<String>> {
            Ok(connection
                .prepare(sql)?
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?)
        };
        assert_eq!(
            rows("SELECT pnu || ' ' || place_id FROM copy_parcel_codes")?,
            ["9999910101100020000 p1"],
            "the newest code of a current parcel alone, and no 읍면동 place"
        );
        assert_eq!(
            rows("SELECT place_id || ' ' || scope || ' ' || status FROM copy_place_current ORDER BY place_id")?,
            ["d1 national current", "p1 99 current", "p2 99 redirected"]
        );
        Ok(())
    }

    #[test]
    fn every_building_number_is_copied_with_its_served_parcel_in_every_part() -> anyhow::Result<()>
    {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "{} CREATE TABLE serving_road_addresses (pnu VARCHAR, sigungu_code VARCHAR, road_name VARCHAR, \
               building_main_no INTEGER, building_sub_no INTEGER, underground BOOLEAN); \
             INSERT INTO serving_road_addresses VALUES \
               ('9999910101100010000', '99999', '가상로', 7, 0, false), \
               ('9999910101100010000', '99999', '가상로', 7, 0, false), \
               ('9999910101100010000', '99999', '나상로', 8, 0, false), \
               ('9999920101100020000', '99999', '가상로', 3, 1, false), \
               ('9999920101100090000', '99999', '가상로', 9, 0, false), \
               (NULL, '99999', '가상로', 5, 0, false); \
             CREATE TABLE served (pnu VARCHAR, place_id VARCHAR); \
             INSERT INTO served VALUES ('9999910101100010000', 'p1'), ('9999920101100020000', 'p2');",
            foundation_publisher_silver::search_name_stage::ROADS_SQL
        ))?;
        let parts = code_parts(&connection, "served", "pnu", 7)?;
        assert_eq!(parts, ["9999910", "9999920"]);
        write_roads(&connection, "roads", "served", &parts)?;
        let copied = connection
            .prepare(
                "SELECT road_name || ' ' || main_no || '-' || sub_no || ' ' || place_id FROM roads ORDER BY rowid",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            copied,
            ["가상로 3-1 p2", "가상로 7-0 p1", "나상로 8-0 p1"],
            "once each, on a served parcel alone, by the road's name over every part"
        );
        Ok(())
    }

    #[test]
    fn a_part_is_any_first_digits_a_code_has() {
        assert_eq!(in_part("code", "99"), "starts_with(code, '99')");
        assert_eq!(in_part("code", "a'b"), "starts_with(code, 'a''b')");
    }

    #[test]
    fn a_snapshots_record_from_before_the_said_words_still_reads() -> anyhow::Result<()> {
        let before = r#"{"version_seq": 1, "snapshot_id": 2, "names": 3}"#;
        let mut about: NamesAbout = serde_json::from_str(before)?;
        assert!(about.said.is_empty());
        about.said = SaidNames::from([("가남".to_owned(), vec!["가라남도".to_owned()])]);
        let read: NamesAbout = serde_json::from_str(&serde_json::to_string(&about)?)?;
        assert_eq!(read.said, about.said);
        Ok(())
    }

    #[test]
    fn a_scope_is_sorted_two_digit_sido() -> anyhow::Result<()> {
        assert_eq!(scope_from(Some(" 99, 98,99 "))?, ["98", "99"]);
        assert!(scope_from(None)?.is_empty());
        assert!(scope_from(Some("9a")).is_err());
        Ok(())
    }

    #[test]
    fn the_contract_reads() -> anyhow::Result<()> {
        let contract: IndexContract = serde_json::from_str(INDEX_CONTRACT)?;
        assert_eq!(contract.table, "gold.search_name");
        assert_eq!(contract.roads.addresses, "silver.juso_road_address");
        assert_ne!(contract.index, contract.next_index);
        Ok(())
    }

    #[test]
    fn a_sync_reads_upserts_and_removals_by_the_contract() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE search_versions (name_id VARCHAR, kind VARCHAR, name VARCHAR, \
               display_name VARCHAR, aliases_json VARCHAR, chosung VARCHAR, sido VARCHAR, \
               sigungu VARCHAR, legal_dong_code VARCHAR, place_id VARCHAR, complex_id VARCHAR, \
               lon DOUBLE, lat DOUBLE, version_seq BIGINT, row_state VARCHAR); \
             INSERT INTO search_versions VALUES \
               ('region:9999910100', 'region', '둘동', '가상도 둘동', '[]', 'ㄷㄷ', '99', '99999', \
                '9999910100', NULL, NULL, 127.1235, 36.1235, 1, NULL), \
               ('region:9999910200', 'region', '옛동', '가상도 옛동', '[]', 'ㅇㄷ', '99', '99999', \
                '9999910200', NULL, NULL, NULL, NULL, 1, NULL), \
               ('region:9999910200', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, \
                NULL, NULL, 2, 'removed'), \
               ('region:9800000000', 'region', '옆도', '옆도', '[]', 'ㅇㄷ', '98', NULL, \
                '9800000000', NULL, NULL, NULL, NULL, 2, NULL), \
               ('region:9900000000', 'region', '가상특별자치도', '가상특별자치도', '[\"가상도\"]', 'ㄱㅅ', '97', NULL, \
                '9900000000', NULL, NULL, NULL, NULL, 2, NULL), \
               ('region:9999900000', 'region', '새시', '가상특별자치도 새시', '[\"헌군\"]', 'ㅅㅅ', '97', '99999', \
                '9999900000', NULL, NULL, NULL, NULL, 2, NULL);",
        )?;
        let said = said_regions(&connection, &index_contract()?)?;
        let of = |word: &str| said.get(word).map(|names| names.join(" "));
        assert_eq!(of("가상도").as_deref(), Some("가상특별자치도"));
        assert_eq!(of("가상").as_deref(), Some("가상특별자치도"));
        assert_eq!(of("헌군").as_deref(), Some("새시"));
        assert_eq!(of("새"), None, "a 시군구 has no short name");
        let mut contract = index_contract()?;
        contract.regions.former_names =
            BTreeMap::from([("가상특별자치도".to_owned(), vec!["나라남도".to_owned()])]);
        let said = said_regions(&connection, &contract)?;
        assert!(
            said.contains_key("나남") && said.contains_key("가상도"),
            "{said:?}"
        );
        let in_scope = scope_filter(&["99".to_owned()]);
        let touched = format!(
            "{in_scope} AND name_id IN (SELECT name_id FROM search_versions WHERE version_seq > 1)"
        );
        let current = current_rows(&connection, "gold.search_name", &touched)?;
        assert!(current.is_empty(), "the one touched name of 99 was removed");
        let gone = removed_keys(&connection, &touched, &BTreeSet::new())?;
        assert_eq!(gone, [document_id("region:9999910200")]);
        let whole = current_rows(&connection, "gold.search_name", &in_scope)?;
        assert_eq!(whole.len(), 1);
        assert!(whole[0].geo.is_some());
        Ok(())
    }
}
