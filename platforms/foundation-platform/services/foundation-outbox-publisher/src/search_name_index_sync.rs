//! The search index follows `gold.search_name`: the names that moved since the index's last sync,
//! never the whole table again.
//!
//! One command, two callers: the Dagster asset `search/name_index` after each commit of the table,
//! and the search task's init container when the task starts on an empty disk. The index remembers
//! the table's `version_seq` it last applied (the sync index's one document); a run reads the keys
//! appended after it, upserts their current rows by the contract's rule and deletes the keys whose
//! current row is gone. With no record, or another scope, it builds the next index from the current
//! rows and swaps it in, so the served index is never empty. The settings are
//! `config/search-index.contract.json`'s, applied every run. A run whose index then holds another
//! count than the table's current rows fails.
//!
//! The lane also leaves the data API's `DuckDB` copy (`write_parcel_copy`) in the work store, one per
//! scope, when the snapshots it is written from moved or a code change asks it whole: written once
//! here, not by every start of the task. The init takes the copy its record names and writes none.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use foundation_outbox::{
    object_storage::{R2InventoryObject, R2InventoryRequest, WorkStoreSettings},
    R2ObjectStorage,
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

use crate::gold_versions_support::contract as table_contract;

/// The index's one declaration.
const INDEX_CONTRACT: &str = include_str!("../../../config/search-index.contract.json");
/// The search engine's address inside the VPC.
const URL_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_URL";
/// The engine's key that may write documents and settings.
const KEY_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_API_KEY";
/// The 시도 the index holds, two digits each, comma-separated; unset: every 시도.
const SIDO_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_SIDO";
/// Where the run's `DuckDB` stage lives; unset: the system's temporary directory.
const WORK_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_WORK_DIR";
/// The init container's shared volume: where the domain-1 service's files go; unset: none written.
const SERVING_DIR_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_SERVING_DIR";
/// The work store the lane leaves the copy in (contract `collect.work_store.bucket`); unset: none left.
const COPY_STORE_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_STORE";
/// The work store's Region.
const COPY_REGION_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_REGION";
/// The prefix of the copies in it (contract `data_api.copy_prefix`), one `<scope>/` under it each.
const COPY_PREFIX_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_PREFIX";
/// The record of a scope's copy, under its prefix.
const COPY_RECORD: &str = "parcels.json";
/// How long one engine task may take before the run gives up.
const TASK_TIMEOUT: Duration = Duration::from_secs(600);

/// `config/search-index.contract.json`.
#[derive(Debug, Deserialize)]
struct IndexContract {
    table: String,
    index: String,
    next_index: String,
    sync_index: String,
    sync_document: String,
    primary_key: String,
    batch_documents: usize,
    search_only_uid: String,
    serving_files: ServingFiles,
    parcels: ParcelCopy,
    places: PlaceCopy,
    regions: RegionCopy,
    roads: RoadCopy,
    settings: Settings,
}

/// The files the init container leaves for the domain-1 service.
#[derive(Debug, Deserialize)]
struct ServingFiles {
    search_key: String,
    parcels: String,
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
struct CopyHeads {
    registry: i64,
    bridge: i64,
    codes: i64,
    addresses: i64,
}

/// The work store's record of one scope's copy: its object (named by its digest, so a record never
/// names bytes a later run rewrote), its bytes, the parcel codes it holds and the snapshots it was
/// written from, and the copy before it, kept for a task that read the record just before.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct CopyRecord {
    key: String,
    sha256: String,
    bytes: u64,
    parcels: usize,
    heads: CopyHeads,
    previous: Option<String>,
}

/// Where the lane leaves the copy of its scope: `<copy prefix><scope>/` of the work store.
struct CopyStore {
    storage: R2ObjectStorage,
    /// The copy prefix every scope's copy is under.
    root: String,
    prefix: String,
}

impl CopyStore {
    /// The store of `scope`'s copy, or `None` when the run names no work store (the init, a local run).
    async fn from_env(scope: &[String]) -> anyhow::Result<Option<Self>> {
        let Some(bucket) = settings::one(COPY_STORE_ENV)? else {
            return Ok(None);
        };
        let root = settings::required(COPY_PREFIX_ENV)?;
        ensure!(
            root.ends_with('/'),
            "{COPY_PREFIX_ENV}={root:?} does not end in /"
        );
        let settings = WorkStoreSettings {
            bucket,
            region: settings::required(COPY_REGION_ENV)?,
        };
        let scope = if scope.is_empty() {
            "all".to_owned()
        } else {
            scope.join("-")
        };
        Ok(Some(Self {
            storage: R2ObjectStorage::work_store(&settings).await?,
            prefix: format!("{root}{scope}/"),
            root,
        }))
    }

    fn record_key(&self) -> String {
        format!("{}{COPY_RECORD}", self.prefix)
    }

    /// The record of the copy the store holds, or `None`.
    async fn record(&self) -> anyhow::Result<Option<CopyRecord>> {
        self.record_at(self.record_key()).await
    }

    /// The record of the copy written last under any scope, or `None` when no scope has one.
    async fn newest_record(&self) -> anyhow::Result<Option<CopyRecord>> {
        let request = R2InventoryRequest::new(Some(&self.root), None)?;
        let objects = self.storage.inventory_audit(request).await?;
        let Some(key) = newest_record_key(objects.objects()) else {
            return Ok(None);
        };
        tracing::warn!(scope = %self.prefix, taken = %key, "no copy of this scope yet: another scope's answers until the index lane writes it");
        self.record_at(key).await
    }

    async fn record_at(&self, key: String) -> anyhow::Result<Option<CopyRecord>> {
        if !self.storage.object_exists(&key).await? {
            return Ok(None);
        }
        serde_json::from_slice(&self.storage.get_object_bytes(&key).await?)
            .with_context(|| format!("{key} is not a copy's record"))
            .map(Some)
    }

    /// Leaves the copy at `path` and then its record, which replaces `held`; deletes the copy two
    /// records back, which no task reads any more.
    async fn publish(
        &self,
        path: &Path,
        parcels: usize,
        heads: CopyHeads,
        held: Option<CopyRecord>,
    ) -> anyhow::Result<String> {
        let sha256 = file_sha256(path)?;
        let key = format!("{}parcels-{sha256}.duckdb", self.prefix);
        let bytes = self.storage.put_file(&key, path).await?;
        let (previous, stale) = succession(held, &key);
        let record = CopyRecord {
            key: key.clone(),
            sha256,
            bytes,
            parcels,
            heads,
            previous,
        };
        let written = path.with_extension("json");
        std::fs::write(&written, serde_json::to_vec(&record)?)?;
        self.storage.put_file(&self.record_key(), &written).await?;
        if let Some(stale) = stale.filter(|stale| *stale != key) {
            self.storage.delete_object(&stale).await?;
        }
        Ok(key)
    }
}

impl CopyStore {
    /// Takes the copy `record` names to `path` (downloaded aside and renamed, so the service never
    /// opens half a file), refused when its bytes are not the record's.
    async fn take(&self, record: &CopyRecord, path: &Path) -> anyhow::Result<()> {
        let aside = path.with_extension("next");
        let bytes = self.storage.get_file(&record.key, &aside).await?;
        ensure!(
            bytes == record.bytes && file_sha256(&aside)? == record.sha256,
            "{} is not the copy its record names",
            record.key
        );
        std::fs::rename(&aside, path)
            .with_context(|| format!("failed to move the parcel copy to {}", path.display()))
    }
}

/// The key of the copy record written last among `objects`.
fn newest_record_key(objects: &[R2InventoryObject]) -> Option<String> {
    let name = format!("/{COPY_RECORD}");
    objects
        .iter()
        .filter(|object| object.key.ends_with(&name))
        .max_by(|a, b| a.last_modified.cmp(&b.last_modified))
        .map(|object| object.key.clone())
}

/// The lowercase hexadecimal sha256 of the file at `path`, read as a stream.
fn file_sha256(path: &Path) -> anyhow::Result<String> {
    let mut digest = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut digest)?;
    Ok(digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// What a record naming `key` keeps after `held`: the copy before it, and the one no record names any more.
fn succession(held: Option<CopyRecord>, key: &str) -> (Option<String>, Option<String>) {
    match held {
        Some(held) if held.key != key => (Some(held.key), held.previous),
        Some(held) => (held.previous, None),
        None => (None, None),
    }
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
struct SyncState {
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
    let template = table_contract(&copy.registry)?
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", copy.registry))?;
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
    // The registry read once into the work database; its current rows are ranked one 시도 at a time
    // (the rule's window over the nation at once is the statement duckdb_parquet_stage forbids).
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE copy_registry AS SELECT * FROM {source} WHERE TRUE{scoped};"
    ))?;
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
        ensure!(
            part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit()),
            "the registry holds a scope {part:?} that is not a 시도"
        );
        let filter = format!("scope = '{part}'");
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
    road_addresses(connection, &contract.roads, heads.addresses, scope)?;
    pin_bridge(connection, &contract.places, heads.bridge)?;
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
           FROM copy_registry ORDER BY place_id, version_seq;",
        table = copy.table,
        place_current_table = contract.places.current_table,
        versions_table = contract.places.versions_table,
    ))?;
    // Every 시도, whatever the search serves: a listing anywhere asks its PNU's place (coordinator 2026-12-21).
    write_place_of_code(
        connection,
        &format!("parcel_copy.{}", contract.places.codes_table),
        PLACE_PART_DIGITS,
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE serving_region_moves AS \
           SELECT code, current_code, status FROM {codes} \
           WHERE status <> '{in_force}' OR current_code IS DISTINCT FROM code; \
         CREATE TABLE parcel_copy.{moves_table} AS \
           SELECT * FROM serving_region_moves ORDER BY code; \
         CREATE TABLE parcel_copy.{roads_table} AS \
           SELECT r.sigungu, r.road_name, r.main_no, r.sub_no, r.underground, r.pnu, c.place_id \
           FROM search_road_addresses('serving_road_addresses') r JOIN parcel_copy.{table} c USING (pnu) \
           ORDER BY r.sigungu, r.road_name, r.main_no, r.sub_no, r.underground, r.pnu; \
         CREATE TABLE parcel_copy.{regions_table} AS \
           SELECT n.legal_dong_code AS code, n.name, n.display_name AS full_name, n.lat, n.lon \
           FROM ({names}) n \
           WHERE n.legal_dong_code IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM serving_region_moves m WHERE m.code = n.legal_dong_code) \
           ORDER BY code; \
         DETACH parcel_copy;",
        table = copy.table,
        in_force = regions.current_status,
        moves_table = regions.moves_table,
        regions_table = regions.table,
        roads_table = contract.roads.table,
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
    let parts = connection
        .prepare(&format!(
            "SELECT DISTINCT substr(code, 1, {part_digits}) AS part FROM {bridge} \
             WHERE unit = 'parcel' ORDER BY part"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    connection.execute_batch(&format!(
        "CREATE TABLE {target} (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR, \
           place_code_until VARCHAR);"
    ))?;
    for part in parts {
        ensure!(
            part.bytes().all(|byte| byte.is_ascii_digit()),
            "the bridge holds a parcel code {part}… that is not digits"
        );
        let rule = foundation_publisher_silver::place_id_join::place_ids_sql(
            &foundation_publisher_silver::parcel_nearby_stage::Source::Local,
            &format!("starts_with(code, '{part}')"),
        )?;
        connection.execute_batch(&format!(
            "INSERT INTO {target} SELECT pnu, place_id, place_unit, place_code_until \
             FROM ({rule}) ORDER BY pnu;"
        ))?;
    }
    Ok(())
}

/// Leaves `serving_road_addresses`, the road addresses' current rows at `head` of `scope` (every
/// 시도 when empty), and the macro that reads them (`search_road_addresses`).
fn road_addresses(
    connection: &Connection,
    roads: &RoadCopy,
    head: i64,
    scope: &[String],
) -> anyhow::Result<()> {
    let pinned = table_at(
        &roads.addresses,
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(connection, table_contract(&roads.addresses)?, &pinned)?;
    let in_scope = if scope.is_empty() {
        "TRUE".to_owned()
    } else {
        foundation_shared_kernel::pnu::sidos_range("pnu", scope)
            .with_context(|| format!("{scope:?} is no list of two-digit 시도"))?
    };
    let current = table_contract(&roads.addresses)?
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", roads.addresses))?
        .replace(
            CURRENT_ROWS_COLUMNS,
            "pnu, sigungu_code, road_name, building_main_no, building_sub_no, underground",
        )
        .replace(CURRENT_ROWS_SOURCE, &source)
        .replace(CURRENT_ROWS_FILTER, &in_scope);
    connection.execute_batch(&format!(
        "{roads_sql}\n\
         CREATE OR REPLACE TEMP TABLE serving_road_addresses AS {current};",
        roads_sql = foundation_publisher_silver::search_name_stage::ROADS_SQL,
    ))?;
    Ok(())
}

/// The engine's search-only key over the index: made once with the contract's uid, found after.
async fn search_key(client: &Client, contract: &IndexContract) -> anyhow::Result<String> {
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
async fn finished(client: &Client, task: TaskInfo, what: &str) -> anyhow::Result<()> {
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

/// Adds `documents` to `index` in the contract's batches.
async fn add(
    client: &Client,
    index: &Index,
    documents: &[NameDocument],
    contract: &IndexContract,
) -> anyhow::Result<()> {
    for batch in documents.chunks(contract.batch_documents.max(1)) {
        let task = index
            .add_or_replace(batch, Some(&contract.primary_key))
            .await
            .context("the search engine refused a batch of names")?;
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

/// The run's reading of the table at `head`: the newest `version_seq`, the plan against `held`
/// and how many current names the scope has.
fn plan(
    contract: &IndexContract,
    head: i64,
    scope: &[String],
    held: Option<&SyncState>,
    work: &Path,
    parcel_copy: Option<(&Path, CopyHeads)>,
) -> anyhow::Result<(i64, Plan, usize, Option<usize>)> {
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
    let parcels = parcel_copy
        .map(|(path, heads)| write_parcel_copy(connection, contract, heads, scope, path))
        .transpose()?;
    Ok((head_seq, plan, expected, parcels))
}

/// Builds the next index from `current` and swaps it in: the served index is never empty.
async fn rebuild(
    client: &Client,
    contract: &IndexContract,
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
    finished(
        client,
        next.set_settings(&contract.settings).await?,
        "the settings",
    )
    .await?;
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

/// Runs one sync (`sync-search-names`).
///
/// # Errors
/// A setting is missing or malformed, the table or the engine cannot be read or written, or the
/// index then holds another count than the table's current rows.
pub async fn run() -> anyhow::Result<()> {
    let contract: IndexContract = serde_json::from_str(INDEX_CONTRACT)
        .context("config/search-index.contract.json is not the index's shape")?;
    let scope = scope_from(settings::one(SIDO_ENV)?.as_deref())?;
    let client = Client::new(
        settings::required(URL_ENV)?,
        Some(settings::required(KEY_ENV)?),
    )
    .context("the search engine's address is not usable")?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let table = foundation_publisher_core::lakehouse_catalog::contract_table(&contract.table)?;
    let Some(head) = catalog
        .load_input_pin(table)
        .await?
        .with_context(|| format!("{} does not exist", contract.table))?
    else {
        println!(
            "search-sync {} holds no snapshot yet: nothing to index",
            contract.table
        );
        foundation_publisher_core::pipes::outcome("unchanged", Some(&json!({"head": null})));
        return Ok(());
    };
    // A record without its index (a new disk) is no record; nor is one under a code change, since the
    // index records no code version (code_change::whole), and the copy neither.
    let whole = code_change::whole(code_change::rebuild()?.as_deref());
    let held = if whole {
        None
    } else if client.get_index(&contract.index).await.is_ok() {
        state(&client, &contract).await
    } else {
        None
    };
    let serving = settings::one(SERVING_DIR_ENV)?.map(PathBuf::from);
    let store = CopyStore::from_env(&scope).await?;
    let record = match &store {
        Some(store) => store.record().await?,
        None => None,
    };
    // The init takes the lane's copy of its scope; it writes none. A scope with no copy yet (a new
    // one) is answered from the copy written last under another, until the lane's first run writes
    // its own and redeploys the service. With none at all it fails, so the deployment rolls back and
    // the old task answers (2026-12-22: started without one, places and regions were 503 for hours).
    let taken = match &serving {
        Some(dir) => {
            let store = store.as_ref().with_context(|| {
                format!("the init takes the lane's copy: {COPY_STORE_ENV} is not set")
            })?;
            let held = match record.clone() {
                Some(record) => record,
                None => store.newest_record().await?.with_context(|| {
                    format!(
                        "no scope has a copy under {}: the index lane writes it",
                        store.root
                    )
                })?,
            };
            store
                .take(&held, &dir.join(&contract.serving_files.parcels))
                .await?;
            Some(held.parcels)
        }
        None => None,
    };
    let heads = match (&serving, &store) {
        (None, Some(_)) => Some(CopyHeads {
            registry: copy_pin(&catalog, &contract.parcels.registry, "parcel codes").await?,
            bridge: copy_pin(&catalog, &contract.places.bridge, "places").await?,
            codes: copy_pin(&catalog, &contract.regions.codes, "region moves").await?,
            addresses: copy_pin(&catalog, &contract.roads.addresses, "road addresses").await?,
        }),
        _ => None,
    };
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    // The lane writes the copy when the store's is of other snapshots or a code change asks it whole.
    let copy_path = heads
        .filter(|heads| whole || record.as_ref().is_none_or(|held| held.heads != *heads))
        .map(|_| work.join(&contract.serving_files.parcels));
    let (head_seq, plan, expected, written) = plan(
        &contract,
        head,
        &scope,
        held.as_ref(),
        &work,
        copy_path.as_deref().zip(heads),
    )?;
    let copy = match (&store, &copy_path, written, heads) {
        (Some(store), Some(path), Some(parcels), Some(heads)) => {
            Some(store.publish(path, parcels, heads, record).await?)
        }
        _ => None,
    };
    let parcels = written.or(taken);
    let index = client.index(&contract.index);
    let (mode, upserted, deleted) = match plan {
        Plan::Unchanged => ("unchanged", 0, 0),
        Plan::Delta { current, gone } => {
            finished(
                &client,
                index.set_settings(&contract.settings).await?,
                "the settings",
            )
            .await?;
            add(&client, &index, &current, &contract).await?;
            if !gone.is_empty() {
                finished(
                    &client,
                    index.delete_documents(&gone).await?,
                    "the removed names",
                )
                .await?;
            }
            ("changed", current.len(), gone.len())
        }
        Plan::Rebuild { current } => {
            rebuild(&client, &contract, &current).await?;
            ("rebuilt", current.len(), 0)
        }
    };
    let record = SyncState {
        id: contract.sync_document.clone(),
        version_seq: head_seq,
        snapshot_id: head,
        scope: scope.clone(),
    };
    let task = client
        .index(&contract.sync_index)
        .add_or_replace(&[record], Some("id"))
        .await?;
    finished(&client, task, "the sync record").await?;
    let holds = index.get_stats().await?.number_of_documents;
    ensure!(
        holds == expected,
        "the search index holds {holds} names, {} holds {expected} current names of its scope",
        contract.table
    );
    if let Some(dir) = &serving {
        let key = search_key(&client, &contract).await?;
        std::fs::write(dir.join(&contract.serving_files.search_key), key)
            .with_context(|| format!("failed to leave the search key in {}", dir.display()))?;
    }
    let summary = json!({
        "table": contract.table, "snapshot_id": head, "version_seq": head_seq, "scope": scope,
        "mode": mode, "upserted": upserted, "deleted": deleted, "names": holds, "parcels": parcels,
        "copy": copy,
    });
    println!("search-sync {summary}");
    // A new copy is a change too: Dagster starts the data API's new deployment on it (lane redeploys).
    foundation_publisher_core::pipes::outcome(
        if mode == "unchanged" && copy.is_none() {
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

    #[test]
    fn a_scope_is_sorted_two_digit_sido() -> anyhow::Result<()> {
        assert_eq!(scope_from(Some(" 99, 98,99 "))?, ["98", "99"]);
        assert!(scope_from(None)?.is_empty());
        assert!(scope_from(Some("9a")).is_err());
        Ok(())
    }

    #[test]
    fn a_new_copy_keeps_the_one_before_and_retires_the_one_before_that() {
        let record = |key: &str, previous: Option<&str>| CopyRecord {
            key: key.to_owned(),
            sha256: String::new(),
            bytes: 0,
            parcels: 0,
            heads: CopyHeads {
                registry: 1,
                bridge: 1,
                codes: 1,
                addresses: 1,
            },
            previous: previous.map(str::to_owned),
        };
        assert_eq!(succession(None, "c"), (None, None));
        assert_eq!(
            succession(Some(record("b", Some("a"))), "c"),
            (Some("b".to_owned()), Some("a".to_owned()))
        );
        assert_eq!(
            succession(Some(record("c", Some("b"))), "c"),
            (Some("b".to_owned()), None),
            "the same bytes again retire nothing"
        );
    }

    #[test]
    fn a_scope_without_a_copy_takes_the_record_written_last() {
        let object = |key: &str, at: &str| R2InventoryObject {
            key: key.to_owned(),
            size_bytes: 1,
            e_tag: None,
            last_modified: Some(at.to_owned()),
        };
        let held = [
            object("copies/98/parcels.json", "2099-01-02T00:00:00Z"),
            object("copies/99/parcels.json", "2099-01-03T00:00:00Z"),
            object("copies/99/parcels-ab.duckdb", "2099-01-04T00:00:00Z"),
        ];
        assert_eq!(
            newest_record_key(&held).as_deref(),
            Some("copies/99/parcels.json")
        );
        assert_eq!(
            newest_record_key(&held[2..]),
            None,
            "a copy no record names"
        );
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
                '9800000000', NULL, NULL, NULL, NULL, 2, NULL);",
        )?;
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
