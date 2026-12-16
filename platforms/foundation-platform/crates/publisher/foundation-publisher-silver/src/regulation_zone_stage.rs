//! The regulation zones kind's Gold in `DuckDB` inside the publisher (root ADR-0362, ADR-0375).
//!
//! A kind with its own producer, served on the parcel lane like a panel section but built from the
//! zone polygons (`silver.land_use_zone_area`), not from the parcel panel. Root ADR-0559, ADR-0564;
//! on the shared Gold versions driver (`kind_versions_build`, root ADR-0615 §7). It was the Spark job
//! `regulation_zones_silver_to_gold.py` with its standard-library overlap kernel (`zone_overlap.py`),
//! which never committed a national build; this stage keeps its rules and measures overlaps with the
//! spatial extension.
//!
//! What a PNU's document holds (`regulation_zones_json`): every zone of the zone table's current
//! rows (the contract's `current_rows`, root ADR-0275) whose polygon covers part of the parcel's, in
//! the provider's words: the layer's code and name, the zone's code and name,
//! `<layer_code>:<zone_feature_id>:<sigungu_code>` (the id the zoning map tiles give the same zone,
//! root ADR-0362 §5) and the date of the release the zone's current row came from. At most
//! [`ZONE_PAGE_BOUND`] zones are listed; `zone_total` counts all. Only served parcels in at least one
//! zone have a row, and the parcel's PNU and polygon come from the same served row, so nothing is
//! re-keyed across a code change.
//!
//! Which zones count: the overlap is area, never a shared edge or corner, and at least
//! [`MIN_SHARE`] of the parcel or [`MIN_AREA_M2`]. Zone and parcel boundaries are drawn from
//! different surveys: on 2026-11-03 (세종, 562,424 bounding-box pairs of 4 layers), 17% of the pairs
//! with any overlap overlapped by less than 1 m² and 1% of the parcel, a sliver along a shared edge.
//! Areas are squared degrees scaled at the parcel's latitude (equirectangular, the mean Earth radius),
//! as the Spark kernel measured them.
//!
//! What the lane gives the shared driver ([`REGULATION_ZONES`]): the served parcels' polygons,
//! spooled by 시도 ([`KindVersionsStage::spool_more`]); the zones' words and boxes once per read, and
//! on the new side the zones cut into pieces of at most [`PIECE_VERTICES`] vertices (`ST_Subdivide`:
//! a zone can hold 155,000 vertices); each 시도's load gives each 시군구 the pieces whose box meets
//! one of its parcels' ([`KindVersionsStage::part_tables`]), and each 시군구's build intersects them.
//! A partial run rebuilds the parcels whose polygon changed or that came or went (the shared
//! comparison of the two reads) and those whose box meets the old or new box of a zone whose rows
//! changed ([`KindVersionsStage::changed_keys_sql`]).

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract};

use crate::duckdb_parquet_stage::with_contract_columns;
use crate::kind_versions_stage::{
    elapsed, fill, is_plain, spool_by_sido, KindVersionsStage, RowSet, CODE_CHANGE_SOURCE,
    PARCEL_SOURCE, PART_DIGITS,
};
use crate::parcel_nearby_stage::Source;

/// The version of the rows this module shapes (root ADR-0653).
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them.
pub const CODE_VERSION: &str = "1";

/// The zone polygons.
pub const ZONE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_USE_ZONE_AREA.table_name;
/// The document column.
pub const SECTION_COLUMN: &str = "regulation_zones_json";
/// Which overlaps count: at least this share of the parcel ...
pub const MIN_SHARE: f64 = 0.01;
/// ... or at least this many square metres.
pub const MIN_AREA_M2: f64 = 1000.0;
/// A parcel's listed zones: past this the document keeps the first ones (`zone_total` says how many).
pub const ZONE_PAGE_BOUND: u32 = 100;
/// The most vertices a zone piece keeps (`ST_Subdivide`): measured on synthetic zones of 2,000
/// vertices, intersecting the pieces was ten times faster than intersecting the whole zones.
pub const PIECE_VERTICES: u32 = 256;
/// The mean Earth radius in metres (the Spark kernel's `EARTH_RADIUS_M`).
const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// The served parcels with a polygon, spooled by 시도: `(pnu, geometry_wkb, xmin, ymin, xmax, ymax)`.
const PARCELS: &str = "rz_parcels";
/// The pieces each 시군구 reads, `(part, piece_id)`, a 시도's load leaves.
const PART_PIECES: &str = "rz_pieces";
/// The zones' words and boxes of a read, one row a zone (`rz_zones<suffix>`).
const ZONES: &str = "rz_zones";
/// The new read's zones cut into pieces, national.
const PIECES: &str = "rz_zone_pieces";

/// The served parcels of an edition with their boxes: the [`PARCELS`] spool's rows.
const PARCELS_SQL: &str = "SELECT pnu, geometry_wkb, ST_XMin(g) AS xmin, ST_YMin(g) AS ymin, \
    ST_XMax(g) AS xmax, ST_YMax(g) AS ymax \
    FROM (SELECT pnu, geometry_wkb, ST_GeomFromWKB(geometry_wkb) AS g FROM @parcels@ \
          WHERE source_snapshot_id = '@edition@' AND (@predicate@) AND geometry_wkb IS NOT NULL) \
    WHERE NOT ST_IsEmpty(g)";

/// A read's zones, one row a key (`rz_zones<suffix>`) from its current rows: a key may hold several
/// rows of its newest release (the contract keeps ties), so the words are the smallest of them and the
/// release the newest, as the Spark job chose; the checksums and the union of the boxes say when a
/// zone's polygon changed.
const ZONES_SQL: &str = "CREATE OR REPLACE TABLE @into@ AS \
    SELECT layer_code, zone_feature_id, sigungu_code, \
      concat_ws(':', layer_code, zone_feature_id, sigungu_code) AS zone_id, \
      min(layer_name) AS layer_name, min(zone_code) AS zone_code, min(zone_name) AS zone_name, \
      CASE WHEN regexp_matches(max(source_snapshot_id), ':[0-9]{8}$') \
        THEN regexp_replace(max(source_snapshot_id), '^.*:([0-9]{4})([0-9]{2})([0-9]{2})$', '\\1-\\2-\\3') \
      END AS release_date, \
      string_agg(geometry_checksum_sha256, ',' ORDER BY geometry_checksum_sha256) AS checksums, \
      min(bbox_min_x) AS xmin, min(bbox_min_y) AS ymin, max(bbox_max_x) AS xmax, max(bbox_max_y) AS ymax \
    FROM @rows@ GROUP BY layer_code, zone_feature_id, sigungu_code;";

/// The new read's zones cut into pieces (`ST_Subdivide` refuses a collection, so a repaired polygon
/// keeps its polygons only), each with its box.
const PIECES_SQL: &str = "CREATE OR REPLACE TABLE @into@ AS \
    SELECT row_number() OVER () AS piece_id, layer_code, zone_feature_id, sigungu_code, \
      ST_AsWKB(piece) AS piece_wkb, ST_XMin(piece) AS xmin, ST_YMin(piece) AS ymin, \
      ST_XMax(piece) AS xmax, ST_YMax(piece) AS ymax \
    FROM (SELECT layer_code, zone_feature_id, sigungu_code, \
            unnest(ST_Dump(ST_Subdivide(polygons, @vertices@))).geom AS piece \
          FROM (SELECT layer_code, zone_feature_id, sigungu_code, \
                  ST_CollectionExtract(ST_MakeValid(ST_GeomFromWKB(geometry_wkb)), 3) AS polygons \
                FROM @rows@) \
          WHERE NOT ST_IsEmpty(polygons)) \
    WHERE NOT ST_IsEmpty(piece);";

/// The pieces each 시군구 of a loaded 시도 reads: those whose box meets one of its parcels'.
const PART_PIECES_SQL: &str = "CREATE OR REPLACE TABLE @into@ AS \
    SELECT DISTINCT substr(p.pnu, 1, @digits@) AS part, z.piece_id \
    FROM @parcels@ p JOIN @pieces@ z \
      ON ST_Intersects(ST_MakeEnvelope(p.xmin, p.ymin, p.xmax, p.ymax), \
                       ST_MakeEnvelope(z.xmin, z.ymin, z.xmax, z.ymax));";

/// The PNUs a partial run rebuilds for the zones: the parcels whose box meets the old or the new box
/// of a zone whose words, release or polygons differ between the two reads (a new zone, a removed
/// one, a changed one). `@changed@` is the zones' keys whose rows differ ([`crate::row_fold`]).
const MOVED_ZONES_SQL: &str = "WITH changed AS (@changed@), moved AS ( \
      SELECT z.xmin, z.ymin, z.xmax, z.ymax FROM rz_zones z JOIN changed USING (@zone_keys@) \
      UNION ALL \
      SELECT z.xmin, z.ymin, z.xmax, z.ymax FROM rz_zones_old z JOIN changed USING (@zone_keys@)) \
    SELECT p.pnu \
    FROM read_parquet('@dir@/rz_parcels/*/*.parquet', hive_partitioning = false) p \
    JOIN moved m ON ST_Intersects(ST_MakeEnvelope(p.xmin, p.ymin, p.xmax, p.ymax), \
                                  ST_MakeEnvelope(m.xmin, m.ymin, m.xmax, m.ymax))";
/// A zone's key, which the two reads are folded by.
const ZONE_KEYS: [&str; 2] = ["layer_code", "zone_feature_id"];
/// What a zone row of [`ZONES`] is compared by.
const ZONE_COLUMNS: &str = "layer_code, zone_feature_id, sigungu_code, layer_name, zone_code, \
    zone_name, release_date, checksums, xmin, ymin, xmax, ymax";

/// One 시군구's documents (`build.sql`).
const BUILD_SQL: &str = include_str!("regulation_zone_stage/build.sql");

/// The table the build appends to: the Gold's columns but its version and removal columns.
const BUILT_TABLE: &str =
    "CREATE OR REPLACE TABLE built (pnu VARCHAR, regulation_zones_json VARCHAR, \
    zone_total BIGINT, attached_via VARCHAR, row_digest VARCHAR, source_snapshot_id VARCHAR, \
    published_at_utc VARCHAR);";

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

fn count(connection: &Connection, sql: &str) -> anyhow::Result<u64> {
    let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
    Ok(u64::try_from(value)?)
}

/// Reads the zones' current rows at `source` once and leaves [`ZONES`] (suffixed by `suffix`), and on the new
/// side (`suffix` empty) [`PIECES`]; returns the read time.
fn read_zones(connection: &Connection, source: &Source<'_>, suffix: &str) -> anyhow::Result<u64> {
    let zones = contract(ZONE_SOURCE.as_str())?;
    let latest = zones
        .current_row_latest()
        .with_context(|| format!("{ZONE_SOURCE} keeps no versions per key"))?;
    let read = with_contract_columns(connection, zones, &source.current(ZONE_SOURCE.as_str())?)?;
    let mut columns = vec![
        "layer_code",
        "zone_feature_id",
        "sigungu_code",
        "layer_name",
        "zone_code",
        "zone_name",
        "source_snapshot_id",
        "geometry_checksum_sha256",
        "bbox_min_x",
        "bbox_min_y",
        "bbox_max_x",
        "bbox_max_y",
    ];
    // Only the new side is built: the base side compares words, releases and checksums.
    if suffix.is_empty() {
        columns.push("geometry_wkb");
    }
    let at = Instant::now();
    // A table in the stage's database file, not a temporary one: the polygons spill.
    let rows = format!("rz_zone_rows{suffix}");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {rows} AS {};",
        latest.current_rows_sql(&read, &columns, "TRUE")
    ))?;
    let read_millis = elapsed(at);
    connection.execute_batch(&fill(
        ZONES_SQL,
        &[("into", &format!("{ZONES}{suffix}")), ("rows", &rows)],
    ))?;
    if suffix.is_empty() {
        connection
            .execute_batch(&fill(
                PIECES_SQL,
                &[
                    ("into", PIECES),
                    ("rows", &rows),
                    ("vertices", &PIECE_VERTICES.to_string()),
                ],
            ))
            .context("cutting the zones into pieces")?;
    }
    connection.execute_batch(&format!("DROP TABLE {rows};"))?;
    ensure!(
        count(connection, &format!("SELECT count(*) FROM {ZONES}{suffix}"))? > 0,
        "{ZONE_SOURCE} holds no current zone: the build would place no parcel in any"
    );
    Ok(read_millis)
}

/// Builds the documents of the loaded 시군구's parcels (every one, or those `targets` names) into
/// `built`, each stamped `source_snapshot_id` and `published_at_utc`; returns the rows it added.
///
/// # Errors
/// Returns an error when a stamp is not plain text or `DuckDB` refuses a statement.
pub fn build(
    connection: &Connection,
    all: bool,
    source_snapshot_id: &str,
    published_at_utc: &str,
) -> anyhow::Result<u64> {
    ensure!(
        is_plain(source_snapshot_id) && is_plain(published_at_utc),
        "the stamps {source_snapshot_id:?} and {published_at_utc:?} are not plain ids"
    );
    let before = count(connection, "SELECT count(*) FROM built")?;
    let targets = if all {
        "TRUE"
    } else {
        "pnu IN (SELECT pnu FROM targets)"
    };
    let scale = EARTH_RADIUS_M.to_radians().powi(2);
    let sql = fill(
        BUILD_SQL,
        &[
            ("targets", targets),
            ("scale", &format!("{scale:.6}")),
            ("min_share", &MIN_SHARE.to_string()),
            ("min_area", &format!("{MIN_AREA_M2:.1}")),
            ("page", &ZONE_PAGE_BOUND.to_string()),
            ("source_snapshot_id", source_snapshot_id),
            ("published_at_utc", published_at_utc),
        ],
    );
    let at = Instant::now();
    connection.execute_batch(&sql).map_err(|error| {
        anyhow::anyhow!(
            "DuckDB refused the regulation zones' document statement after {} ms: {error}",
            elapsed(at)
        )
    })?;
    Ok(count(connection, "SELECT count(*) FROM built")? - before)
}

/// The regulation zones lane as the shared driver builds it (`kind_versions_build`
/// `REGULATION_ZONES_BUILD`).
#[derive(Clone, Copy, Debug)]
pub struct RegulationZones;

/// The one regulation zones lane.
pub const REGULATION_ZONES: RegulationZones = RegulationZones;

impl KindVersionsStage for RegulationZones {
    fn section_column(&self) -> &'static str {
        SECTION_COLUMN
    }

    fn inputs(&self) -> Vec<&'static str> {
        vec![
            PARCEL_SOURCE.as_str(),
            ZONE_SOURCE.as_str(),
            CODE_CHANGE_SOURCE.as_str(),
        ]
    }

    // No input moves every document: the PNU and the polygon come from one served row, so a code
    // change re-keys nothing, and a zone's change reaches the parcels its boxes meet.
    fn whole_table_inputs(&self) -> Vec<&'static str> {
        Vec::new()
    }

    // The parcels are read by the served edition and the zones are polygons no PNU keys: no Silver is
    // a row set of it.
    fn row_sets(&self) -> Vec<RowSet> {
        Vec::new()
    }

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
                PARCELS_SQL,
                &[
                    ("parcels", &source.of(PARCEL_SOURCE.as_str())?),
                    ("edition", edition),
                    ("predicate", predicate),
                ],
            ),
            dir_text,
            &name,
        )?;
        let parcels_read = elapsed(at);
        let zones_read = read_zones(connection, source, suffix)?;
        Ok(BTreeMap::from([
            (PARCEL_SOURCE.to_string(), parcels_read),
            (ZONE_SOURCE.to_string(), zones_read),
        ]))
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
                "SELECT CAST(NULL AS VARCHAR) AS pnu, CAST(NULL AS BLOB) AS geometry_wkb, \
                 CAST(NULL AS DOUBLE) AS xmin, CAST(NULL AS DOUBLE) AS ymin, \
                 CAST(NULL AS DOUBLE) AS xmax, CAST(NULL AS DOUBLE) AS ymax WHERE FALSE"
                    .to_owned()
            },
            |held| format!("SELECT pnu, geometry_wkb, xmin, ymin, xmax, ymax FROM {held}"),
        );
        connection.execute_batch(&format!("CREATE OR REPLACE TABLE {name} AS {body};"))?;
        // The pieces are the new read's only: a base side is compared, never built.
        if suffix.is_empty() {
            connection.execute_batch(&fill(
                PART_PIECES_SQL,
                &[
                    ("into", PART_PIECES),
                    ("digits", &PART_DIGITS.to_string()),
                    ("parcels", &name),
                    ("pieces", PIECES),
                ],
            ))?;
        }
        count(connection, &format!("SELECT count(*) FROM {name}"))
    }

    fn part_tables(&self) -> Vec<&'static str> {
        vec![PART_PIECES]
    }

    fn pnu_spools(&self) -> Vec<&'static str> {
        vec![PARCELS]
    }

    fn changed_keys_sql(&self) -> Option<String> {
        let side = |table: &str| format!("(SELECT {ZONE_COLUMNS} FROM {table})");
        let changed =
            crate::row_fold::changed_keys_sql(&ZONE_KEYS, &side("rz_zones"), &side("rz_zones_old"));
        Some(fill(
            MOVED_ZONES_SQL,
            &[("changed", &changed), ("zone_keys", &ZONE_KEYS.join(", "))],
        ))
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
