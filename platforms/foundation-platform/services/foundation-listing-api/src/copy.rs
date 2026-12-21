//! The lakehouse copy the list reads (lists and counts read the lakehouse, slice 5).
//!
//! The public rows of `silver.listing_version` ([`crate::shown`] over the table at its head), read through a
//! `DuckDB` stage the service opens with its own catalog principal and held as documents, newest id first, for the
//! filter to judge, each with its place's point: its `place_id`'s current code in the place registry and the
//! centre of that parcel's boundary (the contract's `x-listing.place_registry` at its head and `place_boundaries`
//! through its current table at its head), and with its place's row of `x-listing.place_attributes` (the row of
//! its `place_id` in that table's current table at its head, the columns the place queryables read). A list asks
//! the catalog for the four heads at most once every [`CHECKED_FOR`] and builds the copy again when one moved, so
//! a version the load lane appended is listed within that much of its commit.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context;
use foundation_publisher_core::lakehouse_catalog::{catalog_from_env, contract_table};
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    place_identity_stage::head,
};
use lakehouse_domain::{LakehouseTableContract, TableName, SILVER_LISTING_VERSION};
use lakehouse_infrastructure::{IcebergRestCatalog, SnapshotPin};
use serde_json::Value;

use crate::filter::Filter;

/// How long a head the catalog answered is trusted: a list sees the lane's commit within this.
const CHECKED_FOR: Duration = Duration::from_secs(30);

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
    pub listings: Vec<Arc<Listed>>,
    /// How many public listings the filter and the box keep.
    pub number_matched: u64,
}

/// The tables a listing's point and place attributes are read from.
#[derive(Clone)]
struct Places {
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

/// The heads a copy was built at (the boundaries': its current table's snapshot at the parent's head).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Heads {
    listings: Option<i64>,
    registry: Option<i64>,
    boundaries: Option<i64>,
    attributes: Option<i64>,
}

/// The copy, and what it was built from.
pub struct ListingCopy {
    catalog: IcebergRestCatalog,
    read: Arc<LakehouseRead>,
    work: PathBuf,
    places: Places,
    held: tokio::sync::Mutex<Held>,
}

#[derive(Default)]
struct Held {
    heads: Option<Heads>,
    checked: Option<Instant>,
    listings: Arc<[Arc<Listed>]>,
}

impl ListingCopy {
    /// The copy from the environment: the catalog principal's client and a working directory.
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
            places: Places {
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
            held: tokio::sync::Mutex::default(),
        })
    }

    /// The public listings `audience` sees that `filter` keeps whose point is in `bbox` (west, south, east,
    /// north), after `after` (an id), at most `limit` of them.
    ///
    /// # Errors
    /// The catalog or a table cannot be read.
    pub async fn page(
        &self,
        audience: crate::Audience,
        after: Option<&str>,
        limit: u32,
        filter: Option<&Filter>,
        bbox: Option<[f64; 4]>,
    ) -> anyhow::Result<Page> {
        let listings = self.fresh().await?;
        // shortcut: [scale-ledger S37] the filter judges every public listing in memory, until there are too many for
        // that (then the same filter is served as SQL and tiles).
        let kept: Vec<&Arc<Listed>> = listings
            .iter()
            .filter(|listed| audience.sees(&listed.document))
            .filter(|listed| {
                filter.is_none_or(|filter| filter.keeps(&listed.document, &listed.place))
            })
            .filter(|listed| {
                bbox.is_none_or(|bbox| listed.point.is_some_and(|at| within(at, bbox)))
            })
            .collect();
        Ok(Page {
            number_matched: kept.len() as u64,
            listings: kept
                .into_iter()
                .filter(|listed| {
                    after.is_none_or(|after| listed.document["listing_id"].as_str() < Some(after))
                })
                .take(limit as usize)
                .cloned()
                .collect(),
        })
    }

    /// The listings at the heads, read again when one moved; none while the listing table has no
    /// snapshot.
    async fn fresh(&self) -> anyhow::Result<Arc<[Arc<Listed>]>> {
        let mut held = self.held.lock().await;
        if held.checked.is_some_and(|at| at.elapsed() < CHECKED_FOR) {
            return Ok(Arc::clone(&held.listings));
        }
        let heads = Heads {
            listings: head(&self.catalog, SILVER_LISTING_VERSION.table_name).await?,
            registry: head(&self.catalog, self.places.registry).await?,
            boundaries: match head(&self.catalog, self.places.boundaries.table_name).await? {
                Some(pin) => {
                    self.catalog
                        .load_current_pin(self.places.boundaries, pin)
                        .await?
                }
                None => None,
            },
            attributes: match head(&self.catalog, self.places.attributes.table_name).await? {
                Some(pin) => {
                    self.catalog
                        .load_current_pin(self.places.attributes, pin)
                        .await?
                }
                None => None,
            },
        };
        if held.heads != Some(heads) {
            held.listings = if heads.listings.is_some() {
                let (read, work, places) = (
                    Arc::clone(&self.read),
                    self.work.clone(),
                    self.places.clone(),
                );
                tokio::task::spawn_blocking(move || build(&read, &work, heads, &places)).await??
            } else {
                Arc::default()
            };
            held.heads = Some(heads);
        }
        held.checked = Some(Instant::now());
        Ok(Arc::clone(&held.listings))
    }
}

/// Whether `[x, y]` is in `[west, south, east, north]`, edges included.
fn within([x, y]: [f64; 2], [west, south, east, north]: [f64; 4]) -> bool {
    (west..=east).contains(&x) && (south..=north).contains(&y)
}

/// The public listings at `heads`, newest id first, each with its point.
fn build(
    read: &LakehouseRead,
    work: &std::path::Path,
    heads: Heads,
    places: &Places,
) -> anyhow::Result<Arc<[Arc<Listed>]>> {
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, read)?;
    let connection = stage.connection();
    let Some(listings) = heads.listings else {
        return Ok(Arc::default());
    };
    let versions = table_at(
        SILVER_LISTING_VERSION.table_name.as_str(),
        SnapshotPin::head(listings),
    )?;
    let mut statement = connection
        .prepare(&format!(
            "SELECT listing_json, CAST(place_id AS VARCHAR) FROM ({}) \
             ORDER BY CAST(listing_id AS VARCHAR) DESC",
            crate::shown(&newest_loads(&versions), "")
        ))
        .context("the listing copy did not build")?;
    let rows: Vec<(String, Option<String>)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    want(
        connection,
        rows.iter().filter_map(|(_, place)| place.as_deref()),
    )?;
    let located = if let (Some(registry), Some(boundaries)) = (heads.registry, heads.boundaries) {
        points(
            connection,
            (places.registry, registry),
            (places.boundaries_current, boundaries),
        )?
    } else {
        tracing::warn!(
            "current-table-unbuilt {} or no place registry snapshot: no listing has a point",
            places.boundaries.table_name
        );
        BTreeMap::new()
    };
    let attributes = match heads.attributes {
        Some(head) => place_rows(connection, places, head)?,
        None => BTreeMap::new(),
    };
    rows.into_iter()
        .map(|(json, place)| {
            Ok(Arc::new(Listed {
                document: serde_json::from_str(&json).context("a listing_json is not JSON")?,
                point: place.as_ref().and_then(|place| located.get(place).copied()),
                place: place
                    .and_then(|place| attributes.get(&place).cloned())
                    .unwrap_or(Value::Null),
            }))
        })
        .collect()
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
    places: &Places,
    head: i64,
) -> anyhow::Result<BTreeMap<String, Value>> {
    let table = places.attributes_current;
    let current = table_at(table.as_str(), SnapshotPin::head(head))?;
    let mut statement = connection.prepare(&format!(
        "SELECT CAST(place_id AS VARCHAR), to_json(c)::VARCHAR FROM (SELECT place_id, {columns} \
         FROM {current} WHERE CAST(place_id AS VARCHAR) IN (SELECT place_id FROM wanted)) c",
        columns = places.columns.join(", "),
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

/// The point of each wanted place whose current code is a parcel with a boundary: the centre of the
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
    // Constants, so the scan reads only the row groups (sorted by pnu) that hold them; a PNU is 19
    // digits, and nothing else goes into the statement.
    let pnus: BTreeSet<&str> = codes
        .iter()
        .map(|(_, code)| code.as_str())
        .filter(|code| code.len() == 19 && code.bytes().all(|byte| byte.is_ascii_digit()))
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
    let mut statement = connection.prepare(&format!(
        "SELECT pnu, ST_X(centre), ST_Y(centre) FROM (SELECT pnu, \
         ST_Centroid(ST_GeomFromWKB(geometry_wkb)) AS centre FROM {boundaries} \
         WHERE pnu IN ({listed}))"
    ))?;
    let centres: BTreeMap<String, [f64; 2]> = statement
        .query_map([], |row| Ok((row.get(0)?, [row.get(1)?, row.get(2)?])))?
        .collect::<Result<_, _>>()?;
    Ok(codes
        .into_iter()
        .filter_map(|(place, code)| centres.get(&code).map(|centre| (place, *centre)))
        .collect())
}

/// Each version's newest load of `versions`: a code change loads every version once more, under its
/// own batch, and the newest load is the version.
fn newest_loads(versions: &str) -> String {
    format!(
        "(SELECT * FROM {versions} QUALIFY row_number() OVER (PARTITION BY listing_id, version \
         ORDER BY ingested_at_utc DESC, export_batch_id DESC) = 1)"
    )
}

#[cfg(test)]
mod tests {
    use foundation_publisher_silver::duckdb::Connection;

    /// The public rule on `DuckDB`, as the copy runs it: a draft never hides a published version,
    /// a close does, and a listing published again shows its newest.
    #[test]
    fn the_copy_shows_what_the_public_sees() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE versions AS SELECT * FROM (VALUES
                ('a', 1, 'published'), ('a', 2, 'draft'),
                ('b', 1, 'published'), ('b', 2, 'closed'),
                ('c', 1, 'closed'), ('c', 2, 'published'), ('c', 3, 'published'),
                ('d', 1, 'draft'),
                ('e', 1, 'published'), ('e', 2, 'paused'),
                ('f', 1, 'published'), ('f', 2, 'paused'), ('f', 3, 'published')
            ) AS v(listing_id, version, status)",
        )?;
        let mut statement = connection.prepare(&format!(
            "SELECT listing_id, version FROM ({}) ORDER BY listing_id",
            crate::shown("versions", "")
        ))?;
        let shown = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            shown,
            [
                ("a".to_owned(), 1),
                ("c".to_owned(), 3),
                ("f".to_owned(), 3)
            ]
        );
        Ok(())
    }

    /// A version loaded again under a code change is read as its newest load only.
    #[test]
    fn a_version_loaded_again_reads_as_its_newest_load() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE versions AS SELECT * FROM (VALUES
                ('a', 1, 'published', 'old', TIMESTAMPTZ '2099-01-01 00:00:00+00', 'b1'),
                ('a', 1, 'published', 'new', TIMESTAMPTZ '2099-01-02 00:00:00+00', 'b2')
            ) AS v(listing_id, version, status, place_id, ingested_at_utc, export_batch_id)",
        )?;
        let places = connection
            .prepare(&format!(
                "SELECT place_id FROM ({})",
                crate::shown(&super::newest_loads("versions"), "")
            ))?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(places, ["new"]);
        Ok(())
    }
}
