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
//! It leaves the data API's task the engine's snapshot in the work store, one per scope, which does not take the last one's
//! place with fewer names than the acceptance gate of a table's lost rows admits ([`beside_the_last`]).
//!
//! The customers' edition it gives the small tables the search and the map are answered from ([`tables`]), when it runs for
//! the whole nation.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use foundation_outbox::object_storage::{names_snapshot, NamesAbout, SaidNames};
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
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    gold_versions_support::contract as table_contract,
    search_engine::OwnEngine,
    search_index_contract::{
        beside_the_last, index_contract, points_are_held, scope_from, serving_store, IndexContract,
        WORK_ENV,
    },
    search_said_names::{said_names, Region},
};

/// The engine image the data API's task runs (contract `data_api.engine_image`): the run builds the names on an engine
/// of its own of that release and leaves its snapshot in the work store.
pub const ENGINE_IMAGE_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_ENGINE_IMAGE";
/// The engine's key that may write documents and settings.
const KEY_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_API_KEY";
/// The 시도 the index holds, two digits each, comma-separated; unset: every 시도.
const SIDO_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_SIDO";
/// How long one engine task may take before the run gives up.
const TASK_TIMEOUT: Duration = Duration::from_secs(600);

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

/// Refuses the parcels of `table` when more of a 시도's have no point than the gate of points admits.
fn parcels_have_points(connection: &Connection, table: &str) -> anyhow::Result<()> {
    let counted = connection
        .prepare(&format!(
            "SELECT left(pnu, {PLACE_PART_DIGITS}), count(*) FILTER (lat IS NULL)::UBIGINT, count(*)::UBIGINT \
             FROM {table} GROUP BY 1 ORDER BY 1"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<Vec<(String, u64, u64)>, _>>()?;
    let counted = counted.iter();
    points_are_held(counted.map(|(sido, missing, all)| (sido.as_str(), *missing, *all)))
}

/// Digits of a code that make one part of a nation: a 시도. A window over the nation's codes at once ran out of 15.2 GiB (runs 5ec36462, 93f71378, 2026-12-22); a statement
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

/// The engine's search-only key over the names' index: made once with the contract's uid, found after.
pub async fn search_key(client: &Client, contract: &IndexContract) -> anyhow::Result<String> {
    if let Ok(key) = client.get_key(&contract.search_only_uid).await {
        if key.indexes == [contract.index.as_str()] {
            return Ok(key.key);
        }
        // The indexes of a key cannot be changed; the one made next with its uid is the same to who holds it.
        client.delete_key(&key).await?;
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
    Ok(Reading {
        version_seq: head_seq,
        plan,
        names: expected,
        said,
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

/// Brings the engine's index of `scope` from `held` to the table at `head`. Returns what the index holds.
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
) -> anyhow::Result<Filled> {
    let Reading {
        version_seq,
        plan,
        names: expected,
        said,
    } = plan(contract, head, scope, held, work)?;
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
    Ok(Filled {
        mode,
        upserted,
        deleted,
        names,
        version_seq,
    })
}

/// The 시도 the run's setting names; none for every one.
///
/// # Errors
/// The setting is blank or names something that is not a 시도.
fn run_scope() -> anyhow::Result<Vec<String>> {
    scope_from(SIDO_ENV, settings::one(SIDO_ENV)?.as_deref())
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
        foundation_publisher_core::pipes::not_ready(&format!(
            "{} holds no rows yet",
            contract.table
        ));
        foundation_publisher_core::pipes::outcome("waiting", Some(&json!({"head": null})));
        return Ok(());
    };
    // A run under a code change builds the index whole: it records no code version (code_change::whole).
    let whole = code_change::whole(code_change::rebuild()?.as_deref());
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let mut told = json!({});
    if scope.is_empty() {
        told = match tables::give(&catalog, &contract, &work).await? {
            Ok(told) => told,
            Err(not_yet) => {
                not_yet.say();
                return Ok(());
            }
        };
    }
    let engine_image = settings::required(ENGINE_IMAGE_ENV)?;
    let snapshots = serving_store::<NamesAbout>(&scope, names_snapshot(&engine_image)?).await?;
    let last = snapshots.record().await?;
    let home = work.join("engine");
    std::fs::create_dir_all(&home)?;
    // A new engine release takes the names over from the release before's, as a task does.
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
    let filled = fill(&client, &contract, &scope, head, held.as_ref(), &work).await?;
    // Before it is left: the data API starts from the newest it finds.
    let beside = beside_the_last(&[(
        "names",
        contract.table.as_str(),
        filled.names,
        last.as_ref().map(|last| last.about.names),
    )])?;
    // The snapshot the tasks start from, with the search-only key in it: a new one when the names or the settings
    // may have moved, and the first of an engine release.
    let snapshot = if filled.mode != "unchanged" || last.is_none() {
        search_key(&client, &contract).await?;
        let said = client.index(&contract.index).get_synonyms().await?;
        finished(&client, client.create_snapshot().await?, "the snapshot").await?;
        let about = NamesAbout {
            version_seq: filled.version_seq,
            snapshot_id: head,
            names: filled.names,
            said: said.into_iter().collect(),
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
    let summary = json!({
        "table": contract.table, "index": contract.index, "snapshot_id": head, "version_seq": filled.version_seq, "scope": scope,
        "mode": filled.mode, "upserted": filled.upserted, "deleted": filled.deleted, "names": filled.names,
        "beside_the_last": beside, "snapshot": snapshot, "edition": told,
    });
    println!("search-sync {summary}");
    // Changed names start the data API's new deployment (lane redeploys).
    foundation_publisher_core::pipes::outcome(
        if snapshot.is_none() && told == json!({}) {
            "unchanged"
        } else {
            "changed"
        },
        Some(&summary),
    );
    Ok(())
}

pub mod complexes;
pub mod tables;
#[cfg(test)]
mod tests;
