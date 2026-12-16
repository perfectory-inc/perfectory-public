//! The six land sections of the parcel profile, each also its own by-PNU kind (root ADR-0193).
//!
//! 용도지역, 공시지가, 토지특성, 임야대장, 토지이동이력, 대지권.
//! A section's rows ([`land_section_row_sets`]), its lookup (the zone codes' anchors), its
//! refusals and its document statement live here once. The parcel profile (`parcel_panel_stage`)
//! composes the six into one row per served PNU; each kind's own build ([`LandSection`], one
//! `KindBuild` a kind) runs one of them and keeps a row only where the section is present, as the
//! Spark kind build did (`by_pnu_kind_silver_to_gold.py`: a served PNU whose section is not null
//! and not `[]`). Nothing is copied between the two (coordinator 2026-12-10: no second copy of a
//! section's rows).
//!
//! - `zonings_json`: 용도지역 verdicts of inclusion `1`·`2` (a `3` 접함 is dropped), each zone code
//!   resolved to its anchor by walking `silver.land_use_zone_code`'s parents (at most 16, the anchors
//!   [`ZONING_ANCHORS`], [`ZONING_URBAN_ROOT`] standing for itself; a code whose walk dies is
//!   dropped), collapsed per (PNU, zone code) with the lowest inclusion and the greatest trimmed
//!   name, ordered by inclusion then zone code.
//! - `price_json`: the newest 공시지가 by (year, month, price), the year, month and price read as
//!   integers as Spark's cast reads them (a fractional part dropped) and a row with a month outside
//!   1..=12, a year not above 0 or a negative price skipped.
//! - `characteristics_json`, `forest_ledger_json`: the parcel's one row with a finite, positive area
//!   (the forest's co-owner count absent or not negative); a PNU with two such rows is refused.
//! - `transfer_history_json`: one entry per (사유 순번, 필지 이력 순번), the smallest by its fields
//!   with a missing one first, ordered by the move date newest first (a missing one last), then both
//!   sequences descending; a row without a 필지 이력 순번 is refused.
//! - `land_rights_json`, `land_right_total`: one entry per (권리 일련번호, 동, 층, 호, 실) with a blank
//!   designation as `''`, the smallest by its other fields, the first [`LAND_RIGHT_PAGE_BOUND`] in that
//!   key's order and the count of all.
//!
//! Every PNU source reaches the served PNU the way every kind's rows do: the row sets are read by
//! their contracts' current rows and re-keyed to the served code by the shared spool
//! (`kind_versions_stage`, root ADR-0329 §3, the step root ADR-0646 PR E moves into the bridge). The
//! lineage is not read (`attached_via` is null), as the profile does not read it.

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::ensure;
use duckdb::Connection;

use crate::kind_versions_stage::{
    current_rows_query, elapsed, fill, is_plain, KindVersionsStage, RowSet, CODE_CHANGE_SOURCE,
    PARCEL_SOURCE, PLACE_IDS,
};
use crate::parcel_nearby_stage::Source;
use crate::place_id_join::BRIDGE_SOURCE;

/// The rows the six sections read and the statements they run: raised when a change here moves a
/// section's rows, so the parcel profile, which reaches this module, rebuilds too (root ADR-0653).
pub const CODE_VERSION: &str = "1";

/// 용도지역·지구 verdicts per parcel.
pub const ZONING_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_USE_PLAN.table_name;
/// The zone code list whose parent edges resolve an anchor.
pub const ZONE_CODE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_USE_ZONE_CODES.table_name;
/// 개별공시지가.
pub const PRICE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_INDIVIDUAL_PRICE.table_name;
/// 토지특성.
pub const CHARACTERISTIC_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_CHARACTERISTIC.table_name;
/// 임야대장.
pub const FOREST_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_FOREST_LEDGER.table_name;
/// 토지이동이력.
pub const TRANSFER_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_TRANSFER_HISTORY.table_name;
/// 토지 대지권 등록.
pub const LAND_RIGHT_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_RIGHT_REGISTRATION.table_name;

/// The resolved endpoints of a zone code's parent walk (`parcel_zoning_catalog_projection_load.rs`
/// `anchor_for`).
pub const ZONING_ANCHORS: [&str; 7] = [
    "UQA100", "UQA200", "UQA300", "UQA400", "UQB001", "UQC001", "UQD001",
];
/// The urban root, which stands for itself.
pub const ZONING_URBAN_ROOT: &str = "UQA001";
/// The longest parent walk (the loader's cycle guard).
// acceptance-gates: the parent walk's cycle guard (the loader's), not a bound on data.
pub const ZONING_ANCHOR_MAX_DEPTH: usize = 16;
/// The land rights a document lists at most (the API's page bound); the total counts them all.
// acceptance-gates: the API's page size, a shape of the document, not a bound on data.
pub const LAND_RIGHT_PAGE_BOUND: u32 = 200;
/// The zone codes a prepared table may hold: the list is about 2,540 codes (2026-11-22).
// acceptance-gates: what a prepared table may hold in memory, not a bound on data.
const ZONE_CODE_BOUND: i64 = 100_000;

/// The anchors a prepare leaves, one row per zone code that resolves.
const ZONE_ANCHORS_SQL: &str =
    "CREATE OR REPLACE TABLE zone_anchors@suffix@ (zone_code VARCHAR, anchor_code VARCHAR);";

/// A text field as the sections read it: trimmed of spaces, an empty one null.
const TRIMMED_OR_NULL: &str = "CASE WHEN trim(@x@, ' ') = '' THEN NULL ELSE trim(@x@, ' ') END";

/// An integer field written as text, read as Spark's string cast reads it: digits with a sign, and a
/// fractional part dropped (`1.5` is 1; `TRY_CAST` alone would round it to 2); null otherwise.
const INTEGER_TEXT: &str =
    "CASE WHEN regexp_full_match(trim(@x@, ' '), '[+-]?[0-9]+([.][0-9]*)?') \
    THEN TRY_CAST(split_part(trim(@x@, ' '), '.', 1) AS @type@) END";

/// The PNUs whose zone code's anchor moved between the two reads, on either side
/// ([`KindVersionsStage::changed_keys_sql`]): `@anchors@` is the anchors' keys that moved.
pub const MOVED_ANCHOR_PNUS_SQL: &str = "\
SELECT pnu FROM read_parquet('@dir@/zonings/*/*.parquet', hive_partitioning = false) \
  WHERE zone_code IN (SELECT zone_code FROM moved_anchors) \
UNION ALL SELECT pnu FROM read_parquet('@dir@/zonings_old/*/*.parquet', hive_partitioning = false) \
  WHERE zone_code IN (SELECT zone_code FROM moved_anchors)";

/// What a section's build refuses before it writes: a count of the offending rows over its row set
/// (`@targets@` the PNUs built), and why.
#[derive(Clone, Copy, Debug)]
pub struct Refusal {
    /// `SELECT` of one count.
    pub sql: &'static str,
    /// The Silver whose rows break the rule.
    pub source: &'static str,
    /// What the rule is, after "<source> carries <n> ".
    pub why: &'static str,
}

/// One land section: its row set, the view of its valid rows, its refusal and its document CTEs.
#[derive(Clone, Copy, Debug)]
pub struct LandSection {
    /// The row set it reads (one of [`land_section_row_sets`]).
    pub row_set: &'static str,
    /// Its content columns, in the kind line's order (`config/r2-connections.contract.json`
    /// `by_pnu_lanes`): the document, then a count where the line has one.
    pub columns: &'static [&'static str],
    /// The CTE of [`Self::ctes`] that holds one row per PNU that has the section.
    pub doc: &'static str,
    /// Its document CTEs (`<name> AS (...)`, comma-joined) over its row set, `@targets@` the PNUs
    /// built; the placeholders [`fills`] gives.
    pub ctes: &'static str,
    /// The temporary view of its valid rows the CTEs read, created before them and dropped after.
    pub view: Option<(&'static str, &'static str)>,
    /// What it refuses before it writes.
    pub refusal: Option<Refusal>,
    /// Whether it reads the zone codes' anchors ([`prepare_zone_anchors`]).
    pub reads_anchors: bool,
}

/// The 용도지역 section.
pub const LAND_ZONING: LandSection = LandSection {
    row_set: "zonings",
    columns: &["zonings_json"],
    doc: "zonings_doc",
    ctes: "\
z AS ( \
  SELECT pnu, zone_code, max(@zone_name@) AS zone_name, max(a.anchor_code) AS anchor_code, \
    min(inclusion_code) AS inclusion_code \
  FROM zonings JOIN zone_anchors a USING (zone_code) \
  WHERE inclusion_code IN ('1', '2') AND @targets@ GROUP BY pnu, zone_code), \
zonings_doc AS ( \
  SELECT pnu, to_json(list({'zone_code': zone_code, 'zone_name': zone_name, 'anchor_code': anchor_code, \
    'inclusion_code': inclusion_code} ORDER BY inclusion_code, zone_code))::VARCHAR AS zonings_json \
  FROM z GROUP BY pnu)",
    view: None,
    refusal: None,
    reads_anchors: true,
};

/// The 공시지가 section.
pub const LAND_PRICE: LandSection = LandSection {
    row_set: "prices",
    columns: &["price_json"],
    doc: "price_doc",
    ctes: "\
p AS ( \
  SELECT pnu, base_year, base_month, price_per_m2, announced_date, row_number() OVER ( \
    PARTITION BY pnu ORDER BY base_year DESC, base_month DESC, price_per_m2 DESC, \
    announced_date ASC NULLS FIRST) AS n \
  FROM (SELECT pnu, @year@ AS base_year, @month@ AS base_month, @price@ AS price_per_m2, \
          @announced@ AS announced_date FROM prices WHERE @targets@) \
  WHERE base_year > 0 AND base_month BETWEEN 1 AND 12 AND price_per_m2 >= 0), \
price_doc AS ( \
  SELECT pnu, to_json({'price_per_m2': price_per_m2, 'base_year': base_year, 'base_month': base_month, \
    'announced_date': announced_date})::VARCHAR AS price_json FROM p WHERE n = 1)",
    view: None,
    refusal: None,
    reads_anchors: false,
};

/// The 토지특성 section.
pub const LAND_CHARACTERISTICS: LandSection = LandSection {
    row_set: "characteristics",
    columns: &["characteristics_json"],
    doc: "characteristics_doc",
    ctes: "\
characteristics_doc AS ( \
  SELECT pnu, to_json({'land_category': land_category, 'area_m2': area_m2, \
    'land_use_situation': land_use_situation, 'terrain_height': terrain_height, \
    'terrain_shape': terrain_shape, 'road_contact': road_contact})::VARCHAR AS characteristics_json \
  FROM valid_characteristics)",
    view: Some((
        "valid_characteristics",
        "\
  SELECT pnu, land_category, CAST(area_m2 AS DOUBLE) AS area_m2, land_use_situation, terrain_height, \
    terrain_shape, road_contact \
  FROM characteristics \
  WHERE @targets@ AND NOT isnan(CAST(area_m2 AS DOUBLE)) AND CAST(area_m2 AS DOUBLE) > 0",
    )),
    refusal: Some(Refusal {
        sql: "SELECT count(*) - count(DISTINCT pnu) FROM valid_characteristics",
        source: CHARACTERISTIC_SOURCE.as_str(),
        why: DUPLICATE_ROWS,
    }),
    reads_anchors: false,
};

/// The 임야대장 section.
pub const LAND_FOREST_LEDGER: LandSection = LandSection {
    row_set: "forests",
    columns: &["forest_ledger_json"],
    doc: "forest_doc",
    ctes: "\
forest_doc AS ( \
  SELECT pnu, to_json({'land_category': land_category, 'area_m2': area_m2, \
    'ownership_kind': ownership_kind, 'ownership_kind_name': ownership_kind_name, \
    'co_owner_count': co_owner_count})::VARCHAR AS forest_ledger_json \
  FROM valid_forests)",
    view: Some((
        "valid_forests",
        "\
  SELECT pnu, land_category, CAST(area_m2 AS DOUBLE) AS area_m2, ownership_kind_code AS ownership_kind, \
    ownership_kind_name, CAST(co_owner_count AS INTEGER) AS co_owner_count \
  FROM forests \
  WHERE @targets@ AND NOT isnan(CAST(area_m2 AS DOUBLE)) AND CAST(area_m2 AS DOUBLE) > 0 \
    AND (co_owner_count IS NULL OR CAST(co_owner_count AS INTEGER) >= 0)",
    )),
    refusal: Some(Refusal {
        sql: "SELECT count(*) - count(DISTINCT pnu) FROM valid_forests",
        source: FOREST_SOURCE.as_str(),
        why: DUPLICATE_ROWS,
    }),
    reads_anchors: false,
};

/// The 토지이동이력 section.
pub const LAND_TRANSFER_HISTORY: LandSection = LandSection {
    row_set: "transfers",
    columns: &["transfer_history_json"],
    doc: "transfer_doc",
    ctes: "\
t AS ( \
  SELECT pnu, CAST(transfer_history_seq AS BIGINT) AS history_seq, \
    trim(parcel_history_seq, ' ') AS parcel_history_seq, reason_code, reason, moved_at, erased_at, \
    land_category, CAST(area_m2 AS DOUBLE) AS area_m2, closure_seq, row_number() OVER ( \
      PARTITION BY pnu, CAST(transfer_history_seq AS BIGINT), trim(parcel_history_seq, ' ') \
      ORDER BY reason_code ASC NULLS FIRST, reason ASC NULLS FIRST, moved_at ASC NULLS FIRST, \
        erased_at ASC NULLS FIRST, land_category ASC NULLS FIRST, \
        CAST(area_m2 AS DOUBLE) ASC NULLS FIRST, closure_seq ASC NULLS FIRST) AS n \
  FROM transfers WHERE @targets@), \
transfer_doc AS ( \
  SELECT pnu, to_json(list({'reason': reason, 'reason_code': reason_code, 'moved_at': moved_at, \
    'erased_at': erased_at, 'land_category': land_category, 'area_m2': area_m2, \
    'history_seq': history_seq, 'parcel_history_seq': parcel_history_seq, 'closure_seq': closure_seq} \
    ORDER BY moved_at DESC NULLS LAST, history_seq DESC, parcel_history_seq DESC))::VARCHAR \
    AS transfer_history_json \
  FROM t WHERE n = 1 GROUP BY pnu)",
    view: None,
    refusal: Some(Refusal {
        sql: "SELECT count(*) FROM transfers WHERE @targets@ \
              AND (parcel_history_seq IS NULL OR trim(parcel_history_seq, ' ') = '')",
        source: TRANSFER_SOURCE.as_str(),
        why: "rows without parcel_history_seq; the loader refuses these (ADR-0090 three-part \
              identity) and so does the build",
    }),
    reads_anchors: false,
};

/// The 대지권 section.
pub const LAND_RIGHTS: LandSection = LandSection {
    row_set: "land_rights",
    columns: &["land_rights_json", "land_right_total"],
    doc: "rights_doc",
    ctes: "\
r AS ( \
  SELECT pnu, right_serial_no, building_name, coalesce(dong_name, '') AS dong_name, \
    coalesce(floor_name, '') AS floor_name, coalesce(ho_name, '') AS ho_name, \
    coalesce(room_name, '') AS room_name, right_ratio, closure_kind_name AS closure_kind, \
    closure_kind_code \
  FROM land_rights WHERE @targets@), \
r1 AS ( \
  SELECT *, row_number() OVER (PARTITION BY pnu, right_serial_no, dong_name, floor_name, ho_name, \
    room_name ORDER BY building_name ASC NULLS FIRST, right_ratio ASC NULLS FIRST, \
    closure_kind_code ASC NULLS FIRST, closure_kind ASC NULLS FIRST) AS n FROM r), \
rights_doc AS ( \
  SELECT pnu, to_json(list_slice(list({'right_serial_no': right_serial_no, \
    'building_name': building_name, 'dong_name': dong_name, 'floor_name': floor_name, \
    'ho_name': ho_name, 'room_name': room_name, 'right_ratio': right_ratio, \
    'closure_kind': closure_kind, 'closure_kind_code': closure_kind_code} \
    ORDER BY right_serial_no ASC NULLS FIRST, dong_name, floor_name, ho_name, room_name), \
    1, @page@))::VARCHAR AS land_rights_json, CAST(count(*) AS BIGINT) AS land_right_total \
  FROM r1 WHERE n = 1 GROUP BY pnu)",
    view: None,
    refusal: None,
    reads_anchors: false,
};

/// The six sections, in the profile's order.
pub const LAND_SECTIONS: [&LandSection; 6] = [
    &LAND_ZONING,
    &LAND_PRICE,
    &LAND_CHARACTERISTICS,
    &LAND_FOREST_LEDGER,
    &LAND_TRANSFER_HISTORY,
    &LAND_RIGHTS,
];

/// Two valid rows of one parcel inside one snapshot.
const DUPLICATE_ROWS: &str =
    "duplicate PNU rows inside one snapshot: the loaders break such ties by \
    md5(row(...)), which is not portable, so the build refuses them";

/// One kind's documents: its section's present rows on the served PNUs of `@targets@`, each with
/// its parcel's place id (`place_id_join`, root ADR-0646 PR 6: the bake keys its packs by it).
const KIND_SQL: &str = "\
INSERT INTO built \
SELECT *, sha256(to_json({@digest@})::VARCHAR) AS row_digest, \
  '@source_snapshot_id@' AS source_snapshot_id, '@published_at_utc@' AS published_at_utc \
FROM (WITH @ctes@, served_doc AS (SELECT DISTINCT pnu FROM served WHERE @targets@) \
  SELECT d.pnu, @columns@, CAST(NULL AS VARCHAR) AS attached_via, places.place_id \
  FROM @doc@ d JOIN served_doc USING (pnu) LEFT JOIN @place_ids@ places ON places.pnu = d.pnu)";

/// The six land sections' row sets: 용도지역, 공시지가, 토지특성, 임야대장, 토지이동이력, 대지권.
///
/// Each is a Silver's current rows re-keyed to the served PNU. The parcel profile reads them through
/// this one function, and so does each section's own kind build (coordinator 12-10: no second copy
/// of a section's rows).
#[must_use]
pub fn land_section_row_sets() -> Vec<RowSet> {
    vec![
        row_set(
            "zonings",
            ZONING_SOURCE.as_str(),
            &["inclusion_code", "zone_code", "zone_name"],
            true,
        ),
        row_set(
            "prices",
            PRICE_SOURCE.as_str(),
            &["base_year", "base_month", "price_per_m2", "announced_date"],
            true,
        ),
        // Not distinct: two equal rows of a parcel are two rows, and the build refuses them.
        row_set(
            "characteristics",
            CHARACTERISTIC_SOURCE.as_str(),
            &[
                "land_category",
                "area_m2",
                "land_use_situation",
                "terrain_height",
                "terrain_shape",
                "road_contact",
            ],
            false,
        ),
        row_set(
            "forests",
            FOREST_SOURCE.as_str(),
            &[
                "land_category",
                "area_m2",
                "ownership_kind_code",
                "ownership_kind_name",
                "co_owner_count",
            ],
            false,
        ),
        row_set(
            "transfers",
            TRANSFER_SOURCE.as_str(),
            &[
                "transfer_history_seq",
                "parcel_history_seq",
                "reason_code",
                "reason",
                "moved_at",
                "erased_at",
                "land_category",
                "area_m2",
                "closure_seq",
            ],
            true,
        ),
        row_set(
            "land_rights",
            LAND_RIGHT_SOURCE.as_str(),
            &[
                "right_serial_no",
                "building_name",
                "dong_name",
                "floor_name",
                "ho_name",
                "room_name",
                "right_ratio",
                "closure_kind_name",
                "closure_kind_code",
            ],
            true,
        ),
    ]
}

/// One row set: its table, its Silver and the columns it keeps, each as it is.
fn row_set(
    name: &'static str,
    source: &'static str,
    columns: &[&'static str],
    distinct: bool,
) -> RowSet {
    RowSet {
        name,
        source,
        pnu: "pnu",
        reads: columns.to_vec(),
        columns: columns
            .iter()
            .map(|column| (format!("m.{column}"), *column))
            .collect(),
        joins: Vec::new(),
        prepared: false,
        distinct,
    }
}

/// The values of the sections' placeholders, `@targets@` the PNUs built.
#[must_use]
pub fn fills(targets: &str) -> Vec<(&'static str, String)> {
    let text = |field: &str| fill(TRIMMED_OR_NULL, &[("x", field)]);
    let integer =
        |field: &str, sql_type: &str| fill(INTEGER_TEXT, &[("x", field), ("type", sql_type)]);
    vec![
        ("zone_name", text("zone_name")),
        ("year", integer("base_year", "INTEGER")),
        ("month", integer("base_month", "INTEGER")),
        ("price", integer("price_per_m2", "BIGINT")),
        ("announced", text("announced_date")),
        ("page", LAND_RIGHT_PAGE_BOUND.to_string()),
        ("targets", targets.to_owned()),
    ]
}

/// Creates the views of the valid rows `sections` read, then refuses what any of them refuses.
///
/// # Errors
/// `DuckDB` refuses a statement, or a section's rows break its rule.
pub fn validate(
    connection: &Connection,
    sections: &[&LandSection],
    targets: &str,
) -> anyhow::Result<()> {
    for (name, select) in sections.iter().filter_map(|section| section.view) {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP VIEW {name} AS {};",
            fill(select, &[("targets", targets)])
        ))?;
    }
    for refusal in sections.iter().filter_map(|section| section.refusal) {
        let count: i64 =
            connection.query_row(&fill(refusal.sql, &[("targets", targets)]), [], |row| {
                row.get(0)
            })?;
        ensure!(
            count == 0,
            "{} carries {count} {}",
            refusal.source,
            refusal.why
        );
    }
    Ok(())
}

/// Drops the views [`validate`] created.
///
/// # Errors
/// `DuckDB` refuses the statement.
pub fn drop_views(connection: &Connection, sections: &[&LandSection]) -> anyhow::Result<()> {
    for (name, _) in sections.iter().filter_map(|section| section.view) {
        connection.execute_batch(&format!("DROP VIEW {name};"))?;
    }
    Ok(())
}

/// Leaves `zone_anchors<suffix>`: each current zone code's anchor by the loader's walk.
///
/// # Errors
/// The zone code list cannot be read or holds more codes than [`ZONE_CODE_BOUND`].
pub fn prepare_zone_anchors(
    connection: &Connection,
    source: &Source<'_>,
    suffix: &str,
) -> anyhow::Result<u64> {
    let at = Instant::now();
    let mut statement = connection.prepare(&format!(
        "SELECT ucode, parent_ucode FROM ({}) WHERE ucode IS NOT NULL \
         ORDER BY ucode, parent_ucode NULLS FIRST",
        current_rows_query(
            connection,
            source,
            ZONE_CODE_SOURCE.as_str(),
            &["ucode", "parent_ucode"],
            "TRUE"
        )?
    ))?;
    let codes: Vec<(String, Option<String>)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    ensure!(
        i64::try_from(codes.len())? <= ZONE_CODE_BOUND,
        "{ZONE_CODE_SOURCE} holds {} current codes, more than the {ZONE_CODE_BOUND} a prepared \
         table may hold",
        codes.len()
    );
    // A code the list repeats takes its last parent, in the order read.
    let parents: BTreeMap<String, Option<String>> = codes
        .into_iter()
        .map(|(code, parent)| {
            let parent = parent
                .map(|parent| parent.trim_matches(' ').to_owned())
                .filter(|parent| !parent.is_empty() && parent != "000000");
            (code, parent)
        })
        .collect();
    connection.execute_batch(&fill(ZONE_ANCHORS_SQL, &[("suffix", suffix)]))?;
    let mut appender = connection.appender(&format!("zone_anchors{suffix}"))?;
    for code in parents.keys() {
        if let Some(anchor) = anchor_of(code, &parents) {
            appender.append_row([code.as_str(), anchor.as_str()])?;
        }
    }
    appender.flush()?;
    drop(appender);
    Ok(elapsed(at))
}

/// The zone code's anchor by the loader's walk: the first anchor (or the urban root) up its
/// parents within [`ZONING_ANCHOR_MAX_DEPTH`] steps; `None` when the walk dies.
pub(crate) fn anchor_of(code: &str, parents: &BTreeMap<String, Option<String>>) -> Option<String> {
    let mut current = code.to_owned();
    for _ in 0..ZONING_ANCHOR_MAX_DEPTH {
        if ZONING_ANCHORS.contains(&current.as_str()) || current == ZONING_URBAN_ROOT {
            return Some(current);
        }
        current = parents.get(&current)?.clone()?;
    }
    None
}

/// The PNUs whose zone code's anchor moved, as a partial run's extra keys (`@dir@` the spools).
#[must_use]
pub fn moved_anchor_keys() -> String {
    format!(
        "WITH moved_anchors AS ({}) {MOVED_ANCHOR_PNUS_SQL}",
        crate::row_fold::changed_keys_sql(&["zone_code"], "zone_anchors", "zone_anchors_old")
    )
}

impl LandSection {
    /// The row set it reads (the tests hold that every section names one).
    fn own_row_set(&self) -> Option<RowSet> {
        land_section_row_sets()
            .into_iter()
            .find(|set| set.name == self.row_set)
    }

    /// A content column's `DuckDB` type: the document is text, a count a `BIGINT`.
    fn sql_type(column: &str) -> &'static str {
        if column.ends_with("_json") {
            "VARCHAR"
        } else {
            "BIGINT"
        }
    }
}

impl KindVersionsStage for LandSection {
    fn section_column(&self) -> &'static str {
        self.columns[0]
    }

    fn inputs(&self) -> Vec<&'static str> {
        let mut inputs = vec![PARCEL_SOURCE.as_str()];
        inputs.extend(self.own_row_set().map(|set| set.source));
        if self.reads_anchors {
            inputs.push(ZONE_CODE_SOURCE.as_str());
        }
        inputs.push(CODE_CHANGE_SOURCE.as_str());
        inputs.push(BRIDGE_SOURCE.as_str());
        inputs
    }

    // The land use plan alone is 402,659,127 rows (2026-11-22): every row set keys its versions by
    // the PNU, so each 시도 chooses its own current rows, as the profile does.
    fn current_rows_per_region(&self) -> bool {
        true
    }

    fn changed_keys_sql(&self) -> Option<String> {
        self.reads_anchors.then(moved_anchor_keys)
    }

    fn row_sets(&self) -> Vec<RowSet> {
        self.own_row_set().into_iter().collect()
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    fn prepare(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        suffix: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        let mut read_millis = BTreeMap::new();
        if self.reads_anchors {
            read_millis.insert(
                ZONE_CODE_SOURCE.to_string(),
                prepare_zone_anchors(connection, source, suffix)?,
            );
        }
        Ok(read_millis)
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        let columns = self
            .columns
            .iter()
            .map(|column| format!("{column} {}", Self::sql_type(column)))
            .collect::<Vec<_>>()
            .join(", ");
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE built (pnu VARCHAR, {columns}, attached_via VARCHAR, \
             place_id VARCHAR, row_digest VARCHAR, source_snapshot_id VARCHAR, \
             published_at_utc VARCHAR);"
        ))?;
        Ok(())
    }

    fn build(
        &self,
        connection: &Connection,
        all: bool,
        source_snapshot_id: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<()> {
        ensure!(
            is_plain(source_snapshot_id) && is_plain(published_at_utc),
            "the stamps {source_snapshot_id:?} and {published_at_utc:?} are not plain ids"
        );
        let targets = if all {
            "TRUE"
        } else {
            "pnu IN (SELECT pnu FROM targets)"
        };
        validate(connection, &[self], targets)?;
        // The fingerprint is of the content columns and the place id with the null `attached_via`
        // left out, as the other kinds' (`land_ownership_stage`).
        let digest = std::iter::once("pnu")
            .chain(self.columns.iter().copied())
            .chain(std::iter::once("place_id"))
            .map(|column| format!("'{column}': {column}"))
            .collect::<Vec<_>>()
            .join(", ");
        let columns = self
            .columns
            .iter()
            .map(|column| format!("d.{column}"))
            .collect::<Vec<_>>()
            .join(", ");
        let statement = KIND_SQL
            .replace("@ctes@", self.ctes)
            .replace("@doc@", self.doc)
            .replace("@columns@", &columns)
            .replace("@digest@", &digest);
        let filled = fills(targets);
        let mut values: Vec<(&str, &str)> = filled
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        values.push(("place_ids", PLACE_IDS));
        values.push(("source_snapshot_id", source_snapshot_id));
        values.push(("published_at_utc", published_at_utc));
        let at = Instant::now();
        connection
            .execute_batch(&fill(&statement, &values))
            .map_err(|error| {
                anyhow::anyhow!(
                    "DuckDB refused the {} section's document statement after {} ms: {error}",
                    self.row_set,
                    elapsed(at)
                )
            })?;
        drop_views(connection, &[self])
    }
}

#[cfg(test)]
mod tests;
