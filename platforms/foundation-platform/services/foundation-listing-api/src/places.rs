//! Where the listed listings are: each place's point and filter attributes, read from the lakehouse.
//!
//! The list reads its listings from the store ([`crate::page`]); a listing's place is its `place_id`, and this
//! holds, by place, the marker point of its parcel's boundary (`marker_point`; its current code in the place registry, the contract's
//! `x-listing.place_registry` at its head, and `place_boundaries` through its current table at its head) and its
//! row of `x-listing.place_attributes` (the row of its `place_id` in that table's current table at its head, the
//! columns the place queryables read). No list waits for the lakehouse: a list takes the places held in memory,
//! and the background brings them along ([`ListingPlaces::keep`]). Every [`EVERY`] it asks the three heads and reads
//! the places a public listing names that are not held, or every one of them again when a head moved. A place found
//! nowhere is held as such until a head moves. A read that fails keeps what is held and is tried again the next
//! round, so a late or missing lakehouse leaves a new listing without a point, never the list slow or empty.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, PoisonError, RwLock},
    time::{Duration, Instant},
};

use anyhow::Context;
use foundation_publisher_core::lakehouse_catalog::{catalog_from_env, contract_table};
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    marker_point::MARKER_POINT_MACRO,
    place_identity_stage::head,
};
use lakehouse_domain::{LakehouseTableContract, TableName};
use lakehouse_infrastructure::{IcebergRestCatalog, SnapshotPin};
use serde_json::Value;
use sqlx::PgPool;

/// How often the background brings the places along: a new listing's point and a place table's commit are seen within
/// this.
const EVERY: Duration = Duration::from_secs(30);
/// How long a starting service waits for its first places before it answers without them.
const AT_START: Duration = Duration::from_secs(10);

/// A public listing and where it is.
pub struct Listed {
    /// Its version's whole document.
    pub document: Value,
    /// Its place's point, `[longitude, latitude]` (EPSG:4326): `None` while its place is unresolved
    /// or its parcel has no boundary.
    pub point: Option<[f64; 2]>,
    /// Its place's filter attributes, an object by column: null while its place has no row.
    pub place: Value,
}

/// One page of the public listings, newest id first.
pub struct Page {
    /// The listings.
    pub listings: Vec<Listed>,
    /// How many public listings the filter and the box keep.
    pub number_matched: u64,
}

/// Where one place is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Located {
    /// The marker point of its parcel's boundary, `[longitude, latitude]`.
    pub point: Option<[f64; 2]>,
    /// Its row of the place attributes, an object by column; null with none.
    pub place: Value,
}

/// The tables a place's point and attributes are read from.
#[derive(Clone)]
struct Tables {
    registry: TableName,
    /// A versioned table: read through its current table.
    boundaries: &'static LakehouseTableContract,
    boundaries_current: TableName,
    /// A versioned table with a `place_id` column: read through its current table.
    attributes: &'static LakehouseTableContract,
    attributes_current: TableName,
    /// The columns of `attributes` the place queryables read.
    columns: Arc<[String]>,
}

/// The heads the held places were read at (the boundaries' and attributes': their current table's snapshot at
/// the parent's head).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Heads {
    registry: Option<i64>,
    boundaries: Option<i64>,
    attributes: Option<i64>,
}

impl Heads {
    /// These heads, each one not had now (a current table a commit behind its parent) as it was in `before`: its
    /// snapshot still answers, and its places keep their point.
    fn or(self, before: Self) -> Self {
        Self {
            registry: self.registry.or(before.registry),
            boundaries: self.boundaries.or(before.boundaries),
            attributes: self.attributes.or(before.attributes),
        }
    }
}

/// The places to read of those `named`: every one when a head moved, else those not in `held`.
fn to_read(
    named: &BTreeSet<String>,
    held: &BTreeMap<String, Located>,
    moved: bool,
) -> BTreeSet<String> {
    named
        .iter()
        .filter(|place| moved || !held.contains_key(*place))
        .cloned()
        .collect()
}

/// The places, and what they were read from.
pub struct ListingPlaces {
    catalog: IcebergRestCatalog,
    read: Arc<LakehouseRead>,
    work: PathBuf,
    tables: Tables,
    held: RwLock<Held>,
}

#[derive(Clone, Default)]
struct Held {
    heads: Heads,
    places: BTreeMap<String, Located>,
}

impl ListingPlaces {
    /// The places from the environment: the catalog principal's client and a working directory.
    ///
    /// # Errors
    /// A catalog setting is missing, the catalog refuses the client, or the contract names no place
    /// tables.
    pub async fn from_env(work: PathBuf) -> anyhow::Result<Self> {
        let contract = crate::schema()?;
        let table = |field: &str| {
            contract["x-listing"][field]
                .as_str()
                .with_context(|| format!("config/listing.contract.json has no x-listing.{field}"))
                .and_then(contract_table)
        };
        let boundaries = table("place_boundaries")?;
        let boundaries = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
            boundaries.as_str(),
        )
        .with_context(|| format!("{boundaries} has no contract"))?;
        let boundaries_current = boundaries
            .current_table()
            .with_context(|| format!("{} keeps no current table", boundaries.table_name))?
            .table_name;
        let attributes = table("place_attributes")?;
        let attributes = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
            attributes.as_str(),
        )
        .with_context(|| format!("{attributes} has no contract"))?;
        let attributes_current = attributes
            .current_table()
            .with_context(|| format!("{} keeps no current table", attributes.table_name))?
            .table_name;
        let columns = crate::filter::Queryables::from_contract(&contract)?
            .place_columns()
            .into_iter()
            .map(str::to_owned)
            .collect();
        Ok(Self {
            tables: Tables {
                registry: table("place_registry")?,
                boundaries,
                boundaries_current,
                attributes,
                attributes_current,
                columns,
            },
            catalog: catalog_from_env().await?,
            read: Arc::new(LakehouseRead::from_env()?),
            work,
            held: RwLock::default(),
        })
    }

    /// Where each of `wanted` is, as held: a place not read yet is left out.
    pub fn of(&self, wanted: &BTreeSet<String>) -> BTreeMap<String, Located> {
        let held = self.held.read().unwrap_or_else(PoisonError::into_inner);
        wanted
            .iter()
            .filter_map(|place| Some((place.clone(), held.places.get(place)?.clone())))
            .collect()
    }

    /// Reads the places the listings of `pool` name, waiting at most [`AT_START`], then keeps them in the background.
    pub async fn keep(self: Arc<Self>, pool: PgPool) {
        let first = tokio::spawn({
            let (places, pool) = (Arc::clone(&self), pool.clone());
            async move { places.bring_along(&pool).await }
        });
        if tokio::time::timeout(AT_START, first).await.is_err() {
            tracing::warn!(
                "the first places are still being read: until then no listing has a point"
            );
        }
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(EVERY).await;
                self.bring_along(&pool).await;
            }
        });
    }

    /// One round ([`Self::read_what_moved`]); a failure keeps what is held.
    async fn bring_along(&self, pool: &PgPool) {
        if let Err(error) = self.read_what_moved(pool).await {
            tracing::warn!(
                error = format!("{error:#}"),
                "the places were not read: the ones held answer"
            );
        }
    }

    /// Reads the places a public listing names that are not held, or all of them when a head moved.
    async fn read_what_moved(&self, pool: &PgPool) -> anyhow::Result<()> {
        let named: BTreeSet<String> = sqlx::query_scalar::<_, String>(&format!(
            "SELECT DISTINCT place_id::text FROM ({}) AS shown WHERE place_id IS NOT NULL",
            crate::shown("listing.listing_version", "")
        ))
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        let held = self
            .held
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let heads = self.heads().await?.or(held.heads);
        let moved = heads != held.heads;
        let wanted = to_read(&named, &held.places, moved);
        if wanted.is_empty() {
            return Ok(());
        }
        let started = Instant::now();
        let mut found = tokio::task::spawn_blocking({
            let (read, work, tables, wanted) = (
                Arc::clone(&self.read),
                self.work.clone(),
                self.tables.clone(),
                wanted.clone(),
            );
            move || located(&read, &work, heads, &tables, &wanted)
        })
        .await??;
        let mut places = if moved { BTreeMap::new() } else { held.places };
        let read = wanted.len();
        for place in wanted {
            let at = found.remove(&place).unwrap_or_default();
            places.insert(place, at);
        }
        tracing::info!(
            read,
            moved,
            with_point = places.values().filter(|at| at.point.is_some()).count(),
            held = places.len(),
            millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "the listings' places were read"
        );
        *self.held.write().unwrap_or_else(PoisonError::into_inner) = Held { heads, places };
        Ok(())
    }

    /// The three heads now.
    async fn heads(&self) -> anyhow::Result<Heads> {
        Ok(Heads {
            registry: head(&self.catalog, self.tables.registry).await?,
            boundaries: match head(&self.catalog, self.tables.boundaries.table_name).await? {
                Some(pin) => {
                    self.catalog
                        .load_current_pin(self.tables.boundaries, pin)
                        .await?
                }
                None => None,
            },
            attributes: match head(&self.catalog, self.tables.attributes.table_name).await? {
                Some(pin) => {
                    self.catalog
                        .load_current_pin(self.tables.attributes, pin)
                        .await?
                }
                None => None,
            },
        })
    }
}

/// Whether `[x, y]` is in `[west, south, east, north]`, edges included.
pub fn within([x, y]: [f64; 2], [west, south, east, north]: [f64; 4]) -> bool {
    (west..=east).contains(&x) && (south..=north).contains(&y)
}

/// Where each of `wanted` is at `heads`: its point and its attributes row, a place with neither left out.
fn located(
    read: &LakehouseRead,
    work: &std::path::Path,
    heads: Heads,
    tables: &Tables,
    wanted: &BTreeSet<String>,
) -> anyhow::Result<BTreeMap<String, Located>> {
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, read)?;
    let connection = stage.connection();
    want(connection, wanted.iter().map(String::as_str))?;
    let points = if let (Some(registry), Some(boundaries)) = (heads.registry, heads.boundaries) {
        points(
            connection,
            (tables.registry, registry),
            (tables.boundaries_current, boundaries),
        )?
    } else {
        tracing::warn!(
            "current-table-unbuilt {} or no place registry snapshot: no listing has a point",
            tables.boundaries.table_name
        );
        BTreeMap::new()
    };
    let mut found: BTreeMap<String, Located> = match heads.attributes {
        Some(head) => place_rows(connection, tables, head)?
            .into_iter()
            .map(|(place, row)| {
                (
                    place,
                    Located {
                        point: None,
                        place: row,
                    },
                )
            })
            .collect(),
        None => BTreeMap::new(),
    };
    for (place, point) in points {
        found.entry(place).or_default().point = Some(point);
    }
    Ok(found)
}

/// The listings' places, as the temp table `wanted` the reads below join.
fn want<'a>(connection: &Connection, places: impl Iterator<Item = &'a str>) -> anyhow::Result<()> {
    connection.execute_batch("CREATE OR REPLACE TEMP TABLE wanted (place_id VARCHAR)")?;
    let mut insert = connection.prepare("INSERT INTO wanted VALUES (?)")?;
    // A place twice is harmless: the reads below are DISTINCT or keyed by place.
    for place in places {
        insert.execute([place])?;
    }
    Ok(())
}

/// The row of each wanted place in the place attributes' current table at `head`, as an object of
/// the queryables' columns.
fn place_rows(
    connection: &Connection,
    tables: &Tables,
    head: i64,
) -> anyhow::Result<BTreeMap<String, Value>> {
    let table = tables.attributes_current;
    let current = table_at(table.as_str(), SnapshotPin::head(head))?;
    let mut statement = connection.prepare(&format!(
        "SELECT CAST(place_id AS VARCHAR), to_json(c)::VARCHAR FROM (SELECT place_id, {columns} \
         FROM {current} WHERE CAST(place_id AS VARCHAR) IN (SELECT place_id FROM wanted)) c",
        columns = tables.columns.join(", "),
    ))?;
    let rows: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    rows.into_iter()
        .map(|(place, json)| {
            let row = serde_json::from_str(&json)
                .with_context(|| format!("a {table} row is not JSON"))?;
            Ok((place, row))
        })
        .collect()
}

/// The point of each wanted place whose current code is a parcel with a boundary: the marker point of the
/// boundary at the `boundaries` head, through the registry at its head.
fn points(
    connection: &Connection,
    (registry, registry_head): (TableName, i64),
    (boundaries, boundaries_head): (TableName, i64),
) -> anyhow::Result<BTreeMap<String, [f64; 2]>> {
    let registry = table_at(registry.as_str(), SnapshotPin::head(registry_head))?;
    let mut statement = connection.prepare(&format!(
        "SELECT DISTINCT r.place_id, r.current_code FROM {registry} r JOIN wanted w USING (place_id) \
         WHERE r.unit = 'parcel' AND r.status = 'current' AND r.current_code IS NOT NULL"
    ))?;
    let codes: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    // Constants, so the scan reads only the row groups (sorted by pnu) that hold them; only a
    // canonical PNU (digits alone) goes into the statement.
    let pnus: BTreeSet<&str> = codes
        .iter()
        .map(|(_, code)| code.as_str())
        .filter(|code| foundation_shared_kernel::pnu::is_pnu(code))
        .collect();
    if pnus.is_empty() {
        return Ok(BTreeMap::new());
    }
    let listed = pnus
        .iter()
        .map(|pnu| format!("'{pnu}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let boundaries = table_at(boundaries.as_str(), SnapshotPin::head(boundaries_head))?;
    connection.execute_batch(MARKER_POINT_MACRO)?;
    let mut statement = connection.prepare(&format!(
        "SELECT pnu, ST_X(marker), ST_Y(marker) FROM (SELECT pnu, \
         marker_point(ST_GeomFromWKB(geometry_wkb)) AS marker FROM {boundaries} \
         WHERE pnu IN ({listed})) WHERE marker IS NOT NULL"
    ))?;
    let markers: BTreeMap<String, [f64; 2]> = statement
        .query_map([], |row| Ok((row.get(0)?, [row.get(1)?, row.get(2)?])))?
        .collect::<Result<_, _>>()?;
    Ok(codes
        .into_iter()
        .filter_map(|(place, code)| markers.get(&code).map(|marker| (place, *marker)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_place_not_held_is_read_until_a_head_moves() {
        let named = BTreeSet::from(["a".to_owned(), "b".to_owned()]);
        let held = BTreeMap::from([("a".to_owned(), Located::default())]);
        assert_eq!(
            to_read(&named, &held, false),
            BTreeSet::from(["b".to_owned()])
        );
        assert_eq!(to_read(&named, &held, true), named);
    }

    #[test]
    fn a_head_not_had_now_stays_the_one_before() {
        let before = Heads {
            registry: Some(1),
            boundaries: Some(2),
            attributes: None,
        };
        let now = Heads {
            registry: Some(3),
            boundaries: None,
            attributes: None,
        };
        assert_eq!(
            now.or(before),
            Heads {
                registry: Some(3),
                boundaries: Some(2),
                attributes: None,
            }
        );
    }
}
