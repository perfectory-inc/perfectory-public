//! The parcel nearby kind's Gold in `DuckDB` inside the publisher.
//!
//! It runs on the shared Gold versions driver
//! (`kind_versions_build`).
//!
//! What is near each served parcel, from its boundary's centroid: the nearest 공항, 철도역,
//! 도시철도역, 초중등학교 and 대학 with the distance on the WGS84 spheroid, the 상가(상권) stores in the
//! H3 cells within [`STORE_H3_RING`] rings of the parcel's cell, and the 고속도로 출입시설 of its
//! 시군구. It was the Spark job `parcel_nearby_silver_to_gold.py` (Sedona `ST_KNN`, k = 1), which
//! never committed: four national builds ran to the 160-minute unit bound (2026-11-12..13). Judged on
//! 경기 (5,208,587 parcels) against that job on the same pins: no parcel on one side only, every
//! differing value either nearer here (at most 216 m) or an equal-distance tie Sedona broke
//! arbitrarily, nearer in Spark never. The owner chose this result (2026-11-12) and its tie rule: the nearest by distance, then the facility's `row_key`
//! (`nearest.sql`).
//!
//! What the lane gives the shared driver ([`NEARBY`]): the facilities, the highway list and the
//! stores' ring counts, small, read once nationally ([`KindVersionsStage::prepare`]); the served
//! parcels at their centroids, spooled by 시도 by the shared split ([`KindVersionsStage::spool_more`]);
//! and its build, which the shared build shows one 시군구 at a time: a parcel's nearest facility is
//! searched over the national facilities, so a part needs no other part's rows. A partial run
//! rebuilds the parcels whose centroid or place id changed (the shared comparison of the two reads),
//! those of a cell where a facility that came, went or moved may be the nearest ([`moved_facilities`]),
//! those of a 시군구 whose highway list changed and those near a cell whose store count moved
//! ([`KindVersionsStage::changed_keys_sql`]); a commit that only store counts changed is recorded as
//! such ([`KindVersionsStage::change_explanation`]). When none of the parcels and the place ids moved,
//! the base side is the moved files alone ([`KindVersionsStage::prepare_base`]).
//! Nationally 39,861,511 parcels took 445.6 s with a 5.01 GiB peak a 시도 at a time (W81b, 2026-11-13,
//! 4 threads, a 5 GB `DuckDB` limit).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Instant;

use anyhow::{ensure, Context};
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract};

use duckdb::Connection;

use crate::duckdb_parquet_stage::with_contract_columns;
use crate::kind_versions_stage::{
    elapsed, spool_by_sido, ChangeExplanation, KindVersionsStage, RowSet, BASE_SUFFIX,
};

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "1";

const COARSE_CANDIDATES_SQL: &str = include_str!("parcel_nearby_stage/coarse_candidates.sql");
const FINE_CANDIDATES_SQL: &str = include_str!("parcel_nearby_stage/fine_candidates.sql");
const NEAREST_SQL: &str = include_str!("parcel_nearby_stage/nearest.sql");
const DOCUMENT_SQL: &str = include_str!("parcel_nearby_stage/document.sql");

/// The served parcels.
pub const PARCEL_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;
/// The 상가(상권) stores.
pub const STORE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_COMMERCIAL_DISTRICT.table_name;
/// The 대학, placed at the centroid of the parcel their address resolved to.
pub const UNIVERSITY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_UNIVERSITY.table_name;
/// The 고속도로 출입시설, placed by the 법정동 code their names resolved to.
pub const HIGHWAY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_HIGHWAY_ACCESS_POINT.table_name;
/// The code change table: a code under a reorganization is read under the served code.
pub const CODE_CHANGE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_CHANGE.table_name;
/// Each parcel's stable place id.
pub use crate::place_id_join::BRIDGE_SOURCE;

/// A point file: its table, the document key, its latitude and longitude headers, and its
/// `(document field, header)` pairs, as `data-go-kr-file-data.contract.json` names the headers.
pub struct PointFile {
    /// The Silver table.
    pub table: &'static str,
    /// The document key.
    pub key: &'static str,
    /// The latitude header.
    pub latitude: &'static str,
    /// The longitude header.
    pub longitude: &'static str,
    /// The document fields and the headers they are read from, in the document's order.
    pub fields: &'static [(&'static str, &'static str)],
}

/// The files whose rows carry coordinates, in the document's order.
pub const POINT_FILES: [PointFile; 4] = [
    PointFile {
        table: "silver.airport",
        key: "airport",
        latitude: "위도(WGS84좌표)",
        longitude: "경도(WGS84좌표)",
        fields: &[("name", "공항명")],
    },
    PointFile {
        table: "silver.railway_station",
        key: "railway_station",
        latitude: "위도좌표",
        longitude: "경도좌표",
        fields: &[("name", "역이름")],
    },
    PointFile {
        table: "silver.subway_station",
        key: "subway_station",
        latitude: "LATITUDE",
        longitude: "LONGITUDE",
        fields: &[("name", "STATN_NM"), ("route_name", "ROUTE_NM")],
    },
    PointFile {
        table: "silver.school_location",
        key: "school",
        latitude: "LATITUDE",
        longitude: "LONGITUDE",
        fields: &[("name", "SCHOOL_NM"), ("school_level", "SCHOOL_SE")],
    },
];
/// The 대학's document key and fields.
pub const UNIVERSITY: (&str, &[(&str, &str)]) = (
    "university",
    &[("name", "SCHL_NM"), ("school_kind", "SCHL_SE_NM")],
);
/// The highway list's fields.
pub const HIGHWAY_FIELDS: [(&str, &str); 2] =
    [("route_name", "노선명"), ("facility_name", "출입시설")];
/// The stores' coordinate headers.
pub const STORE_COORDINATES: (&str, &str) = ("위도", "경도");
/// The H3 resolution the stores are counted at.
///
/// Resolution 9 cells average 0.105 km² (edge about 174 m, h3geo.org); the parcel's cell and the
/// two rings around it are 19 cells, about 2.0 km², as much as a circle of about 800 m radius,
/// centred on the parcel's cell (not on the parcel).
pub const STORE_H3_RESOLUTION: u8 = 9;
/// The rings around a parcel's cell whose stores it counts.
pub const STORE_H3_RING: u8 = 2;
/// At most this many highway access points are listed (the total is always given).
pub const RECORD_BOUND: u32 = 20;
/// The document field a store-only commit may change, and nothing else.
pub const STORE_COUNT_FIELD: &str = "commercial_store_count";
/// The mainland, Jeju, Ulleung and Dokdo, with margin (degrees): a coordinate outside it, or not a
/// number, is the source's error and not a candidate.
pub const KOREA_LATITUDE: (f64, f64) = (32.5, 39.0); // public-repository-safety: reviewed-runtime-coordinate
/// See [`KOREA_LATITUDE`].
pub const KOREA_LONGITUDE: (f64, f64) = (124.0, 132.0); // public-repository-safety: reviewed-runtime-coordinate
/// The coarse and fine candidate cells, in degrees (`coarse_candidates.sql`); the fine ones also bucket
/// the parcels a partial run looks up near a moved store or facility.
const COARSE_DEGREES: f64 = 0.05;
const FINE_DEGREES: f64 = 0.005;

/// What the rules are; part of the build's code version, with the SQL texts.
pub const RULES_VERSION: &str = "parcel-nearby-duckdb-v2";

/// The spool, and a 시도's table, of the served parcels at their centroids.
const PARCELS: &str = "parcels";
/// The served parcels of an edition at their boundaries' centroids: the [`PARCELS`] spool's rows.
const PARCEL_POINTS_SQL: &str = "SELECT pnu, ST_X(g) AS lon, ST_Y(g) AS lat \
    FROM (SELECT pnu, ST_Centroid(ST_GeomFromWKB(geometry_wkb)) AS g FROM {parcels} \
          WHERE source_snapshot_id = '{edition}' AND ({predicate}) AND geometry_wkb IS NOT NULL)";
/// The stores within [`STORE_H3_RING`] rings of each cell, `(cell, store_count)`, of a read.
const STORE_RINGS: &str = "nearby_store_rings";
/// The located stores of a read, `(stores)`.
const LOCATED_STORES: &str = "nearby_located_stores";
/// The cells whose ring count differs between the two reads of a partial run.
const MOVED_CELLS: &str = "nearby_store_cells_moved";
/// The fine buckets ([`FINE_DEGREES`]) whose parcels a partial run rebuilds: those the [`MOVED_CELLS`]
/// cover, with a bucket of margin, and those a moved facility reaches ([`moved_facilities`]).
const MOVED_BUCKETS: &str = "nearby_buckets_moved";
/// The 시군구 whose highway list differs between the two reads of a partial run.
const MOVED_HIGHWAYS: &str = "nearby_highways_moved";
/// The cells the served parcels lie in, `(cx, cy, fx, fy)`.
const SERVED_CELLS: &str = "nearby_served_cells";
/// Each built parcel's stores within the rings of its cell: the cells (counted in the publisher)
/// joined to the ring counts.
const RING_SQL: &str = "CREATE OR REPLACE TABLE ring AS \
    SELECT c.pnu, r.store_count FROM nearby_parcel_cells c JOIN nearby_store_rings r USING (cell);";
/// The parcels a partial run rebuilds for what moved around them: every parcel of a moved bucket or
/// 시군구 (a parcel named for nothing builds the document it had).
const NEAR_MOVED_SQL: &str = "SELECT p.pnu \
    FROM read_parquet('@dir@/parcels/*/*.parquet', hive_partitioning = false) p \
    WHERE (CAST(floor(p.lon / {fine}) AS BIGINT), CAST(floor(p.lat / {fine}) AS BIGINT)) IN \
            (SELECT (fx, fy) FROM nearby_buckets_moved) \
       OR substr(p.pnu, 1, 5) IN (SELECT sigungu FROM nearby_highways_moved)";
/// What a store-only commit gathers of each 시도: its changed rows that differ from
/// the head's in more than [`STORE_COUNT_FIELD`], and the points of its changed parcels.
const STORE_ONLY_SETUP_SQL: &str = "\
CREATE OR REPLACE TABLE nearby_store_only_breaks (n BIGINT); \
CREATE OR REPLACE TABLE nearby_changed_points (pnu VARCHAR, lat DOUBLE, lon DOUBLE);";
const STORE_ONLY_GATHER_SQL: &str = "\
INSERT INTO nearby_store_only_breaks \
  SELECT count(*) FROM appended a JOIN current_rows c USING (pnu) WHERE a.change = 'changed' \
  AND (json_extract(a.nearby_json, '$.{field}') IS NOT DISTINCT FROM json_extract(c.nearby_json, '$.{field}') \
       OR json_merge_patch(a.nearby_json, '{\"{field}\": null}')::VARCHAR \
          IS DISTINCT FROM json_merge_patch(c.nearby_json, '{\"{field}\": null}')::VARCHAR \
       OR a.place_id IS DISTINCT FROM c.place_id OR a.attached_via IS DISTINCT FROM c.attached_via); \
INSERT INTO nearby_changed_points \
  SELECT a.pnu, p.lat, p.lon FROM appended a LEFT JOIN parcels p USING (pnu) WHERE a.change = 'changed';";

/// Every input of the build, in the order the summary names them.
#[must_use]
pub fn inputs() -> Vec<&'static str> {
    let mut tables = vec![PARCEL_SOURCE.as_str()];
    tables.extend(POINT_FILES.iter().map(|file| file.table));
    tables.extend([
        UNIVERSITY_SOURCE.as_str(),
        STORE_SOURCE.as_str(),
        HIGHWAY_SOURCE.as_str(),
        CODE_CHANGE_SOURCE.as_str(),
        BRIDGE_SOURCE.as_str(),
    ]);
    tables
}

/// The inputs whose change may move any parcel's document.
///
/// The code change table. A change of any other input moves only the parcels it touches.
#[must_use]
pub fn whole_table_inputs() -> Vec<&'static str> {
    vec![CODE_CHANGE_SOURCE.as_str()]
}

/// Whether `table` is read by [`read_inputs`] alone, beside no parcel and no place id.
fn is_prepared(table: &str) -> bool {
    ![
        PARCEL_SOURCE.as_str(),
        CODE_CHANGE_SOURCE.as_str(),
        BRIDGE_SOURCE.as_str(),
    ]
    .contains(&table)
}

/// The snapshot each input is read at, by table name.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NearbyPins(pub BTreeMap<String, i64>);

impl NearbyPins {
    /// The pin of `table`.
    ///
    /// # Errors
    /// Returns an error when `table` is not pinned.
    pub fn of(&self, table: &str) -> anyhow::Result<i64> {
        self.0
            .get(table)
            .copied()
            .with_context(|| format!("the nearby build has no pin for {table}"))
    }
}

/// Where the build reads each input: a table reference for `DuckDB`.
pub enum Source<'a> {
    /// The lakehouse attached as `catalog`, each table at its pin.
    Pinned {
        /// The attached catalog's name.
        catalog: &'a str,
        /// The snapshot of each input.
        pins: &'a NearbyPins,
    },
    /// Tables of the connection itself, named `<namespace>_<table>` (the tests' inputs).
    Local,
}

impl Source<'_> {
    /// The reference `DuckDB` reads `table` through.
    ///
    /// # Errors
    /// Returns an error when the catalog is not a plain identifier or `table` is not pinned.
    pub fn of(&self, table: &str) -> anyhow::Result<String> {
        ensure!(
            table.split('.').count() == 2
                && table
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.'),
            "{table} is not namespace.table"
        );
        match self {
            Self::Pinned { catalog, pins } => {
                ensure!(
                    !catalog.is_empty()
                        && catalog
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
                    "the catalog must be a plain identifier"
                );
                Ok(crate::duckdb_parquet_stage::table_at_in(
                    catalog,
                    table,
                    lakehouse_infrastructure::SnapshotPin::tagged(
                        pins.of(table)?,
                        lakehouse_infrastructure::reader_tag!("foundation-gold-input-"),
                    ),
                )?)
            }
            Self::Local => Ok(table.replace('.', "_")),
        }
    }

    /// The reference `DuckDB` reads `table` through for its current rows: its current table at the
    /// snapshot the run pinned beside the table's (under the current table's
    /// name, where it stood at the table's pin), else the table at its pin ([`Self::of`]) when it
    /// keeps no versions per key.
    ///
    /// The contract's rule over either is the table's current rows: a current table holds one row
    /// per key (every row tied newest, where the rule keeps ties) and no removal, so the rule keeps
    /// all of it. A versioned table is never read by its rule over its history (fail-closed,
    /// coordinator 2026-12-18): the run pinned its current table, or it was held before it read
    /// (`gold_versions_commit::current_pins`).
    ///
    /// # Errors
    /// As [`Self::of`], and refuses a versioned table whose current table the run did not pin.
    pub fn current(&self, table: &str) -> anyhow::Result<String> {
        if let Self::Pinned { catalog, pins } = self {
            let current =
                lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
                    .and_then(LakehouseTableContract::current_table);
            if let Some(current) = current {
                let name = current.table_name.as_str();
                let snapshot = pins.0.get(name).with_context(|| {
                    format!("current-table-unbuilt {name}: the run pinned no snapshot of it, and {table}'s history is not read in its place")
                })?;
                return crate::duckdb_parquet_stage::table_at_in(
                    catalog,
                    name,
                    // The snapshot the current table's last follow left, resolved by this run a
                    // moment before (`IcebergRestCatalog::load_current_pin`).
                    lakehouse_infrastructure::SnapshotPin::head(*snapshot),
                );
            }
        }
        self.of(table)
    }
}

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// `template` with each `{name}` in it replaced by its value.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    values
        .iter()
        .fold(template.to_owned(), |text, (name, value)| {
            text.replace(&format!("{{{name}}}"), value)
        })
}

fn is_plain(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

fn count(connection: &Connection, sql: &str) -> anyhow::Result<u64> {
    let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
    Ok(u64::try_from(value)?)
}

/// A header as a JSON path into `provider_fields_json` (Spark: `from_json(…, map<string,string>)[h]`).
fn field(header: &str) -> anyhow::Result<String> {
    ensure!(
        !header.contains(['\'', '"', '\\']),
        "a header holds a quote: {header}"
    );
    Ok(format!(
        "json_extract_string(provider_fields_json, '$.\"{header}\"')"
    ))
}

/// The current rows of `table` at `pin`, projecting `columns`, by its contract's one rendering,
/// built once into the temporary table `into`; returns the query that reads it.
///
/// The pinned table is read once: a table that must not tie is refused, on `into`, when two current
/// rows of a key do. Until 2026-11-19 the tie check rendered the rule a second time and the first
/// production run read every such input from R2 twice (46 minutes of a one-hour start).
pub(crate) fn current_rows(
    connection: &Connection,
    source: &Source<'_>,
    table: &str,
    columns: &[&str],
    into: &str,
) -> anyhow::Result<String> {
    let contract = contract(table)?;
    ensure!(
        contract.current_row_predicate.is_none(),
        "{table} selects its current rows by a predicate too; this reader applies only the newest-per-key rule"
    );
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    let pinned = source.current(table)?;
    // A column the table gained after the pinned snapshot reads as NULL there.
    let read = with_contract_columns(connection, contract, &pinned)?;
    // The key rides along for the tie check and leaves after it.
    let extra: Vec<&str> = if latest.keep_ties {
        Vec::new()
    } else {
        latest
            .key
            .iter()
            .copied()
            .filter(|column| !columns.contains(column))
            .collect()
    };
    let projected: Vec<&str> = columns
        .iter()
        .copied()
        .chain(extra.iter().copied())
        .collect();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {into} AS {}",
        latest.current_rows_sql(&read, &projected, "TRUE")
    ))?;
    if !latest.keep_ties {
        let key = latest.key.join(", ");
        let (rows, keys): (i64, i64) = connection.query_row(
            &format!("SELECT count(*), count(DISTINCT ({key})) FROM {into}"),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            rows == keys,
            "{table} ({pinned}) holds {} current rows tied on their version order",
            rows - keys
        );
    }
    for column in extra {
        connection.execute_batch(&format!("ALTER TABLE {into} DROP COLUMN {column}"))?;
    }
    Ok(format!("SELECT * FROM {into}"))
}

/// The spheroid distance in metres between two (longitude, latitude) points, as a macro.
///
/// `DuckDB` 2.0 refuses a spheroid distance until `geometry_always_xy` is set: true reads a point as
/// (longitude, latitude), and 2.1 makes it the default. A build that read the points the other way
/// would answer every distance wrong without failing, so the order is checked on two known points:
/// 서울시청 → 부산시청 is about 325 km.
fn define_spheroid(connection: &Connection) -> anyhow::Result<()> {
    connection.execute_batch(
        "SET geometry_always_xy = true; \
         CREATE OR REPLACE MACRO nearby_spheroid_m(lon1, lat1, lon2, lat2) AS \
         ST_Distance_Spheroid(ST_Point(lon1, lat1), ST_Point(lon2, lat2));",
    )?;
    let metres: f64 = connection.query_row(
        "SELECT nearby_spheroid_m(126.9779, 37.5663, 129.0750, 35.1798)", // public-repository-safety: reviewed-runtime-coordinate
        [],
        |row| row.get(0),
    )?;
    ensure!(
        (320_000.0..330_000.0).contains(&metres),
        "the spheroid distance from 서울시청 to 부산시청 is {metres} m, not about 325 km: the spatial \
         extension reads its points in another axis order"
    );
    Ok(())
}

fn inside(latitude: &str, longitude: &str) -> String {
    format!(
        "{latitude} BETWEEN {} AND {} AND {longitude} BETWEEN {} AND {}",
        KOREA_LATITUDE.0, KOREA_LATITUDE.1, KOREA_LONGITUDE.0, KOREA_LONGITUDE.1
    )
}

/// The H3 cell (resolution [`STORE_H3_RESOLUTION`]) of a point, as Sedona's `ST_H3CellIDs` and the
/// h3 library give it (H3 v4).
///
/// H3 is computed in the publisher with h3o (a Rust implementation of the H3 library): `DuckDB`'s
/// community h3 extension loads only with unsigned extensions allowed, which the release refuses.
fn cell(lat: f64, lon: f64) -> anyhow::Result<h3o::CellIndex> {
    let resolution = h3o::Resolution::try_from(STORE_H3_RESOLUTION)?;
    Ok(h3o::LatLng::new(lat, lon)
        .with_context(|| format!("({lat}, {lon}) is no point"))?
        .to_cell(resolution))
}

/// The store cell ([`STORE_H3_RESOLUTION`]) of a point.
///
/// # Errors
/// Returns an error when the point is not a coordinate.
pub fn store_cell(lat: f64, lon: f64) -> anyhow::Result<u64> {
    Ok(u64::from(cell(lat, lon)?))
}

/// The stores within [`STORE_H3_RING`] rings of each cell, from the stores at `points` (latitude,
/// longitude): a cell's count is every store whose cell is within the rings of it.
///
/// It equals counting, for each parcel, the stores in the rings around its cell (the Spark job's
/// `ST_H3KRing`): the grid distance is symmetric, so a store lies in the rings of a parcel's cell
/// exactly when that cell lies in the rings of the store's.
///
/// # Errors
/// Returns an error when a point is not a coordinate.
pub fn store_rings(points: &[(f64, f64)]) -> anyhow::Result<HashMap<u64, u64>> {
    let mut stores: HashMap<u64, u64> = HashMap::new();
    for (lat, lon) in points {
        *stores.entry(store_cell(*lat, *lon)?).or_insert(0) += 1;
    }
    let mut rings: HashMap<u64, u64> = HashMap::new();
    for (center, held) in &stores {
        for ring in h3o::CellIndex::try_from(*center)?.grid_disk::<Vec<_>>(u32::from(STORE_H3_RING))
        {
            *rings.entry(u64::from(ring)).or_insert(0) += held;
        }
    }
    Ok(rings)
}

/// The fine buckets (`floor(degrees / FINE_DEGREES)` of longitude and latitude) that cover `cells`.
///
/// One bucket of margin goes around each cell's bounds: every parcel whose centroid lies in one of
/// the cells lies in one of them.
///
/// # Errors
/// Returns an error when a cell is not an H3 index.
pub fn buckets_over(cells: &[u64]) -> anyhow::Result<BTreeSet<(i64, i64)>> {
    let bucket = |degrees: f64| -> anyhow::Result<i64> {
        let value = (degrees / FINE_DEGREES).floor();
        ensure!(value.is_finite(), "{degrees} is no coordinate");
        // A coordinate inside Korea is a few tens of thousands of buckets: no truncation.
        #[allow(clippy::cast_possible_truncation)]
        let bucketed = value as i64;
        Ok(bucketed)
    };
    let mut buckets = BTreeSet::new();
    for cell in cells {
        let boundary = h3o::CellIndex::try_from(*cell)?.boundary();
        let (mut lat_min, mut lat_max) = (f64::MAX, f64::MIN);
        let (mut lon_min, mut lon_max) = (f64::MAX, f64::MIN);
        for vertex in boundary.iter() {
            lat_min = lat_min.min(vertex.lat());
            lat_max = lat_max.max(vertex.lat());
            lon_min = lon_min.min(vertex.lng());
            lon_max = lon_max.max(vertex.lng());
        }
        for fx in (bucket(lon_min)? - 1)..=(bucket(lon_max)? + 1) {
            for fy in (bucket(lat_min)? - 1)..=(bucket(lat_max)? + 1) {
                buckets.insert((fx, fy));
            }
        }
    }
    Ok(buckets)
}

/// The (latitude, longitude) rows `query` returns.
fn points(connection: &Connection, query: &str) -> anyhow::Result<Vec<(f64, f64)>> {
    connection
        .prepare(query)?
        .query_map([], |row| Ok((row.get::<_, f64>(0)?, row.get::<_, f64>(1)?)))?
        .collect::<Result<Vec<_>, _>>()
        .context("DuckDB failed to read the points")
}

/// Reads each input `wanted` names but the parcels and the place ids: the facility files into
/// `f_<key><suffix>`, the 대학's rows into `current_university<suffix>` ([`place_universities`] places
/// them, once the parcels are spooled), the highway list into `highway<suffix>` and the stores
/// ([`read_stores`]); returns each one's read time.
fn read_inputs(
    connection: &Connection,
    source: &Source<'_>,
    suffix: &str,
    wanted: &dyn Fn(&str) -> bool,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut read_millis = BTreeMap::new();
    for file in POINT_FILES.iter().filter(|file| wanted(file.table)) {
        let mut columns = vec![
            "row_key".to_owned(),
            format!("TRY_CAST(trim({}) AS DOUBLE) AS lat", field(file.latitude)?),
            format!(
                "TRY_CAST(trim({}) AS DOUBLE) AS lon",
                field(file.longitude)?
            ),
        ];
        for (name, header) in file.fields {
            columns.push(format!("{} AS {name}", field(header)?));
        }
        let columns = columns.iter().map(String::as_str).collect::<Vec<_>>();
        let at = Instant::now();
        let rows = current_rows(
            connection,
            source,
            file.table,
            &columns,
            &format!("current_{}{suffix}", file.key),
        )?;
        read_millis.insert(file.table.to_owned(), elapsed(at));
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE f_{key}{suffix} AS SELECT * FROM ({rows}) WHERE {inside};",
            key = file.key,
            inside = inside("lat", "lon")
        ))?;
    }
    if wanted(UNIVERSITY_SOURCE.as_str()) {
        read_millis.insert(
            UNIVERSITY_SOURCE.to_string(),
            read_universities(connection, source, suffix)?,
        );
    }
    if wanted(HIGHWAY_SOURCE.as_str()) {
        read_millis.insert(
            HIGHWAY_SOURCE.to_string(),
            read_highways(connection, source, suffix)?,
        );
    }
    if wanted(STORE_SOURCE.as_str()) {
        read_millis.insert(
            STORE_SOURCE.to_string(),
            read_stores(connection, source, suffix)?,
        );
    }
    Ok(read_millis)
}

/// Reads the 대학's rows into `current_university<suffix>`; returns the read time.
fn read_universities(
    connection: &Connection,
    source: &Source<'_>,
    suffix: &str,
) -> anyhow::Result<u64> {
    let (_, university_fields) = UNIVERSITY;
    let mut columns = vec!["row_key".to_owned(), "pnu".to_owned()];
    for (name, header) in university_fields {
        columns.push(format!("{} AS {name}", field(header)?));
    }
    let columns = columns.iter().map(String::as_str).collect::<Vec<_>>();
    let at = Instant::now();
    current_rows(
        connection,
        source,
        UNIVERSITY_SOURCE.as_str(),
        &columns,
        &format!("current_university{suffix}"),
    )?;
    Ok(elapsed(at))
}

/// Reads each 시군구's highway list into `highway<suffix>`; returns the read time.
fn read_highways(
    connection: &Connection,
    source: &Source<'_>,
    suffix: &str,
) -> anyhow::Result<u64> {
    let mut highway_columns = vec!["legal_dong_code".to_owned()];
    for (name, header) in HIGHWAY_FIELDS {
        highway_columns.push(format!("{} AS {name}", field(header)?));
    }
    let highway_columns = highway_columns
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let at = Instant::now();
    let rows = current_rows(
        connection,
        source,
        HIGHWAY_SOURCE.as_str(),
        &highway_columns,
        &format!("current_highway{suffix}"),
    )?;
    let read = elapsed(at);
    let record = HIGHWAY_FIELDS
        .iter()
        .map(|(name, _)| format!("'{name}': {name}"))
        .collect::<Vec<_>>()
        .join(", ");
    let distinct = HIGHWAY_FIELDS
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE highway{suffix} AS \
         WITH k AS (SELECT DISTINCT substr(coalesce(n.dst, h.legal_dong_code), 1, 5) AS sigungu, {distinct} \
                    FROM ({rows}) h LEFT JOIN renumbering n ON h.legal_dong_code = n.src \
                    WHERE h.legal_dong_code IS NOT NULL) \
         SELECT sigungu, {{'total': count(*)::BIGINT, \
                           'records': list_slice(list_sort(list({{{record}}})), 1, {RECORD_BOUND})}} AS highway_access_points \
         FROM k GROUP BY sigungu;"
    ))?;
    Ok(read)
}

/// Places each 대학 of a read at the centroid of its (renumbered) parcel, read from the spool
/// `parcels` under `dir_text`, as `f_university<suffix>`.
fn place_universities(
    connection: &Connection,
    dir_text: &str,
    parcels: &str,
    suffix: &str,
) -> anyhow::Result<()> {
    let (university_key, university_fields) = UNIVERSITY;
    let picked = university_fields
        .iter()
        .map(|(name, _)| format!("u.{name}"))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE f_{university_key}{suffix} AS \
         SELECT u.row_key, p.lat, p.lon, {picked} FROM ( \
           SELECT r.* EXCLUDE (pnu), coalesce(n.dst || substr(r.pnu, 11, 9), r.pnu) AS pnu \
           FROM current_university{suffix} r LEFT JOIN renumbering{suffix} n ON substr(r.pnu, 1, 10) = n.src \
           WHERE r.pnu IS NOT NULL \
         ) u JOIN read_parquet('{dir_text}/{parcels}/*/*.parquet', hive_partitioning = false) p \
           USING (pnu) WHERE {inside};",
        inside = inside("p.lat", "p.lon")
    ))?;
    Ok(())
}

/// Refuses a build with no located facility of a kind.
fn ensure_every_kind_located(connection: &Connection) -> anyhow::Result<()> {
    for (key, _) in nearest_kinds() {
        ensure!(
            count(connection, &format!("SELECT count(*) FROM f_{key}"))? > 0,
            "no located {key}: the build would name none"
        );
    }
    Ok(())
}

/// Reads the stores at `source` and leaves their ring counts as `nearby_store_rings<suffix>` and
/// how many were located as `nearby_located_stores<suffix>`; returns the read time.
fn read_stores(connection: &Connection, source: &Source<'_>, suffix: &str) -> anyhow::Result<u64> {
    let (store_lat, store_lon) = STORE_COORDINATES;
    let store_columns = [
        format!("TRY_CAST(trim({}) AS DOUBLE) AS lat", field(store_lat)?),
        format!("TRY_CAST(trim({}) AS DOUBLE) AS lon", field(store_lon)?),
    ];
    let store_columns = store_columns.iter().map(String::as_str).collect::<Vec<_>>();
    let at = Instant::now();
    let rows = current_rows(
        connection,
        source,
        STORE_SOURCE.as_str(),
        &store_columns,
        &format!("current_stores{suffix}"),
    )?;
    let located = points(
        connection,
        &format!(
            "SELECT lat, lon FROM ({rows}) WHERE {}",
            inside("lat", "lon")
        ),
    )?;
    let read = elapsed(at);
    let rings = store_rings(&located)?;
    let table = format!("{STORE_RINGS}{suffix}");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {table} (cell UBIGINT, store_count BIGINT); \
         CREATE OR REPLACE TABLE {LOCATED_STORES}{suffix} AS SELECT CAST({} AS BIGINT) AS stores;",
        located.len()
    ))?;
    {
        let mut appender = connection.appender(&table)?;
        for (ring_cell, stores) in &rings {
            appender.append_row(duckdb::params![*ring_cell, i64::try_from(*stores)?])?;
        }
        appender.flush()?;
    }
    Ok(read)
}

/// Whether the connection holds the table `name`: a side's table of an input it did not read again is
/// absent.
fn holds(connection: &Connection, name: &str) -> anyhow::Result<bool> {
    Ok(connection.query_row(
        "SELECT count(*) > 0 FROM duckdb_tables() WHERE table_name = ?",
        [name],
        |row| row.get(0),
    )?)
}

/// Leaves the cells whose ring count differs between the new read and the base's as [`MOVED_CELLS`]
/// and adds the fine buckets over them to [`MOVED_BUCKETS`].
fn moved_store_cells(connection: &Connection) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {MOVED_CELLS} AS \
         SELECT coalesce(n.cell, o.cell) AS cell FROM {STORE_RINGS} n \
         FULL JOIN {STORE_RINGS}{BASE_SUFFIX} o ON n.cell = o.cell \
         WHERE n.store_count IS DISTINCT FROM o.store_count;"
    ))?;
    let cells = connection
        .prepare(&format!("SELECT cell FROM {MOVED_CELLS}"))?
        .query_map([], |row| row.get::<_, u64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut appender = connection.appender(MOVED_BUCKETS)?;
    for (fx, fy) in buckets_over(&cells)? {
        appender.append_row(duckdb::params![fx, fy])?;
    }
    appender.flush()?;
    Ok(())
}

/// Adds to [`MOVED_BUCKETS`] the fine cells of [`SERVED_CELLS`] where the nearest `kind` of a parcel may
/// differ between the base's facilities (`f_<kind>_old`) and this run's (`f_<kind>`).
///
/// A parcel's nearest differs only when the base's was a facility whose rows changed or this run's is
/// one: were both unchanged, each would stand on both sides, and the nearest of either side would be
/// the nearest of the other. Every facility that can be nearest in a cell is among the cell's
/// candidates, however far it lies (`coarse_candidates.sql`), so the cells with a changed facility among
/// either side's candidates hold every parcel that differs. No radius bounds the search: one would
/// miss the parcels of a facility closed in the country, whose next nearest is any distance away.
fn moved_facilities(connection: &Connection, kind: &str) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE nearby_moved_{kind} AS {};",
        crate::row_fold::changed_keys_sql(
            &["row_key"],
            &format!("f_{kind}"),
            &format!("f_{kind}{BASE_SUFFIX}")
        )
    ))?;
    if count(
        connection,
        &format!("SELECT count(*) FROM nearby_moved_{kind}"),
    )? == 0
    {
        return Ok(());
    }
    for facilities in [kind.to_owned(), format!("{kind}{BASE_SUFFIX}")] {
        connection
            .execute_batch(&candidates_sql(
                COARSE_CANDIDATES_SQL,
                &facilities,
                SERVED_CELLS,
            ))
            .with_context(|| format!("the cells near a moved {facilities}"))?;
        // A fine cell's candidates are among its coarse cell's: only those with a moved one go on.
        connection.execute_batch(&format!(
            "DELETE FROM ccand_{facilities} WHERE (cx, cy) NOT IN \
             (SELECT (cx, cy) FROM ccand_{facilities} JOIN nearby_moved_{kind} USING (row_key));"
        ))?;
        connection.execute_batch(&candidates_sql(
            FINE_CANDIDATES_SQL,
            &facilities,
            SERVED_CELLS,
        ))?;
        connection.execute_batch(&format!(
            "INSERT INTO {MOVED_BUCKETS} SELECT DISTINCT CAST(fx AS BIGINT), CAST(fy AS BIGINT) \
             FROM fcand_{facilities} JOIN nearby_moved_{kind} USING (row_key);"
        ))?;
    }
    Ok(())
}

/// How many of the points (latitude, longitude; a null for a parcel the 시도 did not hold) `query`
/// returns lie in none of `cells`.
fn points_outside(
    connection: &Connection,
    cells: &HashSet<u64>,
    query: &str,
) -> anyhow::Result<u64> {
    let mut statement = connection.prepare(query)?;
    let mut rows = statement.query([])?;
    let mut outside = 0;
    while let Some(row) = rows.next()? {
        let point: (Option<f64>, Option<f64>) = (row.get(0)?, row.get(1)?);
        let within = match point {
            (Some(lat), Some(lon)) => cells.contains(&store_cell(lat, lon)?),
            _ => false,
        };
        if !within {
            outside += 1;
        }
    }
    Ok(outside)
}

/// Why a commit that only the stores moved is the stores' doing, or `None`.
///
/// It is when no key came or went, the located stores did not fall to none or move by more than `max_loss` of the
/// base's (a broken or emptied store file would otherwise move every count), every changed row
/// differs from the head's in [`STORE_COUNT_FIELD`] and in nothing else, and every changed parcel
/// lies in a cell whose store count moved.
///
/// # Errors
/// Returns an error when the gathered tables cannot be read or a point is not a coordinate.
pub fn store_only(
    connection: &Connection,
    (added, changed, removed): (u64, u64, u64),
    max_loss: f64,
) -> anyhow::Result<Option<String>> {
    // A run that read no base side (every parcel rebuilt) compared no stores.
    let compared: i64 = connection.query_row(
        &format!(
            "SELECT count(*) FROM duckdb_tables() WHERE table_name IN \
             ('{LOCATED_STORES}{BASE_SUFFIX}', '{MOVED_CELLS}')"
        ),
        [],
        |row| row.get(0),
    )?;
    if added != 0 || removed != 0 || compared != 2 {
        return Ok(None);
    }
    let before = count(
        connection,
        &format!("SELECT stores FROM {LOCATED_STORES}{BASE_SUFFIX}"),
    )?;
    let after = count(connection, &format!("SELECT stores FROM {LOCATED_STORES}"))?;
    #[allow(clippy::cast_precision_loss)]
    let moved_share = before.abs_diff(after) as f64 / before.max(1) as f64;
    if before == 0 || after == 0 || moved_share > max_loss {
        return Ok(None);
    }
    if count(
        connection,
        "SELECT CAST(coalesce(sum(n), 0) AS BIGINT) FROM nearby_store_only_breaks",
    )? != 0
    {
        return Ok(None);
    }
    let cells = connection
        .prepare(&format!("SELECT cell FROM {MOVED_CELLS}"))?
        .query_map([], |row| row.get::<_, u64>(0))?
        .collect::<Result<HashSet<_>, _>>()?;
    if points_outside(
        connection,
        &cells,
        "SELECT lat, lon FROM nearby_changed_points",
    )? != 0
    {
        return Ok(None);
    }
    Ok(Some(format!(
        "store-only: {changed} changed keys, each differing from the head only in {STORE_COUNT_FIELD}, \
         every one in one of the {} H3 cells whose stores within {STORE_H3_RING} rings moved in \
         {STORE_SOURCE} ({before} -> {after} located stores)",
        cells.len()
    )))
}

/// The table the build appends to: the Gold's columns but its version and removal columns.
const BUILT_TABLE: &str = "CREATE OR REPLACE TABLE built (pnu VARCHAR, nearby_json VARCHAR, \
    attached_via VARCHAR, place_id VARCHAR, row_digest VARCHAR, source_snapshot_id VARCHAR, \
    published_at_utc VARCHAR);";

/// The nearest kinds in the document's order: the point files, then the 대학.
fn nearest_kinds() -> Vec<(&'static str, &'static [(&'static str, &'static str)])> {
    POINT_FILES
        .iter()
        .map(|file| (file.key, file.fields))
        .chain([UNIVERSITY])
        .collect()
}

/// The candidate cells of a point, as columns.
fn cell_columns() -> String {
    format!(
        "floor(lon / {COARSE_DEGREES}) AS cx, floor(lat / {COARSE_DEGREES}) AS cy, \
         floor(lon / {FINE_DEGREES}) AS fx, floor(lat / {FINE_DEGREES}) AS fy"
    )
}

/// `template` (a candidates rule) over the facilities `f_<facilities>` and the cells of `cells`.
fn candidates_sql(template: &str, facilities: &str, cells: &str) -> String {
    fill(
        template,
        &[
            ("facilities", facilities),
            ("cells", cells),
            ("coarse", &COARSE_DEGREES.to_string()),
            ("fine", &FINE_DEGREES.to_string()),
        ],
    )
}

/// Whether `sido` is a 시도 prefix (two digits).
#[must_use]
pub fn is_sido(sido: &str) -> bool {
    sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit())
}

/// Computes the rows of the loaded parcels (every one, or those `targets` names) into `built`.
///
/// Their documents, place ids and digests, each stamped `source_snapshot_id` (the parcels' pin) and
/// `published_at_utc`. Returns the rows it added.
///
/// # Errors
/// Returns an error when a stamp is not plain text, a point is not a coordinate, or `DuckDB` fails.
pub fn build(
    connection: &Connection,
    all: bool,
    source_snapshot_id: &str,
    published_at_utc: &str,
) -> anyhow::Result<u64> {
    ensure!(
        is_plain(source_snapshot_id) && is_plain(published_at_utc),
        "a stamp holds characters a snapshot id or a timestamp does not use"
    );
    let before = count(connection, "SELECT count(*) FROM built")?;
    let targeted = if all {
        ""
    } else {
        " WHERE pnu IN (SELECT pnu FROM targets)"
    };
    // Tables live in the stage's database file: a temporary table stays in memory and cannot spill.
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE sp AS SELECT *, {} FROM {PARCELS}{targeted};",
        cell_columns()
    ))?;
    let mut joins = Vec::new();
    let mut document = Vec::new();
    for (kind, fields) in nearest_kinds() {
        let names = fields.iter().map(|(name, _)| *name).collect::<Vec<_>>();
        let fields_of_f = names
            .iter()
            .map(|name| format!("f.{name}"))
            .collect::<Vec<_>>()
            .join(", ");
        let struct_fields = names
            .iter()
            .map(|name| format!("'{name}': {name}"))
            .collect::<Vec<_>>()
            .join(", ");
        let fields_order = names
            .iter()
            .map(|name| format!("{name} NULLS FIRST"))
            .collect::<Vec<_>>()
            .join(", ");
        for candidates in [COARSE_CANDIDATES_SQL, FINE_CANDIDATES_SQL] {
            connection
                .execute_batch(&candidates_sql(candidates, kind, "sp"))
                .with_context(|| format!("DuckDB failed to find the {kind} near each cell"))?;
        }
        let sql = fill(
            NEAREST_SQL,
            &[
                ("kind", kind),
                ("fields_of_f", &fields_of_f),
                ("struct_fields", &struct_fields),
                ("fields_order", &fields_order),
            ],
        );
        connection
            .execute_batch(&sql)
            .with_context(|| format!("DuckDB failed to find the nearest {kind}"))?;
        joins.push(format!("LEFT JOIN n_{kind} USING (pnu)"));
        document.push(format!("'{kind}': {kind}"));
    }
    document.push(format!("'{STORE_COUNT_FIELD}': coalesce(r.store_count, 0)"));
    document.push("'highway_access_points': h.highway_access_points".to_owned());
    // Each parcel's cell, counted here (h3o), then its stores within the rings of it.
    connection.execute_batch(
        "CREATE OR REPLACE TABLE nearby_parcel_cells (pnu VARCHAR, cell UBIGINT);",
    )?;
    {
        let mut appender = connection.appender("nearby_parcel_cells")?;
        let mut statement = connection.prepare("SELECT pnu, lat, lon FROM sp")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let pnu: String = row.get(0)?;
            appender.append_row(duckdb::params![pnu, store_cell(row.get(1)?, row.get(2)?)?])?;
        }
        appender.flush()?;
    }
    connection.execute_batch(RING_SQL)?;
    let (joins, document) = (joins.join(" "), format!("{{{}}}", document.join(", ")));
    let sql = fill(
        DOCUMENT_SQL,
        &[
            ("joins", &joins),
            ("document", &document),
            ("source_snapshot_id", source_snapshot_id),
            ("published_at_utc", published_at_utc),
        ],
    );
    connection
        .execute_batch(&sql)
        .with_context(|| "DuckDB failed to assemble the documents")?;
    let after = count(connection, "SELECT count(*) FROM built")?;
    let parcels = count(connection, "SELECT count(*) FROM sp")?;
    // Every served parcel has the section.
    ensure!(
        after - before == parcels,
        "{parcels} served parcels but {} documents",
        after - before
    );
    Ok(after - before)
}

/// The nearby lane as the shared driver builds it (`kind_versions_build` `NEARBY_BUILD`).
#[derive(Clone, Copy, Debug)]
pub struct ParcelNearby;

/// The one nearby lane.
pub const NEARBY: ParcelNearby = ParcelNearby;

impl KindVersionsStage for ParcelNearby {
    fn section_column(&self) -> &'static str {
        "nearby_json"
    }

    fn inputs(&self) -> Vec<&'static str> {
        inputs()
    }

    fn whole_table_inputs(&self) -> Vec<&'static str> {
        whole_table_inputs()
    }

    // The parcels are read by the served edition, not as a Silver's current rows, and the
    // facilities are national: no Silver is a row set of it.
    fn row_sets(&self) -> Vec<RowSet> {
        Vec::new()
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    // Small and national: the facilities (thousands of points a kind), the highway list (one row a
    // 시군구) and the stores' ring counts (at most 19 rows a store cell).
    fn prepare(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        suffix: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        if suffix.is_empty() {
            define_spheroid(connection)?;
        }
        read_inputs(connection, source, suffix, &|_| true)
    }

    fn prepare_base(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        moved: &BTreeSet<String>,
    ) -> anyhow::Result<Option<BTreeMap<String, u64>>> {
        if !moved.iter().all(|table| is_prepared(table)) {
            return Ok(None);
        }
        read_inputs(connection, source, BASE_SUFFIX, &|table| {
            moved.contains(table)
        })
        .map(Some)
    }

    // An input the base side did not read again holds the same rows on both.
    fn compare_sides(&self, connection: &Connection, dir_text: &str) -> anyhow::Result<()> {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {MOVED_BUCKETS} (fx BIGINT, fy BIGINT); \
             CREATE OR REPLACE TABLE {MOVED_HIGHWAYS} (sigungu VARCHAR); \
             CREATE OR REPLACE TABLE {SERVED_CELLS} AS SELECT DISTINCT {} \
             FROM read_parquet('{dir_text}/{PARCELS}/*/*.parquet', hive_partitioning = false);",
            cell_columns()
        ))?;
        if holds(connection, &format!("{STORE_RINGS}{BASE_SUFFIX}"))? {
            moved_store_cells(connection)?;
        }
        if holds(connection, &format!("highway{BASE_SUFFIX}"))? {
            connection.execute_batch(&format!(
                "INSERT INTO {MOVED_HIGHWAYS} {};",
                crate::row_fold::changed_keys_sql(
                    &["sigungu"],
                    "highway",
                    &format!("highway{BASE_SUFFIX}")
                )
            ))?;
        }
        if holds(connection, &format!("current_university{BASE_SUFFIX}"))? {
            // The base's parcels, when that side read them again.
            let base = format!("{PARCELS}{BASE_SUFFIX}");
            let parcels = if std::path::Path::new(dir_text).join(&base).is_dir() {
                base.as_str()
            } else {
                PARCELS
            };
            place_universities(connection, dir_text, parcels, BASE_SUFFIX)?;
        }
        for (kind, _) in nearest_kinds() {
            if holds(connection, &format!("f_{kind}{BASE_SUFFIX}"))? {
                moved_facilities(connection, kind)?;
            }
        }
        Ok(())
    }

    // The served parcels at their centroids, once, split by the shared spool; then the 대학 at
    // theirs.
    fn spool_more(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        edition: &str,
        suffix: &str,
        dir_text: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        ensure!(
            is_plain(edition),
            "the edition {edition:?} is not a plain snapshot id"
        );
        let predicate = contract(PARCEL_SOURCE.as_str())?
            .current_row_predicate
            .context("silver.parcel_boundary names its current rows by a predicate")?;
        let at = Instant::now();
        let name = format!("{PARCELS}{suffix}");
        spool_by_sido(
            connection,
            &fill(
                PARCEL_POINTS_SQL,
                &[
                    ("parcels", &source.of(PARCEL_SOURCE.as_str())?),
                    ("edition", edition),
                    ("predicate", predicate),
                ],
            ),
            dir_text,
            &name,
        )?;
        let read = elapsed(at);
        let every =
            format!("read_parquet('{dir_text}/{name}/*/*.parquet', hive_partitioning = false)");
        let (rows, keys): (i64, i64) = connection.query_row(
            &format!("SELECT count(*), count(DISTINCT pnu) FROM {every}"),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            rows > 0,
            "edition {edition} holds no served parcel with a boundary"
        );
        ensure!(
            rows == keys,
            "edition {edition} holds {} parcels more than once",
            rows - keys
        );
        if suffix.is_empty() {
            place_universities(connection, dir_text, PARCELS, "")?;
            ensure_every_kind_located(connection)?;
        }
        Ok(BTreeMap::from([(PARCEL_SOURCE.to_string(), read)]))
    }

    fn load_more(
        &self,
        connection: &Connection,
        read: &dyn Fn(&str) -> Option<String>,
        suffix: &str,
    ) -> anyhow::Result<u64> {
        let name = format!("{PARCELS}{suffix}");
        let body = read(&name).map_or_else(
            || {
                "SELECT CAST(NULL AS VARCHAR) AS pnu, CAST(NULL AS DOUBLE) AS lon, \
                 CAST(NULL AS DOUBLE) AS lat WHERE FALSE"
                    .to_owned()
            },
            |held| format!("SELECT pnu, lon, lat FROM {held}"),
        );
        connection.execute_batch(&format!("CREATE OR REPLACE TABLE {name} AS {body};"))?;
        count(connection, &format!("SELECT count(*) FROM {name}"))
    }

    fn pnu_spools(&self) -> Vec<&'static str> {
        vec![PARCELS]
    }

    // The parcels and the place ids are compared by the shared rule; what moved around a parcel
    // reaches it by [`KindVersionsStage::compare_sides`].
    fn changed_keys_sql(&self) -> Option<String> {
        Some(fill(NEAR_MOVED_SQL, &[("fine", &FINE_DEGREES.to_string())]))
    }

    fn change_explanation(&self) -> Option<ChangeExplanation> {
        Some(ChangeExplanation {
            moved: vec![STORE_SOURCE.as_str()],
            setup_sql: STORE_ONLY_SETUP_SQL.to_owned(),
            gather_sql: fill(STORE_ONLY_GATHER_SQL, &[("field", STORE_COUNT_FIELD)]),
            explain: store_only,
        })
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        connection.execute_batch(BUILT_TABLE)?;
        Ok(())
    }

    fn build(
        &self,
        connection: &Connection,
        all: bool,
        source_snapshot_id: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<()> {
        build(connection, all, source_snapshot_id, published_at_utc).map(|_| ())
    }
}

#[cfg(test)]
mod tests;
