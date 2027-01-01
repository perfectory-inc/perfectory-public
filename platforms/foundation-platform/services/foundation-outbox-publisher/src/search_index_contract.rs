//! `config/search-index.contract.json` and the work store its files lie in: what the lanes that write the data API's files
//! share. A lane that only reads these counts none of the rules the search index's own lane applies (`code_versions.py`).

use anyhow::{ensure, Context};
use foundation_outbox::object_storage::{ServingFileKind, ServingFileStore, WorkStoreSettings};
use foundation_publisher_core::acceptance_gates;
use foundation_shared_kernel::settings;
use meilisearch_sdk::settings::Settings;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::gold_versions_support::{fewest_rows, max_row_loss_fraction_of, ROW_LOSS_GATE};

/// The index's one declaration.
const INDEX_CONTRACT: &str = include_str!("../../../config/search-index.contract.json");
/// Where the run's `DuckDB` stage lives; unset: the system's temporary directory.
pub const WORK_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_WORK_DIR";
/// The work store the lane leaves the copy in (contract `collect.work_store.bucket`).
const COPY_STORE_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_STORE";
/// The work store's Region.
const COPY_REGION_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_REGION";
/// The prefix of the copies in it (contract `data_api.copy_prefix`), one `<scope>/` under it each.
const COPY_PREFIX_ENV: &str = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_PREFIX";

/// `config/search-index.contract.json`.
#[derive(Debug, Deserialize)]
pub struct IndexContract {
    pub table: String,
    pub index: String,
    pub next_index: String,
    pub sync_index: String,
    pub sync_document: String,
    pub primary_key: String,
    pub batch_documents: usize,
    pub search_only_uid: String,
    /// The indexes that key may ask: the names' of every edition.
    pub search_only_indexes: String,
    pub serving_files: ServingFiles,
    pub parcels: ParcelCopy,
    pub places: PlaceCopy,
    pub regions: RegionCopy,
    pub roads: RoadCopy,
    pub complexes: ComplexCopy,
    pub deals_by_year: DealYears,
    pub nearby: NearbyCopy,
    pub factory_points: FactoryPoints,
    pub settings: Settings,
}

/// What the data API's task calls the files the lanes write whole.
#[derive(Debug, Deserialize)]
pub struct ServingFiles {
    pub parcels: String,
    pub nearby: String,
    pub factory_points: String,
}

/// Which registry rows the parcel copy holds, the table their points are read from, and its table.
#[derive(Debug, Deserialize)]
pub struct ParcelCopy {
    pub registry: String,
    pub unit: String,
    pub status: String,
    pub markers: String,
    pub table: String,
}

/// The registry tables the copy also holds for the place routes: every place's current row of the
/// scope and every version the registry appended (its code history), and every parcel code's place
/// as the one PNU-to-place rule gives it over the bridge (`place_id_join::place_ids_sql`), with the
/// other codes of the 동 those codes are of (`place_door::other_codes_sql`).
#[derive(Debug, Deserialize)]
pub struct PlaceCopy {
    pub current_table: String,
    pub versions_table: String,
    pub bridge: String,
    pub codes_table: String,
    pub other_codes_table: String,
}

/// The regions the copy holds: the index table's region names nationwide, less the
/// codes the code-current read model (SSOT item 1) says moved, and those moves.
#[derive(Debug, Deserialize)]
pub struct RegionCopy {
    pub kind: String,
    pub codes: String,
    pub current_status: String,
    pub table: String,
    pub moves_table: String,
}

/// The building numbers of the roads the index names: the road address table they are read from,
/// and the copy's table.
#[derive(Debug, Deserialize)]
pub struct RoadCopy {
    pub addresses: String,
    pub table: String,
}

/// The complexes' boundary table, the tables that say where each is (its address, the names of the 법정동, the factories
/// registered in it), and the copy's tables of its edges and of its 법정동.
#[derive(Debug, Deserialize)]
pub struct ComplexCopy {
    pub shapes: String,
    pub profiles: String,
    pub dongs: String,
    pub factories: String,
    pub table: String,
    pub regions_table: String,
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
    pub points_table: String,
    pub regions_table: String,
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
        "the files would hold {} (the acceptance gate {ROW_LOSS_GATE}): none was left, the last ones serve",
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

/// The 시도 that the setting `name` gives as `value`, sorted; empty for every 시도.
///
/// # Errors
/// It names something that is not a 시도.
pub fn scope_from(name: &str, value: Option<&str>) -> anyhow::Result<Vec<String>> {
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
            "{name}: {sido:?} is not a 시도 (two digits)"
        );
    }
    scope.sort();
    scope.dedup();
    Ok(scope)
}

/// The acceptance gate the copy's parcels are held to: the share of a 시도's that have no point.
const POINT_GATE: &str = "search_parcel_point";

/// Refuses parcels when more of a 시도's have no point than the gate [`POINT_GATE`] admits. `counted` says of each how many
/// have none, and how many there are.
///
/// # Errors
/// A 시도 is past the gate's bound, or the bound is unreadable.
#[allow(clippy::cast_precision_loss)] // counts far below 2^52
pub fn points_are_held<'a>(
    counted: impl IntoIterator<Item = (&'a str, u64, u64)>,
) -> anyhow::Result<()> {
    let bound = acceptance_gates::threshold(POINT_GATE, "parcels_without_a_point")?;
    let refused = counted
        .into_iter()
        .filter(|(_, missing, _)| *missing > 0)
        .map(|(sido, missing, all)| (sido, missing, missing as f64 / all as f64))
        .filter(|(_, _, share)| !bound.admits(*share))
        .map(|(sido, missing, share)| format!("{missing} parcels of 시도 {sido} ({share:.4})"))
        .collect::<Vec<_>>();
    ensure!(
        refused.is_empty(),
        "no point is held for {} (the acceptance gate {POINT_GATE} admits a share {bound}): the last ones serve; build \
         the markers again first (gold_parcel_marker_versions_build), a parcel newer than their last build has none",
        refused.join(", ")
    );
    Ok(())
}
