//! The twin of `building_panel_silver_to_gold.py` (root ADR-0100, ADR-0646 PR 4a).
//!
//! The shared Gold versions driver builds it as the building profile, `gold.building_profile`
//! (owner 2026-12-10: the profile, not the panel).
//!
//! One row per PNU a title or a unit names, each holding two JSON documents shaped as the Spark job
//! writes them:
//!
//! - `buildings_json`: the titles on the PNU, ordered by register key, each with its floors (ordered by
//!   floor row id), its rooftop (a rooftop floor; the common rooftop areas of the title and of the
//!   units whose evidenced link names it, summed, their uses joined by ` · `) and the units its
//!   evidenced links place under it (ordered by 동, 호 and id).
//! - `unlinked_units_json`: the units no evidenced link places, under their own PNU.
//!
//! A unit's area, use and structure are its exclusive areas' (the sum; the largest row's use and
//! structure); its price history is every (reference date, price) of the price table's current
//! rows, newest first. Catalog ids are the catalog domain's `UUIDv8` (`building_unit_placement`).
//!
//! Every register row is read under the served code (`unit_price_stage::register`: the shared
//! renumbering), so a register that gives a merged 시도's code (12, root ADR-0646 §1) is served under
//! the code its parcel is served by, and every PNU a document carries (`parcel_id`, `unit_pnu`) is that
//! one. The Silver rows are the contracts' current rows. What the Spark job refuses is refused: a PNU
//! off the grammar, a repeated register key, floor row id or area row id, an area or floor area not
//! finite and non-negative, a floor count outside 0..=32767, a repeated or invalid price.
//!
//! What the lane gives the driver: every input read once, nationally, in [`KindVersionsStage::spool_more`],
//! and spooled by the 시도 of the PNU each row's document is (a floor and a building under their
//! title's, a unit under its building's when linked, its own otherwise); a 시도 of it loaded and
//! built a 시군구 at a time. Every run builds every row (any input moves every document); the
//! commit appends only the keys whose rows changed. The documents are written as `DuckDB` writes
//! JSON; the takeover verdict (T17, one 시도) compares them with Spark's as values.

use std::{collections::BTreeMap, time::Instant};

use anyhow::{ensure, Context};
use duckdb::Connection;
use sha2::{Digest, Sha256};

use crate::building_unit_placement::{
    self, catalog_digest_sql, catalog_id_sql, evidence_valid_sql,
};
use crate::duckdb_parquet_stage::with_contract_columns;
use crate::kind_versions_stage::{
    elapsed, fill, is_plain, spool_by_sido, KindVersionsStage, NationalCheck, RowSet,
    CODE_CHANGE_SOURCE, PARCEL_SOURCE, SHARED_SQL,
};
use crate::parcel_nearby_stage::Source;
use crate::unit_price_stage::{
    current_prices, pnu_pattern, refuse_prices, register, PRICE_SOURCE, TITLE_SOURCE, UNIT_SOURCE,
};

/// The floors of a title: every floor of a register's newest version (its contract keeps the ties).
pub const FLOOR_SOURCE: &str = "silver.building_register_floor";
/// The areas of a unit or a title.
pub const AREA_SOURCE: &str = "silver.building_register_unit_area";

/// The spools (and a 시도's tables) the build reads, each with the PNU of the document its row is in.
const BUILDINGS: &str = "profile_buildings";
const FLOORS: &str = "profile_floors";
const UNITS: &str = "profile_units";
const UNIT_PNUS: &str = "profile_unit_pnus";
const PRICES: &str = "profile_prices";
/// The price table's current rows as the spool read them once (`read_prices`).
const PRICE_ROWS_FILE: &str = "profile_price_rows.parquet";
/// What the read dropped, `(name, breaches, judged)`, for the checks that report it.
const READ_COUNTS: &str = "building_profile_read";
const WITHOUT_PNU: &str = "register_rows_without_pnu";
const UNLINKED_FLOORS: &str = "floors_without_a_title";
const UNLINKED_UNITS: &str = "units_without_an_evidenced_building";
/// What the rules are; part of the build's code version.
const RULES_VERSION: &str = "building-profile-duckdb-v1";
const WHOLE_RUNS: &str =
    "the building profile builds every row on every run (any input moves every document): it reads no base side";

/// The title columns the documents read (`BUILD_COLUMNS` of the Spark job).
const TITLE_COLUMNS: [&str; 10] = [
    "mgm_bldrgst_pk",
    "pnu",
    "purpose_code_raw",
    "purpose_name_raw",
    "structure_code_raw",
    "structure_name_raw",
    "floor_area_m2",
    "ground_floor_count",
    "basement_floor_count",
    "approval_year",
];
/// The unit columns beside the evidence policy's.
const UNIT_COLUMNS: [&str; 9] = [
    "mgm_bldrgst_pk",
    "pnu",
    "building_mgm_bldrgst_pk",
    "dong_join_name",
    "dong_name_raw",
    "unit_label_ko",
    "unit_name_raw",
    "floor_number",
    "floor_kind",
];
const FLOOR_COLUMNS: [&str; 6] = [
    "mgm_bldrgst_pk",
    "floor_row_id",
    "floor_kind",
    "floor_number",
    "floor_index",
    "floor_display_ko",
];
const AREA_COLUMNS: [&str; 7] = [
    "mgm_bldrgst_pk",
    "area_row_id",
    "area_kind",
    "area_m2",
    "usage_name_raw",
    "structure_name_raw",
    "floor_kind",
];

/// A text column trimmed of spaces, an empty one null (`text_or_null`).
fn text(column: &str) -> String {
    format!("CASE WHEN trim({column}, ' ') = '' THEN NULL ELSE trim({column}, ' ') END")
}

/// The titles as the placement reads them (key, PNU, catalog id), from the wide title rows.
const TITLES_SQL: &str = "\
CREATE OR REPLACE TABLE profile_titles AS \
SELECT mgm_bldrgst_pk, pnu, @id@ AS id FROM (SELECT *, @digest@ AS d FROM profile_title_rows);";

/// What the Spark job refuses of the titles: a floor area not finite and non-negative, a floor
/// count outside the canonical range.
const TITLE_REFUSALS_SQL: &str = "\
SELECT count(*) FILTER (WHERE isnan(CAST(floor_area_m2 AS DOUBLE)) OR isinf(CAST(floor_area_m2 AS DOUBLE)) \
         OR floor_area_m2 < 0), \
       count(*) FILTER (WHERE ground_floor_count < 0 OR ground_floor_count > 32767 \
         OR basement_floor_count < 0 OR basement_floor_count > 32767) \
FROM profile_title_rows";

/// A table's rows that repeat or lack the identity `@key@` (`assert_unique`).
const KEY_REFUSALS_SQL: &str = "\
SELECT (SELECT count(*) - count(DISTINCT @key@) FROM @table@), \
       (SELECT count(*) FROM @table@ WHERE @key@ IS NULL OR trim(CAST(@key@ AS VARCHAR), ' ') = '')";

/// Each unit's exclusive area (the sum, as the Spark job sums it in decimal) and the use and
/// structure of its largest exclusive row (`unit_areas`).
const UNIT_AREAS_SQL: &str = "\
CREATE OR REPLACE TABLE profile_unit_areas AS \
WITH ex AS (SELECT * FROM profile_area_rows WHERE area_kind = 'exclusive'), \
sums AS (SELECT mgm_bldrgst_pk, CAST(sum(CAST(area_m2 AS DECIMAL(38, 6))) AS DOUBLE) AS exclusive_area_m2 \
  FROM ex GROUP BY mgm_bldrgst_pk), \
top AS (SELECT mgm_bldrgst_pk, usage_name_raw AS usage_name, structure_name_raw AS structure_name \
  FROM (SELECT *, row_number() OVER (PARTITION BY mgm_bldrgst_pk ORDER BY area_m2 DESC NULLS LAST, \
    usage_name_raw ASC NULLS LAST, structure_name_raw ASC NULLS LAST) AS n FROM ex) WHERE n = 1) \
SELECT * FROM sums JOIN top USING (mgm_bldrgst_pk);";

/// The common rooftop areas of each title: its own and those of the units whose evidenced link
/// names it, summed, their uses distinct, sorted and joined.
const ROOFS_SQL: &str = "\
CREATE OR REPLACE TABLE profile_roofs AS \
SELECT coalesce(l.title_pk, a.mgm_bldrgst_pk) AS building_pk, \
  CAST(sum(CAST(a.area_m2 AS DECIMAL(38, 6))) AS DOUBLE) AS rooftop_area_m2, \
  array_to_string(list_sort(list_distinct(list(@usage@))), ' · ') AS rooftop_usage \
FROM (SELECT * FROM profile_area_rows WHERE area_kind = 'common' AND floor_kind = 'rooftop') a \
LEFT JOIN (SELECT mgm_bldrgst_pk AS unit_pk, CASE WHEN @valid@ THEN u.building_mgm_bldrgst_pk END AS title_pk \
  FROM profile_unit_rows u) l ON l.unit_pk = a.mgm_bldrgst_pk \
GROUP BY 1;";

/// The prices of the placed units, under the PNU whose document carries the unit: a unit's history
/// is an ordered list, which does not spill, so it is aggregated in the build, one 시군구 at a time
/// (`kind_versions_parts`), never nationally.
const PRICES_QUERY: &str = "\
SELECT pl.serving_pnu AS pnu, p.mgm_bldrgst_pk, p.base_date, p.price_won \
FROM profile_price_rows p JOIN profile_placed_part pl USING (mgm_bldrgst_pk)";

/// The buildings, under their title's PNU.
const BUILDINGS_QUERY: &str = "\
SELECT t.pnu, t.mgm_bldrgst_pk AS register_pk, ti.id, @parcel_id@ AS parcel_id, \
  @purpose_code@ AS purpose_code, @purpose_name@ AS purpose_name, \
  @structure_code@ AS structure_code, @structure_name@ AS structure_name, \
  CASE WHEN t.floor_area_m2 > 0 THEN CAST(t.floor_area_m2 AS DOUBLE) END AS floor_area_m2, \
  t.ground_floor_count AS stories, coalesce(t.basement_floor_count, 0) AS below_ground_floors, \
  r.rooftop_area_m2, coalesce(r.rooftop_usage, '') AS rooftop_usage, t.approval_year AS built_year \
FROM (SELECT *, @parcel_digest@ AS pd FROM profile_title_rows) t \
JOIN profile_titles ti USING (mgm_bldrgst_pk) \
LEFT JOIN profile_roofs r ON r.building_pk = t.mgm_bldrgst_pk";

/// The floors, under their title's PNU; a floor of no title is in no document.
const FLOORS_QUERY: &str = "\
SELECT t.pnu, f.mgm_bldrgst_pk, f.floor_row_id, f.floor_kind, f.floor_number, f.floor_index, \
  f.floor_display_ko \
FROM profile_floor_rows f JOIN profile_titles t USING (mgm_bldrgst_pk)";

/// The units, under the PNU whose document carries them (`building_unit_placement`), each with
/// the fields the Spark job nests (`build_units`).
const UNITS_QUERY: &str = "\
SELECT pl.serving_pnu AS pnu, pl.building_id IS NOT NULL AS linked, pl.building_id, \
  coalesce(u.dong_name_raw, '') AS dong_name, coalesce(u.unit_label_ko, u.unit_name_raw, '') AS ho_name, \
  pl.unit_id AS id, @parcel_id@ AS parcel_id, u.mgm_bldrgst_pk AS register_pk, \
  CASE WHEN @valid@ THEN @building_register_pk@ END AS building_register_pk, \
  coalesce(u.dong_join_name, '') AS building_name, \
  CASE WHEN u.floor_number IS NULL THEN '' \
       WHEN u.floor_kind = 'basement' THEN '지하 ' || CAST(u.floor_number AS VARCHAR) || '층' \
       WHEN u.floor_kind = 'rooftop' THEN '옥탑' \
       ELSE CAST(u.floor_number AS VARCHAR) || '층' END AS floor_label, \
  a.exclusive_area_m2, coalesce(a.usage_name, '') AS usage_name, \
  coalesce(a.structure_name, '') AS structure_name, \
  to_json(@evidence@)::VARCHAR AS building_link_evidence, u.pnu AS unit_pnu \
FROM (SELECT *, @parcel_digest@ AS pd FROM profile_unit_rows) u \
JOIN profile_placed_part pl USING (mgm_bldrgst_pk) \
LEFT JOIN profile_unit_areas a USING (mgm_bldrgst_pk)";

/// The PNUs the units name: a PNU whose units hang off another PNU's building still has a row.
const UNIT_PNUS_QUERY: &str = "SELECT DISTINCT pnu FROM profile_unit_rows";

/// A 시도's tables when its spool holds no row.
const EMPTY_TABLES: [(&str, &str); 5] = [
    (
        BUILDINGS,
        "pnu VARCHAR, register_pk VARCHAR, id VARCHAR, parcel_id VARCHAR, purpose_code VARCHAR, \
         purpose_name VARCHAR, structure_code VARCHAR, structure_name VARCHAR, floor_area_m2 DOUBLE, \
         stories INTEGER, below_ground_floors INTEGER, rooftop_area_m2 DOUBLE, rooftop_usage VARCHAR, \
         built_year INTEGER",
    ),
    (
        FLOORS,
        "pnu VARCHAR, mgm_bldrgst_pk VARCHAR, floor_row_id VARCHAR, floor_kind VARCHAR, \
         floor_number INTEGER, floor_index INTEGER, floor_display_ko VARCHAR",
    ),
    (
        UNITS,
        "pnu VARCHAR, linked BOOLEAN, building_id VARCHAR, dong_name VARCHAR, ho_name VARCHAR, \
         id VARCHAR, parcel_id VARCHAR, register_pk VARCHAR, building_register_pk VARCHAR, \
         building_name VARCHAR, floor_label VARCHAR, exclusive_area_m2 DOUBLE, usage_name VARCHAR, \
         structure_name VARCHAR, building_link_evidence VARCHAR, unit_pnu VARCHAR",
    ),
    (UNIT_PNUS, "pnu VARCHAR"),
    (
        PRICES,
        "pnu VARCHAR, mgm_bldrgst_pk VARCHAR, base_date VARCHAR, price_won BIGINT",
    ),
];

/// `built`: the content columns of `gold.building_panel` and its digest.
const BUILT_TABLE: &str = "CREATE OR REPLACE TABLE built (pnu VARCHAR, buildings_json VARCHAR, \
    unlinked_units_json VARCHAR, row_digest VARCHAR, source_snapshot_id VARCHAR, published_at_utc VARCHAR);";

/// One unit as the Spark job nests it, its fields in its order.
const UNIT_OBJECT: &str = "{'dong_name': dong_name, 'ho_name': ho_name, 'id': id, 'parcel_id': parcel_id, \
  'building_id': building_id, 'register_pk': register_pk, 'building_register_pk': building_register_pk, \
  'building_name': building_name, 'floor_label': floor_label, 'exclusive_area_m2': exclusive_area_m2, \
  'usage_name': usage_name, 'structure_name': structure_name, \
  'official_price_history': official_price_history::JSON, \
  'building_link_evidence': building_link_evidence::JSON, 'unit_pnu': unit_pnu}";

/// The loaded 시도's documents, one row per PNU, inserted into `built` with their `row_digest` of the
/// content alone (root ADR-0099).
const DOCUMENT_SQL: &str = "\
INSERT INTO built \
WITH histories AS ( \
  SELECT mgm_bldrgst_pk, to_json(list({'base_date': base_date, 'price_won': price_won} \
    ORDER BY base_date DESC, price_won DESC))::VARCHAR AS official_price_history \
  FROM profile_prices GROUP BY mgm_bldrgst_pk), \
units AS ( \
  SELECT u.*, coalesce(h.official_price_history, '[]') AS official_price_history \
  FROM profile_units u LEFT JOIN histories h ON h.mgm_bldrgst_pk = u.register_pk), \
floor_docs AS ( \
  SELECT mgm_bldrgst_pk, to_json(list({'floor_row_id': floor_row_id, 'floor_kind': floor_kind, \
    'floor_number': floor_number, 'floor_index': floor_index, 'floor_display_ko': floor_display_ko} \
    ORDER BY floor_row_id)) AS floors, coalesce(bool_or(floor_kind = 'rooftop'), FALSE) AS has_rooftop \
  FROM profile_floors GROUP BY mgm_bldrgst_pk), \
linked_units AS ( \
  SELECT pnu, building_id, to_json(list(@unit@ ORDER BY dong_name, ho_name, id)) AS units \
  FROM units WHERE linked GROUP BY pnu, building_id), \
unlinked AS ( \
  SELECT pnu, to_json(list(@unit@ ORDER BY dong_name, ho_name, id)) AS unlinked_units \
  FROM units WHERE NOT linked GROUP BY pnu), \
buildings AS ( \
  SELECT b.pnu, to_json(list({'register_pk': b.register_pk, 'id': b.id, 'parcel_id': b.parcel_id, \
    'purpose_code': b.purpose_code, 'purpose_name': b.purpose_name, \
    'structure_code': b.structure_code, 'structure_name': b.structure_name, \
    'floor_area_m2': b.floor_area_m2, 'stories': b.stories, 'below_ground_floors': b.below_ground_floors, \
    'has_rooftop': coalesce(f.has_rooftop, FALSE), 'rooftop_area_m2': b.rooftop_area_m2, \
    'rooftop_usage': b.rooftop_usage, 'built_year': b.built_year, \
    'floors': coalesce(f.floors, '[]'::JSON), 'units': coalesce(u.units, '[]'::JSON)} \
    ORDER BY b.register_pk)) AS buildings \
  FROM profile_buildings b \
  LEFT JOIN floor_docs f ON f.mgm_bldrgst_pk = b.register_pk \
  LEFT JOIN linked_units u ON u.pnu = b.pnu AND u.building_id = b.id \
  GROUP BY b.pnu), \
keys AS (SELECT pnu FROM profile_buildings UNION SELECT pnu FROM profile_unit_pnus), \
docs AS ( \
  SELECT k.pnu, coalesce(b.buildings, '[]'::JSON)::VARCHAR AS buildings_json, \
    coalesce(n.unlinked_units, '[]'::JSON)::VARCHAR AS unlinked_units_json \
  FROM keys k LEFT JOIN buildings b USING (pnu) LEFT JOIN unlinked n USING (pnu)) \
SELECT pnu, buildings_json, unlinked_units_json, \
  sha256(to_json({'pnu': pnu, 'buildings_json': buildings_json, \
    'unlinked_units_json': unlinked_units_json})::VARCHAR) AS row_digest, \
  '@source_snapshot_id@' AS source_snapshot_id, '@published_at_utc@' AS published_at_utc \
FROM docs";

/// The catalog parcel id of the PNU whose digest is `pd` (`canonical_id("parcel", pnu)`).
fn parcel_id() -> String {
    catalog_id_sql("pd")
}

/// The unit's link evidence as the Spark job nests it (`verified_building_links`): each policy column
/// trimmed (an empty one null), the reason the one an unevidenced link is given.
fn evidence_sql() -> anyhow::Result<String> {
    let policy = building_unit_placement::policy()?;
    let valid = evidence_valid_sql("u")?;
    let fields = policy
        .columns
        .iter()
        .map(|column| {
            ensure!(is_plain(column), "the evidence column {column:?} is not a plain name");
            let value = text(&format!("u.{column}"));
            Ok(if column == "building_link_reason" {
                format!(
                    "'{column}': CASE WHEN u.building_mgm_bldrgst_pk IS NOT NULL AND NOT coalesce({valid}, FALSE) \
                     THEN coalesce({value}, 'unverified_building_link_evidence') ELSE {value} END"
                )
            } else {
                format!("'{column}': {value}")
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(format!("{{{}}}", fields.join(", ")))
}

/// The statements as they run, the generated parts filled in.
fn filled() -> anyhow::Result<[String; 7]> {
    let valid = evidence_valid_sql("u")?;
    Ok([
        fill(
            TITLES_SQL,
            &[
                ("digest", &catalog_digest_sql("building", "mgm_bldrgst_pk")),
                ("id", &catalog_id_sql("d")),
            ],
        ),
        UNIT_AREAS_SQL.to_owned(),
        fill(
            ROOFS_SQL,
            &[("usage", &text("a.usage_name_raw")), ("valid", &valid)],
        ),
        fill(
            BUILDINGS_QUERY,
            &[
                ("parcel_digest", &catalog_digest_sql("parcel", "pnu")),
                ("parcel_id", &parcel_id()),
                ("purpose_code", &text("t.purpose_code_raw")),
                ("purpose_name", &text("t.purpose_name_raw")),
                ("structure_code", &text("t.structure_code_raw")),
                ("structure_name", &text("t.structure_name_raw")),
            ],
        ),
        FLOORS_QUERY.to_owned(),
        fill(
            UNITS_QUERY,
            &[
                ("parcel_digest", &catalog_digest_sql("parcel", "pnu")),
                ("parcel_id", &parcel_id()),
                ("valid", &valid),
                ("building_register_pk", &text("u.building_mgm_bldrgst_pk")),
                ("evidence", &evidence_sql()?),
            ],
        ),
        fill(DOCUMENT_SQL, &[("unit", UNIT_OBJECT)]),
    ])
}

/// The build's code version: a change of it rebuilds every row.
#[must_use]
pub fn code_version() -> String {
    let mut hash = Sha256::new();
    let generated = filled().map_or_else(|error| vec![error.to_string()], |texts| texts.to_vec());
    let texts = [
        RULES_VERSION,
        TITLE_REFUSALS_SQL,
        KEY_REFUSALS_SQL,
        UNIT_PNUS_QUERY,
        PRICES_QUERY,
        BUILT_TABLE,
    ]
    .into_iter()
    .chain(SHARED_SQL)
    .map(str::to_owned)
    .chain(generated)
    .chain([pnu_pattern().map_or_else(|error| error.to_string(), str::to_owned)])
    .chain(building_unit_placement::code_texts());
    for text in texts {
        hash.update(text.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn count(connection: &Connection, sql: &str) -> anyhow::Result<u64> {
    let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
    Ok(u64::try_from(value)?)
}

/// The current rows of `table` at `source`, projecting `columns`, by its contract's one
/// rendering: the newest rows per key, or the newest edition (the floors' generation).
fn current(
    connection: &Connection,
    source: &Source<'_>,
    table: &str,
    columns: &[&str],
) -> anyhow::Result<String> {
    let contract = lakehouse_domain::industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))?;
    let read = with_contract_columns(connection, contract, &source.of(table)?)?;
    if let Some(latest) = contract.current_row_latest() {
        ensure!(
            contract.current_row_predicate.is_none(),
            "{table} selects its current rows by a predicate too"
        );
        return Ok(latest.current_rows_sql(&read, columns, "TRUE"));
    }
    contract
        .newest_edition_sql(&read, columns, "TRUE")
        .with_context(|| {
            format!("{table} keeps neither versions per key nor editions read newest first")
        })
}

/// Refuses `table` (of `name`) when its identity `key` repeats or is absent.
fn refuse_keys(connection: &Connection, table: &str, key: &str, name: &str) -> anyhow::Result<()> {
    let (repeated, absent): (i64, i64) = connection.query_row(
        &fill(KEY_REFUSALS_SQL, &[("table", table), ("key", key)]),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        repeated == 0 && absent == 0,
        "{name} has duplicate identity [\"{key}\"] ({repeated} repeated, {absent} without one)"
    );
    Ok(())
}

/// Reads the floors and the unit areas at `source`.
///
/// Each is read by its contract's current rows into `profile_floor_rows` and `profile_area_rows`,
/// refusing what the Spark job refuses; each input's read time goes into `read_millis`.
fn read_details(
    connection: &Connection,
    source: &Source<'_>,
    read_millis: &mut BTreeMap<String, u64>,
) -> anyhow::Result<()> {
    let at = Instant::now();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE profile_floor_rows AS {};",
        current(connection, source, FLOOR_SOURCE, &FLOOR_COLUMNS)?
    ))?;
    read_millis.insert(FLOOR_SOURCE.to_owned(), elapsed(at));
    refuse_keys(
        connection,
        "profile_floor_rows",
        "floor_row_id",
        FLOOR_SOURCE,
    )?;

    let at = Instant::now();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE profile_area_rows AS {};",
        current(connection, source, AREA_SOURCE, &AREA_COLUMNS)?
    ))?;
    read_millis.insert(AREA_SOURCE.to_owned(), elapsed(at));
    refuse_keys(connection, "profile_area_rows", "area_row_id", AREA_SOURCE)?;
    let bad_areas = count(
        connection,
        "SELECT count(*) FROM profile_area_rows WHERE isnan(CAST(area_m2 AS DOUBLE)) \
         OR isinf(CAST(area_m2 AS DOUBLE)) OR area_m2 < 0",
    )?;
    ensure!(
        bad_areas == 0,
        "area_m2 must be finite and non-negative ({bad_areas} areas)"
    );
    Ok(())
}

/// Reads the prices at `source` once, by their contract's current rows, into a file under
/// `dir_text` that `profile_price_rows` reads, refusing what the Spark job refuses; the read time
/// goes into `read_millis`.
///
/// The price table's current rows are every unit's every reference date (188,703,587 rows of
/// 202606, 2026-12-11): a table of them in the engine would hold the memory every other statement
/// of the spool needs, so they are written once and read from the file.
fn read_prices(
    connection: &Connection,
    source: &Source<'_>,
    dir_text: &str,
    read_millis: &mut BTreeMap<String, u64>,
) -> anyhow::Result<()> {
    let at = Instant::now();
    let file = format!("{dir_text}/{PRICE_ROWS_FILE}");
    connection.execute_batch(&format!(
        "COPY ({}) TO '{file}' (FORMAT parquet, COMPRESSION zstd); \
         CREATE OR REPLACE VIEW profile_price_rows AS SELECT * FROM read_parquet('{file}');",
        current_prices(
            connection,
            source,
            &["mgm_bldrgst_pk", "base_date", "price_won"]
        )?
    ))?;
    read_millis.insert(PRICE_SOURCE.to_owned(), elapsed(at));
    refuse_prices(connection, "profile_price_rows")
}

/// What the engine holds before `step` (`duckdb_memory()`: in memory and spilled), logged.
fn log_memory(connection: &Connection, step: &str) -> anyhow::Result<()> {
    let (held, spilled): (i64, i64) = connection.query_row(
        "SELECT sum(memory_usage_bytes)::BIGINT, sum(temporary_storage_bytes)::BIGINT FROM duckdb_memory()",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    tracing::info!(step, held, spilled, "building profile spool");
    Ok(())
}

/// Writes `query` as the spool `name` one 시도 of the placed units at a time, the layout
/// [`spool_by_sido`] writes.
///
/// `query` joins `profile_placed_part`: the placed units of one 시도, the view taking each 시도 in
/// turn. A unit's rows (its document's fields, its prices) are joined from the national files,
/// and one statement over every unit held the joins and the 시도 buffers of 19,902,649 units at
/// once: on 2026-12-12 nine runs ran out of the 9.4 GiB spooling the units.
fn spool_by_placed_sido(
    connection: &Connection,
    query: &str,
    dir_text: &str,
    name: &str,
) -> anyhow::Result<()> {
    let unplaced = count(
        connection,
        "SELECT count(*) FROM profile_placed WHERE serving_pnu IS NULL",
    )?;
    ensure!(unplaced == 0, "{unplaced} placed units have no serving PNU");
    let sidos: Vec<String> = connection
        .prepare("SELECT DISTINCT substr(serving_pnu, 1, 2) FROM profile_placed ORDER BY 1")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for sido in sidos {
        ensure!(
            sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()),
            "{sido:?} is not a 시도 code"
        );
        let part = format!("{dir_text}/{name}/sido={sido}");
        std::fs::create_dir_all(&part).with_context(|| format!("cannot create {part}"))?;
        log_memory(connection, &format!("{name} {sido}"))?;
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE VIEW profile_placed_part AS \
                 SELECT * FROM profile_placed WHERE substr(serving_pnu, 1, 2) = '{sido}'; \
                 COPY ({query}) TO '{part}/data_0.parquet' (FORMAT parquet, COMPRESSION zstd);"
            ))
            .with_context(|| format!("spooling {name} of 시도 {sido}"))?;
    }
    connection.execute_batch("DROP VIEW IF EXISTS profile_placed_part;")?;
    Ok(())
}

/// Moves each of `tables` out of the engine into a Parquet file under `dir_text`, a view of the
/// same name reading it.
///
/// The spool holds the national registers at once (19,902,649 units, 8,081,287 titles): kept as
/// tables in the in-memory engine they are held uncompressed and leave the statements that join
/// them no room; on 2026-12-12 three runs ran out of the 9.4 GiB spooling the units with the tables
/// held. A file is compressed and read only by the statement that scans it.
fn park(connection: &Connection, dir_text: &str, tables: &[&str]) -> anyhow::Result<()> {
    for table in tables {
        let file = format!("{dir_text}/{table}.parquet");
        connection
            .execute_batch(&format!(
                "COPY {table} TO '{file}' (FORMAT parquet, COMPRESSION zstd); DROP TABLE {table}; \
                 CREATE VIEW {table} AS SELECT * FROM read_parquet('{file}');"
            ))
            .with_context(|| format!("moving {table} into {file}"))?;
    }
    Ok(())
}

/// Reads every input at `source` and spools the build's tables into `dir_text`; returns each input's
/// read time.
///
/// # Errors
/// Returns an error when an input cannot be read or a row is refused.
pub fn spool(
    connection: &Connection,
    source: &Source<'_>,
    dir_text: &str,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let [titles_sql, unit_areas_sql, roofs_sql, buildings_query, floors_query, units_query, _] =
        filled()?;
    let mut read_millis = BTreeMap::new();
    let at = Instant::now();
    let (titles_without_pnu, titles_read) = register(
        connection,
        source,
        TITLE_SOURCE,
        &TITLE_COLUMNS,
        "profile_title_rows",
    )?;
    read_millis.insert(TITLE_SOURCE.to_owned(), elapsed(at));
    let (bad_area, bad_count): (i64, i64) =
        connection.query_row(TITLE_REFUSALS_SQL, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
    ensure!(
        bad_area == 0,
        "floor_area_m2 must be finite and non-negative ({bad_area} titles)"
    );
    ensure!(
        bad_count == 0,
        "the floor counts must fit the canonical floor count ({bad_count} titles)"
    );
    connection.execute_batch(&titles_sql)?;
    park(
        connection,
        dir_text,
        &["profile_title_rows", "profile_titles"],
    )?;

    let policy = building_unit_placement::policy()?;
    let mut unit_columns = UNIT_COLUMNS.to_vec();
    for column in &policy.columns {
        if !unit_columns.contains(&column.as_str()) {
            unit_columns.push(column.as_str());
        }
    }
    let at = Instant::now();
    let (units_without_pnu, units_read) = register(
        connection,
        source,
        UNIT_SOURCE,
        &unit_columns,
        "profile_unit_rows",
    )?;
    read_millis.insert(UNIT_SOURCE.to_owned(), elapsed(at));
    park(connection, dir_text, &["profile_unit_rows"])?;
    building_unit_placement::place(
        connection,
        "profile_unit_rows",
        "profile_titles",
        "profile_placed",
    )?;
    park(connection, dir_text, &["profile_placed"])?;

    read_details(connection, source, &mut read_millis)?;
    park(
        connection,
        dir_text,
        &["profile_floor_rows", "profile_area_rows"],
    )?;

    // Each table goes as soon as the last statement that reads it has run: the spool holds the
    // national registers at once, and what it keeps is memory the next statement does not have.
    connection.execute_batch(&format!(
        "{unit_areas_sql}\n{roofs_sql}\nDROP VIEW profile_area_rows;"
    ))?;
    park(
        connection,
        dir_text,
        &["profile_unit_areas", "profile_roofs"],
    )?;
    log_memory(connection, BUILDINGS)?;
    spool_by_sido(connection, &buildings_query, dir_text, BUILDINGS)?;
    connection.execute_batch("DROP VIEW profile_roofs; DROP VIEW profile_title_rows;")?;
    log_memory(connection, FLOORS)?;
    spool_by_sido(connection, &floors_query, dir_text, FLOORS)?;
    let floors = count(connection, "SELECT count(*) FROM profile_floor_rows")?;
    let unlinked_floors = count(
        connection,
        "SELECT count(*) FROM profile_floor_rows WHERE mgm_bldrgst_pk NOT IN (SELECT mgm_bldrgst_pk FROM profile_titles)",
    )?;
    connection.execute_batch("DROP VIEW profile_floor_rows;")?;
    spool_by_placed_sido(connection, &units_query, dir_text, UNITS)?;
    spool_by_sido(connection, UNIT_PNUS_QUERY, dir_text, UNIT_PNUS)?;
    connection.execute_batch("DROP VIEW profile_unit_areas; DROP VIEW profile_unit_rows;")?;

    read_prices(connection, source, dir_text, &mut read_millis)?;
    spool_by_placed_sido(connection, PRICES_QUERY, dir_text, PRICES)?;

    let units = count(connection, "SELECT count(*) FROM profile_placed")?;
    let unlinked_units = count(
        connection,
        "SELECT count(*) FROM profile_placed WHERE building_id IS NULL",
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {READ_COUNTS} (name VARCHAR, breaches BIGINT, judged BIGINT); \
         INSERT INTO {READ_COUNTS} VALUES ('{WITHOUT_PNU}', {}, {}), \
           ('{UNLINKED_FLOORS}', {unlinked_floors}, {floors}), \
           ('{UNLINKED_UNITS}', {unlinked_units}, {units}); \
         DROP VIEW profile_price_rows; DROP VIEW profile_placed; DROP VIEW profile_titles;",
        titles_without_pnu + units_without_pnu,
        titles_read + units_read,
    ))?;
    Ok(read_millis)
}

/// Builds the documents of every PNU of the loaded 시도 (or 시군구) into `built`.
///
/// # Errors
/// Returns an error when the stamps are not plain ids or `DuckDB` refuses the statement.
pub fn build(
    connection: &Connection,
    source_snapshot_id: &str,
    published_at_utc: &str,
) -> anyhow::Result<()> {
    ensure!(
        is_plain(source_snapshot_id) && is_plain(published_at_utc),
        "the stamps {source_snapshot_id:?} and {published_at_utc:?} are not plain ids"
    );
    connection.execute_batch(&fill(
        DOCUMENT_SQL,
        &[
            ("unit", UNIT_OBJECT),
            ("source_snapshot_id", source_snapshot_id),
            ("published_at_utc", published_at_utc),
        ],
    ))?;
    Ok(())
}

/// The building profile as the shared driver builds it (`kind_versions_build` `BUILDING_PROFILE_BUILD`).
#[derive(Clone, Copy, Debug)]
pub struct BuildingProfile;

/// The one building profile.
pub const BUILDING_PROFILE: BuildingProfile = BuildingProfile;

fn read_check(name: &'static str, why: &'static str) -> NationalCheck {
    NationalCheck {
        name,
        blocking: false,
        setup_sql: String::new(),
        gather_sql: String::new(),
        count_sql: format!("SELECT breaches, judged FROM {READ_COUNTS} WHERE name = '{name}'"),
        bound: None,
        why,
    }
}

impl KindVersionsStage for BuildingProfile {
    fn section_column(&self) -> &'static str {
        "buildings_json"
    }

    fn inputs(&self) -> Vec<&'static str> {
        vec![
            PARCEL_SOURCE,
            TITLE_SOURCE,
            FLOOR_SOURCE,
            UNIT_SOURCE,
            AREA_SOURCE,
            PRICE_SOURCE,
            CODE_CHANGE_SOURCE,
        ]
    }

    // Every run builds every row (the module's first lines): any input moves every document.
    fn whole_table_inputs(&self) -> Vec<&'static str> {
        self.inputs()
    }

    fn code_version(&self) -> String {
        code_version()
    }

    // Every input is read and placed by the lane's own read; no Silver is a row set of it.
    fn row_sets(&self) -> Vec<RowSet> {
        Vec::new()
    }

    // The registers, floors, areas and prices once, nationally (8,081,287 title and 19,902,649
    // unit rows, root ADR-0617's measurement of 2026-11-24): a unit is placed under its building's
    // PNU, which its own row does not name, and a floor or an area names only its register key, so
    // no 시도 of them is placed without every title.
    fn spool_more(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        _edition: &str,
        suffix: &str,
        dir_text: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        ensure!(suffix.is_empty(), "{WHOLE_RUNS}");
        spool(connection, source, dir_text)
    }

    fn load_more(
        &self,
        connection: &Connection,
        read: &dyn Fn(&str) -> Option<String>,
        suffix: &str,
    ) -> anyhow::Result<u64> {
        ensure!(suffix.is_empty(), "{WHOLE_RUNS}");
        let mut rows = 0;
        for (name, columns) in EMPTY_TABLES {
            let body = read(name).map_or_else(
                || format!("CREATE OR REPLACE TABLE {name} ({columns});"),
                |held| format!("CREATE OR REPLACE TABLE {name} AS SELECT * FROM {held};"),
            );
            connection.execute_batch(&body)?;
            rows += count(connection, &format!("SELECT count(*) FROM {name}"))?;
        }
        Ok(rows)
    }

    fn pnu_spools(&self) -> Vec<&'static str> {
        vec![BUILDINGS, FLOORS, UNITS, UNIT_PNUS, PRICES]
    }

    fn national_checks(&self) -> Vec<NationalCheck> {
        vec![
            read_check(
                WITHOUT_PNU,
                "a register row without a PNU is in no document",
            ),
            read_check(
                UNLINKED_FLOORS,
                "a floor of no current title is in no document",
            ),
            read_check(
                UNLINKED_UNITS,
                "a unit no evidenced link places is served under its own PNU, unlinked",
            ),
        ]
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        connection.execute_batch(BUILT_TABLE)?;
        Ok(())
    }

    fn build(
        &self,
        connection: &Connection,
        _all: bool,
        source_snapshot_id: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<()> {
        build(connection, source_snapshot_id, published_at_utc)
    }
}

#[cfg(test)]
mod tests;
