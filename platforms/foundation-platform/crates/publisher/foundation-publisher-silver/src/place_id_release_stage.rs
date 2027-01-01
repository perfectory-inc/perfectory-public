//! The place-id release's registry and bridge, computed by the publisher.
//!
//! The twins of `parcel_place_id_release` (unit `parcel`, one 시도 at a time) and of
//! `place_id_release.admin_release` (unit `admin`, the national 읍면동 ids), for the
//! versions tables. The code pairs a superseded code is carried by are the one
//! crosswalk every place-identity reader uses (`place_identity_stage`'s `place_remap` and
//! `place_ambiguous`).
//!
//! - **Region**: the 시도 of the first PNU an id was registered with; it never changes.
//! - **Registry**: an id's newest row (a current row wins a tie of the same instant).
//! - **Redirected**: an id found to be another's parcel names that one in the registry, and the periods it had are the
//!   other's. Of its own it keeps the number it was given, closed the day it was: where its document was is told by where it
//!   was born. A later row of its own gives it its periods back.
//! - **Bridge**: one period per (id, PNU), from the first current row to the last historic one,
//!   open while the pair's newest row is current; an open PNU under a superseded code is bridged
//!   again under its current code unless a period holds that code already or two ids would take
//!   it (PR 3). That line is a period too: it opens on the day the official
//!   code change took effect (`silver.legal_dong_code_current` `last_hop_effective`, the last change
//!   of the code's chain), and the superseded PNU's period closes on that day, so a PNU is read as of
//!   its own date and the id's open period holds its current, official code. The line names its
//!   method, [`CODE_CHANGE_METHOD`]; a period the registry gave names the method of the lineage link
//!   that carried the id to the PNU (the registry row's `method`), none when no
//!   link did (an id issued for the PNU). A change with no day
//!   opens the line with the superseded period and closes nothing. The id's current code in the
//!   registry is its dated line's code.
//! - **Former numbers**: a number retired before the first parcel edition we hold has no registry row.
//!   One that official 1:1 records lead from to a registered number is bridged to that number's place
//!   (`former_numbers.sql`): a line with no start ([`PLACE_ID_BRIDGE_UNKNOWN_START`]), closed on the day of the
//!   record. It
//!   is not where the place was born, so the place's unit stays. A number the land ledger holds after
//!   that day was given to another lot and is not bridged, nor is one the land
//!   transfer history shows used again, or whose lot was split or merged with the change or since.
//!   The records are written again under the code in force, so the number is bridged under the code its
//!   동 had before as well: the rows of that time carry it.
//! - **Now at**: a parcel place that ended by a split or a merger names the place standing on its spot today
//!   (`now_at.sql`, [`locate_ended`]). It is where to look, not the same land: no id, price or document is carried by it.
//! - **Numbers**: every code a parcel place standing today has held, with that place
//!   ([`build_numbers`]): what a document asked by an old number is found by.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    LakehouseTableContract, PLACE_ID_BRIDGE_UNKNOWN_START, SILVER_LAND_FOREST_LEDGER,
    SILVER_LAND_TRANSFER_HISTORY,
};

use crate::{
    duckdb_parquet_stage::with_contract_columns,
    input_source::Source,
    parcel_marker_stage::MARKER_POINT_MACRO,
    parcel_registry_stage::sql_step,
    parcel_shape::{held as held_shapes, PARCEL_SOURCE},
};

/// The parcel id registry.
pub const REGISTRY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_REGISTRY.table_name;
/// The administrative boundaries, one edition per snapshot.
pub const ADMIN_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ADMINISTRATIVE_BOUNDARIES.table_name;
/// Each superseded code resolved to the code in force, the one resolution the crosswalk is read from
/// (SSOT item 1).
pub const CODE_CURRENT_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LEGAL_DONG_CODE_CURRENT.table_name;
/// The parcel lineage, whose official 1:1 links name the numbers from before the first edition.
pub const LINEAGE_SOURCE: lakehouse_domain::TableName = crate::parcel_lineage_stage::LINEAGE_TABLE;
/// The lineage's run markers, read with it (`current_lineage`).
pub const LINEAGE_RUN_SOURCE: lakehouse_domain::TableName =
    crate::parcel_lineage_stage::LINEAGE_RUN_TABLE;
/// The land and forest ledger, which tells a former number another lot was given since.
pub const LEDGER_SOURCE: lakehouse_domain::TableName = SILVER_LAND_FOREST_LEDGER.table_name;
/// The land transfer history, which tells a split or a merge no edition we hold saw.
pub const HISTORY_SOURCE: lakehouse_domain::TableName = SILVER_LAND_TRANSFER_HISTORY.table_name;
/// The unit of the parcel ids.
pub const PARCEL_UNIT: &str = "parcel";
/// The unit of the 읍면동 ids.
pub const ADMIN_UNIT: &str = "admin";
/// The admin unit's one region.
pub const ADMIN_SCOPE: &str = "national";
/// The admin unit's word for a bridge row a code pair carried, not a period
/// (`place_id_release.admin_release`); the parcel unit dates its lines.
pub const PAIR_SOURCE: &str = "legal-dong-code-change";
/// The method of a bridge line a code pair carried (`parcel-lineage.contract.json` `link_methods`).
pub const CODE_CHANGE_METHOD: &str = "code_change_official";
/// An id's status.
const CURRENT: &str = "current";
const HISTORIC: &str = "historic";
const REDIRECTED: &str = "redirected";

/// The tables each region's build leaves: the release's columns before their stamps.
const BUILT_SQL: &str = "CREATE OR REPLACE TABLE built_registry (unit VARCHAR, scope VARCHAR, \
    place_id VARCHAR, status VARCHAR, current_code VARCHAR, redirect_to VARCHAR, last_lon DOUBLE, \
    last_lat DOUBLE, now_at VARCHAR); \
    CREATE OR REPLACE TABLE built_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, code VARCHAR, \
    valid_from VARCHAR, valid_to VARCHAR, method VARCHAR);";

/// `place_carry_days(old_code, day)`: the day each superseded code's chain reached its current code
/// (`place_remap`), the `effective_date` of the chain's last pair in force (the earliest a pair
/// names), as the one resolution (`silver.legal_dong_code_current`, SSOT item 1) gives it; none when
/// the record names none.
const CARRY_DAYS_SQL: &str = "\
CREATE OR REPLACE TEMP TABLE place_carry_days AS \
SELECT code AS old_code, CAST(try_strptime(last_hop_effective, '%Y%m%d') AS DATE) AS day \
FROM code_current WHERE status = 'current' AND hops > 0;";

/// `registry_rows`: the registry rows of the served edition and the editions before it, of the
/// chain this code registers (`parcel_registry_stage::ID_RULES_VERSION`), each with its id's region, spooled under `@dir@` so a region reads only its own rows (`ORDER BY scope`: the
/// row groups a region skips). The lakehouse is read once. The region is the 시도 of the id's first
/// row by (`valid_from` first, none last; then `recorded_at_utc`, then `pnu`), as
/// `parcel_place_id_release.with_scope` orders them, an aggregate that spills rather than a sort of
/// the 40M rows in memory. What a redirected id's rows tell, but for where it was redirected, they tell of that id;
/// `redirected_births` has the number each was given and the day.
const REGISTRY_ROWS_SQL: &str = "\
COPY (SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to, method, recorded_at_utc, to_snapshot_id \
  FROM @registry@ WHERE to_snapshot_id IN (@served@) AND id_rules_version = '@rules@') \
  TO '@dir@/registry_read.parquet' (FORMAT parquet); \
CREATE OR REPLACE TEMP TABLE redirected_births AS \
WITH own AS (SELECT *, @newest_row@ AS n FROM read_parquet('@dir@/registry_read.parquet') WHERE parcel_id IN ( \
  SELECT parcel_id FROM read_parquet('@dir@/registry_read.parquet') WHERE status = '@redirected@')) \
SELECT parcel_id, max(redirect_to) FILTER (n = 1) AS redirect_to, \
  arg_min(pnu, valid_from) FILTER (status = '@current@') AS code, min(valid_from) FILTER (status = '@current@') AS day \
FROM own GROUP BY parcel_id HAVING bool_or(n = 1 AND status = '@redirected@'); \
COPY (WITH spooled AS (SELECT * FROM read_parquet('@dir@/registry_read.parquet')), \
  scoped AS ( \
    SELECT parcel_id, substr(arg_min(pnu, {'unknown': valid_from IS NULL, 'valid_from': coalesce(valid_from, ''), \
      'recorded': recorded_at_utc IS NOT NULL, 'recorded_at': coalesce(epoch_us(recorded_at_utc), 0), \
      'named': pnu IS NOT NULL, 'pnu': coalesce(pnu, '')}), 1, 2) AS scope \
    FROM spooled GROUP BY parcel_id) \
  SELECT r.* REPLACE (coalesce(d.redirect_to, r.parcel_id) AS parcel_id), s.scope \
  FROM spooled r LEFT JOIN redirected_births d ON d.parcel_id = r.parcel_id AND r.status <> '@redirected@' \
  JOIN scoped s ON s.parcel_id = coalesce(d.redirect_to, r.parcel_id) ORDER BY s.scope) \
  TO '@dir@/registry_rows.parquet' (FORMAT parquet); \
CREATE OR REPLACE VIEW registry_rows AS SELECT * FROM read_parquet('@dir@/registry_rows.parquet');";

/// Where a registry row stands among its id's, the newest first.
const NEWEST_ROW_SQL: &str = "row_number() OVER (PARTITION BY parcel_id ORDER BY recorded_at_utc DESC NULLS LAST, \
    CASE WHEN status = '@current@' THEN 0 ELSE 1 END, coalesce(valid_to, valid_from) DESC NULLS LAST)";

/// `ended_places`: the parcel places the registry has as ended, each with its last number and the edition it was gone
/// from; where each stood and what stands there now are [`locate_ended`]'s.
const ENDED_PLACES_SQL: &str = "\
CREATE OR REPLACE TEMP TABLE ended_places AS \
SELECT parcel_id AS place_id, pnu, to_snapshot_id AS closed_in, CAST(NULL AS DOUBLE) AS last_lon, \
  CAST(NULL AS DOUBLE) AS last_lat, CAST(NULL AS VARCHAR) AS now_at \
FROM (SELECT *, @newest_row@ AS n FROM registry_rows \
      WHERE parcel_id IN (SELECT parcel_id FROM registry_rows WHERE status = '@historic@')) \
WHERE n = 1 AND status = '@historic@';";

/// What the last release found of the ended places ([`load_located`]).
const LOCATED_SQL: &str = "\
CREATE OR REPLACE TEMP TABLE located_before AS SELECT * FROM (@rows@) WHERE last_lon IS NOT NULL; \
UPDATE ended_places SET last_lon = b.last_lon, last_lat = b.last_lat, \
  now_at = CASE WHEN @same@ AND b.now_at IN ( \
    SELECT parcel_id FROM (SELECT parcel_id, status, @newest_row@ AS n FROM registry_rows \
      WHERE parcel_id IN (SELECT now_at FROM located_before)) \
    WHERE n = 1 AND status = '@current@') THEN b.now_at END \
FROM located_before b WHERE b.place_id = ended_places.place_id; \
DROP TABLE located_before;";

const NOW_AT_SQL: &str = include_str!("place_id_release_stage/now_at.sql");

const FORMER_NUMBERS_SQL: &str = include_str!("place_id_release_stage/former_numbers.sql");

/// One region's registry and bridge from `registry_rows` and `former_numbers`, inserted into the built tables.
///
/// A number under a superseded code stands under the current one too (`scope_carried`), also when its
/// period has closed: a lot renumbered with its 동 and then converted had the number in between, and
/// the release before the conversion answered it. An open period's claim to a code goes before a closed one's.
const PARCEL_SCOPE_SQL: &str = "\
INSERT INTO built_registry \
SELECT '@unit@', scope, parcel_id, status, \
  CASE WHEN status = '@current@' THEN pnu END, CASE WHEN status = '@redirected@' THEN redirect_to END, \
  e.last_lon, e.last_lat, e.now_at \
FROM (SELECT *, @newest_row@ AS n FROM registry_rows WHERE scope = '@scope@') r \
  LEFT JOIN (SELECT place_id, last_lon, last_lat, now_at FROM ended_places) e ON e.place_id = r.parcel_id \
WHERE n = 1; \
CREATE OR REPLACE TEMP TABLE scope_periods AS \
SELECT scope, parcel_id AS place_id, pnu AS code, opened AS valid_from, \
  CASE WHEN newest <> '@current@' THEN closed END AS valid_to, method \
FROM (SELECT scope, parcel_id, pnu, \
        min(CASE WHEN status = '@current@' THEN valid_from END) AS opened, \
        arg_min(method, valid_from) FILTER (WHERE status = '@current@') AS method, \
        max(CASE WHEN status <> '@current@' THEN coalesce(valid_to, valid_from) END) AS closed, \
        arg_max(status, recorded_at_utc) AS newest \
      FROM registry_rows WHERE scope = '@scope@' GROUP BY scope, parcel_id, pnu) \
WHERE opened IS NOT NULL; \
CREATE OR REPLACE TEMP TABLE scope_carried AS \
WITH carried AS ( \
  SELECT p.scope, p.place_id, p.code AS old_pnu, p.valid_from AS old_from, p.valid_to AS closed, \
    r.current_code || substr(p.code, 11, 9) AS code, strftime(d.day, '%Y-%m-%d') AS day \
  FROM scope_periods p JOIN place_remap r ON substr(p.code, 1, 10) = r.old_code \
  LEFT JOIN place_carry_days d ON d.old_code = r.old_code), \
fresh AS (SELECT * FROM carried c WHERE NOT EXISTS (SELECT 1 FROM scope_periods p WHERE p.code = c.code)), \
alone AS (SELECT code, bool_or(closed IS NULL) AS held FROM fresh GROUP BY code \
  HAVING count(DISTINCT place_id) FILTER (WHERE closed IS NULL) = 1 OR count(DISTINCT place_id) = 1) \
SELECT scope, place_id, old_pnu, code, closed, \
  least(CASE WHEN day IS NULL THEN old_from ELSE greatest(day, old_from) END, closed) AS valid_from, \
  day IS NOT NULL AS dated \
FROM fresh JOIN alone USING (code) WHERE (closed IS NULL) = held; \
INSERT INTO built_bridge \
SELECT '@unit@', p.scope, p.place_id, p.code, p.valid_from, coalesce(p.valid_to, c.closes), \
  p.method \
FROM scope_periods p LEFT JOIN ( \
    SELECT place_id, old_pnu, min(valid_from) AS closes FROM scope_carried WHERE dated \
    GROUP BY place_id, old_pnu) c \
  ON p.valid_to IS NULL AND c.place_id = p.place_id AND c.old_pnu = p.code; \
INSERT INTO built_bridge \
SELECT '@unit@', '@scope@', parcel_id, code, day, day, NULL FROM redirected_births WHERE substr(code, 1, 2) = '@scope@'; \
INSERT INTO built_bridge \
SELECT '@unit@', scope, place_id, code, min(valid_from), max(closed), '@method@' \
FROM scope_carried GROUP BY scope, place_id, code; \
INSERT INTO built_bridge \
SELECT '@unit@', b.scope, b.place_id, f.code, '@unknown@', f.day, f.method \
FROM former_numbers f JOIN built_bridge b ON b.code = f.held WHERE b.unit = '@unit@' AND b.scope = '@scope@'; \
UPDATE built_registry SET current_code = c.code \
FROM (SELECT place_id, min(code) AS code FROM scope_carried WHERE dated AND closed IS NULL \
      GROUP BY place_id HAVING count(DISTINCT code) = 1) c \
WHERE built_registry.unit = '@unit@' AND built_registry.scope = '@scope@' \
  AND built_registry.place_id = c.place_id AND built_registry.status = '@current@'; \
DROP TABLE scope_periods; DROP TABLE scope_carried;";

/// `number_lines`: every period of the bridge, with its place's birth unit and whether the place
/// stands today. A region's places hold numbers of other 시도 (a code change moved them), so the lines
/// of every region are kept and a number's place is chosen over all of them.
const NUMBER_LINES_SQL: &str = "\
CREATE OR REPLACE TABLE number_lines (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR, \
  valid_to VARCHAR, stands BOOLEAN); \
CREATE OR REPLACE TABLE place_redirects (place_id VARCHAR, redirect_to VARCHAR);";

/// Adds the built region's lines to `number_lines`. The birth unit is the bridge's one rule
/// (`place_id_join::place_ids_sql`): the first `@digits@` digits of the place's earliest dated code.
/// `place_redirects` holds each redirect there ever was, both ways.
const ADD_NUMBER_LINES_SQL: &str = "\
INSERT INTO number_lines \
SELECT b.code, b.place_id, substr(born.code, 1, @digits@), b.valid_to, r.status = '@current@' \
FROM built_bridge b JOIN built_registry r USING (place_id) JOIN ( \
    SELECT place_id, arg_min(code, {'from': coalesce(valid_from, ''), 'code': code}) \
      FILTER (WHERE valid_from <> '@unknown@') AS code \
    FROM built_bridge GROUP BY place_id) born USING (place_id); \
INSERT INTO place_redirects \
SELECT unnest([parcel_id, redirect_to]), unnest([redirect_to, parcel_id]) FROM registry_rows \
WHERE status = '@redirected@' AND scope IN (SELECT scope FROM built_registry);";

/// `built_number(pnu, place_id, place_unit)` of the numbers of one 시도: a number's place is that of
/// its open period, else of its latest closed one, and it is a number only while that place stands.
const BUILT_NUMBER_SQL: &str = "\
CREATE OR REPLACE TABLE built_number AS \
SELECT pnu, place_id, place_unit FROM ( \
  SELECT pnu, place_id, place_unit, stands, @newest@ AS newest \
  FROM number_lines WHERE @range@) \
WHERE newest = 1 AND stands;";

/// The one rule of which place answers a number: its open period's, else its latest closed one's.
const NEWEST_LINE_SQL: &str = "row_number() OVER (PARTITION BY pnu \
    ORDER BY valid_to IS NOT NULL, valid_to DESC, place_id)";

/// The numbers of one 시도 the former release (`former_lines`) answers and the built one answers
/// otherwise, with no reason on record: `lost`, one the build has no line of, and `moved`, one a
/// place still held that another place now answers. The registry's having redirected one of the two to the other, or
/// having done so once and taken it back, is the reason on
/// record; a number whose last period had ended may be given to another place.
const MISPLACED_SQL: &str = "\
WITH former AS (SELECT pnu, place_id, valid_to FROM ( \
    SELECT *, @newest@ AS newest FROM former_lines WHERE @range@) WHERE newest = 1), \
  built AS (SELECT pnu, place_id FROM ( \
    SELECT *, @newest@ AS newest FROM number_lines WHERE @range@) WHERE newest = 1) \
SELECT CASE WHEN b.pnu IS NULL THEN 'lost' ELSE 'moved' END AS what, CAST(count(*) AS UBIGINT), min(f.pnu) \
FROM former f LEFT JOIN built b USING (pnu) \
  LEFT JOIN place_redirects r ON r.place_id = f.place_id AND r.redirect_to = b.place_id \
WHERE b.pnu IS NULL OR (f.valid_to IS NULL AND b.place_id <> f.place_id AND r.place_id IS NULL) \
GROUP BY what ORDER BY what;";

/// The numbers of one 시도 that two places hold open at once.
const HELD_TWICE_SQL: &str = "\
SELECT count(*)::UBIGINT, min(pnu) FROM (SELECT pnu FROM number_lines \
  WHERE @range@ AND valid_to IS NULL GROUP BY pnu HAVING count(DISTINCT place_id) > 1)";

/// Takes from `former_lines` each line a release of a later edition wrote whose place this build has
/// not: the edition went back, and the place is of the later one alone.
const FORGET_LATER_PLACES_SQL: &str = "\
CREATE OR REPLACE TEMP TABLE later_places AS \
SELECT place_id FROM (SELECT DISTINCT place_id FROM former_lines WHERE of_later_edition) \
  ANTI JOIN number_lines USING (place_id); \
DELETE FROM former_lines WHERE of_later_edition AND place_id IN (SELECT place_id FROM later_places); \
DROP TABLE later_places;";

/// `template` with each `@name@` in it replaced by its value.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    values
        .iter()
        .fold(template.to_owned(), |text, (name, value)| {
            text.replace(&format!("@{name}@"), value)
        })
}

/// Whether `text` is safe inside a SQL literal: letters, digits, `_`, `-`, `.`.
fn is_plain(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// Leaves `place_remap(old_code, current_code)`, `place_ambiguous(code)` and `place_carry_days` from
/// `source`'s `silver.legal_dong_code_current`.
///
/// The crosswalk needs only each code's resolution; the address readings the same SQL builds are
/// left empty.
///
/// # Errors
/// Returns an error when the table cannot be read.
pub fn load_remap(connection: &Connection, source: &Source<'_>) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE place_code_changes (kind VARCHAR, old_code VARCHAR, \
           new_code VARCHAR, level VARCHAR, effective_date VARCHAR, source VARCHAR); \
         CREATE OR REPLACE TEMP TABLE place_dong_names \
           (region_cd VARCHAR, full_name VARCHAR, status VARCHAR);",
    )?;
    crate::place_identity_stage::reference_from_current(
        connection,
        &source.of(CODE_CURRENT_SOURCE.as_str())?,
    )?;
    Ok(connection.execute_batch(CARRY_DAYS_SQL)?)
}

/// Creates the built tables empty, for one region or unit at a time.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn create_built(connection: &Connection) -> anyhow::Result<()> {
    Ok(connection.execute_batch(BUILT_SQL)?)
}

/// Leaves `registry_rows` (the registry as of the served edition, `snapshot_ids_through`, each row
/// with its id's region), spooled under `dir`; returns each region's number of ids.
///
/// # Errors
/// Returns an error when an edition id is not plain or the registry cannot be read.
pub fn load_parcel_rows(
    connection: &Connection,
    source: &Source<'_>,
    served_snapshots: &[String],
    dir: &Path,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let dir_text = dir
        .to_str()
        .context("the spool directory must be UTF-8")?
        .replace('\\', "/");
    ensure!(
        !dir_text.contains('\''),
        "the spool directory must not contain a quote"
    );
    ensure!(
        !served_snapshots.is_empty() && served_snapshots.iter().all(|id| is_plain(id)),
        "the served editions {served_snapshots:?} are not plain snapshot ids"
    );
    let served = served_snapshots
        .iter()
        .map(|id| format!("'{id}'"))
        .collect::<Vec<_>>()
        .join(", ");
    // A read pinned before the contract gained a column has the columns of that day.
    let registry = with_contract_columns(
        connection,
        &lakehouse_domain::SILVER_PARCEL_REGISTRY,
        &source.of(REGISTRY_SOURCE.as_str())?,
    )?;
    connection.execute_batch(&fill(
        REGISTRY_ROWS_SQL,
        &[
            ("registry", &registry),
            ("served", &served),
            ("rules", crate::parcel_registry_stage::ID_RULES_VERSION),
            ("dir", &dir_text),
            ("newest_row", NEWEST_ROW_SQL),
            ("current", CURRENT),
            ("redirected", REDIRECTED),
        ],
    ))?;
    connection.execute_batch(&fill(
        ENDED_PLACES_SQL,
        &[
            ("newest_row", NEWEST_ROW_SQL),
            ("current", CURRENT),
            ("historic", HISTORIC),
        ],
    ))?;
    let regions = connection
        .prepare(
            "SELECT scope, CAST(count(DISTINCT parcel_id) AS UBIGINT) FROM registry_rows \
             WHERE scope IS NOT NULL GROUP BY scope ORDER BY scope",
        )?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    Ok(regions)
}

/// Leaves `former_numbers`, the numbers the official 1:1 links of `source`'s lineage lead from to a
/// registered number ([`load_remap`] and [`load_parcel_rows`] first); returns how many.
///
/// # Errors
/// Returns an error when the lineage, the transfer history or the ledger cannot be read.
pub fn load_former_numbers(connection: &Connection, source: &Source<'_>) -> anyhow::Result<u64> {
    let lineage = crate::parcel_lineage_stage::current_lineage(
        &source.of(LINEAGE_SOURCE.as_str())?,
        Some(&source.of(LINEAGE_RUN_SOURCE.as_str())?),
    );
    let rows = |contract: &'static LakehouseTableContract, columns: &[&str], filter: &str| {
        let table = contract.table_name.as_str();
        anyhow::Ok(
            contract
                .current_row_latest()
                .with_context(|| format!("{table} keeps versions per key"))?
                .current_rows_sql(
                    &with_contract_columns(connection, contract, &source.of(table)?)?,
                    columns,
                    filter,
                ),
        )
    };
    let history = rows(
        &SILVER_LAND_TRANSFER_HISTORY,
        &["pnu", "reason_code", "moved_at"],
        "pnu IN (SELECT pnu FROM former_ends)",
    )?;
    let ledger = rows(
        &SILVER_LAND_FOREST_LEDGER,
        &["pnu", "data_reference_date"],
        "pnu IN (SELECT pnu FROM former_found)",
    )?;
    connection.execute_batch(&fill(
        FORMER_NUMBERS_SQL,
        &[
            ("lineage", &lineage),
            ("history", &history),
            ("ledger", &ledger),
            (
                "former_codes",
                &crate::legal_dong_code_change_stage::former_codes_sql("code_current"),
            ),
            ("current", CURRENT),
        ],
    ))?;
    Ok(
        connection.query_row("SELECT count(*)::UBIGINT FROM former_numbers", [], |row| {
            row.get(0)
        })?,
    )
}

/// How many parcels ended, and of how many the spot, or what stands there today, is not found.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub struct Located {
    /// The parcels that ended.
    pub places: u64,
    /// Those no edition drew before they ended.
    pub unplaced: u64,
    /// Those on whose spot the served edition draws no lot, the unplaced among them.
    pub unanswered: u64,
}

/// What the last release (`table`, its rows as a relation) found of the ended places, for [`locate_ended`].
///
/// The point an ended lot stood on never changes, so it is taken over whatever this build is of. The place standing
/// there is taken over only by a build of `same` edition and code, and while that place stands.
///
/// # Errors
/// Returns an error when the registry keeps no versions or `DuckDB` refuses the statement.
pub fn load_located(
    connection: &Connection,
    registry: &'static LakehouseTableContract,
    table: &str,
    same: bool,
) -> anyhow::Result<()> {
    let rows = registry
        .current_row_latest()
        .context("the registry keeps no versions of its rows")?
        .current_rows_sql(
            &with_contract_columns(connection, registry, table)?,
            &["place_id", "last_lon", "last_lat", "now_at"],
            &format!("unit = '{PARCEL_UNIT}' AND place_id IN (SELECT place_id FROM ended_places)"),
        );
    connection.execute_batch(&fill(
        LOCATED_SQL,
        &[
            ("same", &same.to_string()),
            ("rows", &rows),
            ("newest_row", NEWEST_ROW_SQL),
            ("current", CURRENT),
        ],
    ))?;
    Ok(())
}

/// Finds the place standing today on the spot of each ended one (`now_at.sql`), in the edition `served`, once
/// [`load_parcel_rows`] has read the registry and [`load_located`] what the last release found.
///
/// The connection holds the `spatial` extension.
///
/// # Errors
/// Returns an error when an edition is not plain or the boundaries cannot be read.
pub fn locate_ended(
    connection: &Connection,
    source: &Source<'_>,
    served: &str,
) -> anyhow::Result<Located> {
    ensure!(
        is_plain(served),
        "the edition {served:?} is not a plain snapshot id"
    );
    let parcels = source.of(PARCEL_SOURCE.as_str())?;
    let run = |step: &str, edition: &str| -> anyhow::Result<()> {
        Ok(connection.execute_batch(&fill(
            sql_step(NOW_AT_SQL, step)?,
            &[
                ("newest_row", NEWEST_ROW_SQL),
                ("parcels", &parcels),
                ("held", held_shapes()?),
                ("served", served),
                ("edition", edition),
                ("current", CURRENT),
            ],
        ))?)
    };
    let last_shapes_of = |wanted: &str| -> anyhow::Result<()> {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE wanted_shapes AS SELECT place_id FROM ended_places WHERE {wanted};"
        ))?;
        run("last_editions", "")?;
        let editions = connection
            .prepare("SELECT DISTINCT edition FROM last_editions ORDER BY edition")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for edition in editions {
            ensure!(
                is_plain(&edition),
                "the edition {edition:?} is not a plain snapshot id"
            );
            run("last_shapes", &edition)?;
        }
        Ok(())
    };
    connection.execute_batch(MARKER_POINT_MACRO)?;
    last_shapes_of("last_lon IS NULL")?;
    run("points", "")?;
    run("lots_at_points", "")?;
    last_shapes_of("now_at IS NULL AND place_id NOT IN (SELECT place_id FROM lots_now)")?;
    run("lots_over_shapes", "")?;
    run("places", "")?;
    let counts = connection.query_row(
        "SELECT count(*)::UBIGINT, count(*) FILTER (WHERE last_lon IS NULL)::UBIGINT, \
           count(*) FILTER (WHERE now_at IS NULL)::UBIGINT FROM ended_places",
        [],
        |row| {
            Ok(Located {
                places: row.get(0)?,
                unplaced: row.get(1)?,
                unanswered: row.get(2)?,
            })
        },
    )?;
    connection.execute_batch(
        "DROP TABLE wanted_shapes; DROP TABLE last_editions; DROP TABLE last_shapes; DROP TABLE lots_now;",
    )?;
    Ok(counts)
}

/// Builds region `scope` of the parcel unit into the built tables ([`load_remap`],
/// [`create_built`], [`load_parcel_rows`], [`load_former_numbers`] and [`locate_ended`] first).
///
/// # Errors
/// Returns an error when `scope` is not two digits or `DuckDB` refuses the statement.
pub fn build_parcel_scope(connection: &Connection, scope: &str) -> anyhow::Result<()> {
    ensure!(
        scope.len() == 2 && scope.bytes().all(|byte| byte.is_ascii_digit()),
        "the region {scope:?} is not two digits"
    );
    connection.execute_batch(&fill(
        PARCEL_SCOPE_SQL,
        &[
            ("newest_row", NEWEST_ROW_SQL),
            ("unit", PARCEL_UNIT),
            ("scope", scope),
            ("current", CURRENT),
            ("redirected", REDIRECTED),
            ("method", CODE_CHANGE_METHOD),
            ("unknown", PLACE_ID_BRIDGE_UNKNOWN_START),
        ],
    ))?;
    Ok(())
}

/// Creates `number_lines` empty, for the regions [`add_number_lines`] adds one after another.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn create_number_lines(connection: &Connection) -> anyhow::Result<()> {
    Ok(connection.execute_batch(NUMBER_LINES_SQL)?)
}

/// Adds the region the built tables hold ([`build_parcel_scope`]) to `number_lines`.
///
/// # Errors
/// Returns an error when `DuckDB` refuses the statement.
pub fn add_number_lines(connection: &Connection) -> anyhow::Result<()> {
    Ok(connection.execute_batch(&fill(
        ADD_NUMBER_LINES_SQL,
        &[
            ("digits", &lakehouse_domain::PLACE_UNIT_DIGITS.to_string()),
            ("current", CURRENT),
            ("redirected", REDIRECTED),
            ("unknown", PLACE_ID_BRIDGE_UNKNOWN_START),
        ],
    ))?)
}

/// The 시도 `number_lines` holds a number of.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read them.
pub fn number_sidos(connection: &Connection) -> anyhow::Result<Vec<String>> {
    sidos_of(connection, "number_lines")
}

fn sidos_of(connection: &Connection, lines: &str) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare(&format!(
            "SELECT substr(pnu, 1, 2) AS sido FROM {lines} GROUP BY sido ORDER BY sido"
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

/// Builds `built_number`, the numbers of `sido`, from `number_lines` once every region is in it.
///
/// # Errors
/// Returns an error when `sido` is not two digits or `DuckDB` refuses the statement.
pub fn build_numbers(connection: &Connection, sido: &str) -> anyhow::Result<String> {
    let range = foundation_shared_kernel::pnu::sido_range("pnu", sido)
        .with_context(|| format!("{sido:?} is no 시도"))?;
    connection.execute_batch(&fill(
        BUILT_NUMBER_SQL,
        &[("range", &range), ("newest", NEWEST_LINE_SQL)],
    ))?;
    Ok(range)
}

/// The regions the parcels' rows of `table` (the registry or the bridge) are of, those no build makes
/// any more among them.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read them or one is no plain name.
pub fn regions_held(connection: &Connection, table: &str) -> anyhow::Result<Vec<String>> {
    let regions = connection
        .prepare(&format!(
            "SELECT DISTINCT scope FROM {table} WHERE unit = '{PARCEL_UNIT}' ORDER BY scope"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for region in &regions {
        ensure!(is_plain(region), "{region:?} is no region of {table}");
    }
    Ok(regions)
}

/// Leaves the parcels' lines of an earlier release of the bridge in `former_lines`, a region at a
/// time: `table` is the bridge's versions as a relation, `version_seq` the release's.
///
/// A place only a release of `later` (their versions: each served a later edition than the one now
/// built) knew is no place of this one, so its lines are not held to; `number_lines` holds every
/// region first.
///
/// # Errors
/// Returns an error when the bridge keeps no versions or `DuckDB` refuses the statement.
pub fn load_former_lines(
    connection: &Connection,
    bridge: &LakehouseTableContract,
    table: &str,
    version_seq: i64,
    later: &[i64],
) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE OR REPLACE TABLE former_lines (pnu VARCHAR, place_id VARCHAR, valid_to VARCHAR, \
           of_later_edition BOOLEAN);",
    )?;
    for scope in regions_held(connection, table)? {
        let lines = bridge
            .rows_as_of_sql(
                &format!(
                    "(SELECT * FROM {table} WHERE unit = '{PARCEL_UNIT}' AND scope = '{scope}')"
                ),
                &["code", "place_id", "valid_to", "version_seq"],
                &version_seq.to_string(),
            )
            .context("the bridge keeps no versions of its lines")?;
        connection.execute_batch(&format!(
            "INSERT INTO former_lines SELECT code, place_id, valid_to, \
               list_contains({later:?}::BIGINT[], version_seq) FROM ({lines});"
        ))?;
    }
    if !later.is_empty() {
        connection.execute_batch(FORGET_LATER_PLACES_SQL)?;
    }
    Ok(())
}

/// Refuses a build in which a number of the former release ([`load_former_lines`]) is lost or
/// answers another place with no reason on record (`MISPLACED_SQL`), once every region is in
/// `number_lines`.
///
/// # Errors
/// Such a number, or a failure of `DuckDB`.
pub fn ensure_numbers_keep_their_places(connection: &Connection) -> anyhow::Result<()> {
    let mut misplaced = Vec::new();
    for sido in sidos_of(connection, "former_lines")? {
        let range = foundation_shared_kernel::pnu::sido_range("pnu", &sido)
            .with_context(|| format!("{sido:?} is no 시도"))?;
        let rows = connection
            .prepare(&fill(
                MISPLACED_SQL,
                &[("range", &range), ("newest", NEWEST_LINE_SQL)],
            ))?
            .query_map([], |row| {
                Ok(format!(
                    "{} {} of 시도 {sido} (one: {})",
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(2)?
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        misplaced.extend(rows);
    }
    ensure!(
        misplaced.is_empty(),
        "numbers of the last release would be lost or answer another place with no reason on record: \
         {}: nothing was committed",
        misplaced.join("; ")
    );
    Ok(())
}

/// Refuses a build in which two places hold one number open at once, once every region is in
/// `number_lines`: whoever asks for the number would be answered either of them.
///
/// # Errors
/// Such a number, or a failure of `DuckDB`.
pub fn ensure_numbers_have_one_place(connection: &Connection) -> anyhow::Result<()> {
    for sido in number_sidos(connection)? {
        let range = foundation_shared_kernel::pnu::sido_range("pnu", &sido)
            .with_context(|| format!("{sido:?} is no 시도"))?;
        let (held_twice, one): (u64, Option<String>) =
            connection.query_row(&fill(HELD_TWICE_SQL, &[("range", &range)]), [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        ensure!(
            held_twice == 0,
            "two places hold {held_twice} numbers of 시도 {sido} at once (one: {}): nothing was \
             committed",
            one.unwrap_or_default()
        );
    }
    Ok(())
}

/// One snapshot of the administrative units: its label and `{unit id: canonical code}`.
pub type AdminSnapshot = (String, BTreeMap<String, String>);

/// A registry row `[place_id, status, current_code, redirect_to]` or a bridge row
/// `[place_id, code, valid_from, valid_to]` of the admin unit.
pub type ReleaseRow = [Option<String>; 4];

/// The administrative boundaries at `source`, one entry per snapshot, oldest first (by the
/// snapshot's newest ingestion, then its label).
///
/// # Errors
/// Returns an error when the table cannot be read.
pub fn load_admin_snapshots(
    connection: &Connection,
    source: &Source<'_>,
) -> anyhow::Result<Vec<AdminSnapshot>> {
    let table = source.of(ADMIN_SOURCE.as_str())?;
    let rows = connection
        .prepare(&format!(
            "WITH units AS (SELECT source_snapshot_id AS label, administrative_unit_id AS id, \
               canonical_code AS code, ingested_at_utc FROM {table}), \
             ordered AS (SELECT label, max(ingested_at_utc) AS at FROM units GROUP BY label) \
             SELECT u.label, u.id, u.code FROM units u JOIN ordered o USING (label) \
             ORDER BY o.at ASC NULLS FIRST, u.label ASC NULLS FIRST, u.id"
        ))?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut snapshots: Vec<AdminSnapshot> = Vec::new();
    for (label, id, code) in rows {
        if snapshots.last().is_none_or(|(held, _)| *held != label) {
            snapshots.push((label.clone(), BTreeMap::new()));
        }
        if let Some((_, units)) = snapshots.last_mut() {
            units.insert(id, code);
        }
    }
    Ok(snapshots)
}

/// The admin unit's registry and bridge rows (`place_id_release.admin_release`).
///
/// The registry is every id any snapshot served, current when the newest serves it. The bridge holds
/// each (id, code) from the first snapshot it appeared in until the snapshot that replaced it, and
/// each code the pairs carry to a current code the newest snapshot holds, unless the code is
/// ambiguous or bridged already.
#[must_use]
pub fn admin_release(
    snapshots: &[AdminSnapshot],
    remap: &BTreeMap<String, String>,
    ambiguous: &BTreeSet<String>,
) -> (Vec<ReleaseRow>, Vec<ReleaseRow>) {
    let Some((_, newest)) = snapshots.last() else {
        return (Vec::new(), Vec::new());
    };
    let ids: BTreeSet<&String> = snapshots
        .iter()
        .flat_map(|(_, units)| units.keys())
        .collect();
    let registry = ids
        .into_iter()
        .map(|id| {
            newest.get(id).map_or_else(
                || [Some(id.clone()), Some(HISTORIC.to_owned()), None, None],
                |code| {
                    [
                        Some(id.clone()),
                        Some(CURRENT.to_owned()),
                        Some(code.clone()),
                        None,
                    ]
                },
            )
        })
        .collect();
    let mut bridge: Vec<ReleaseRow> = Vec::new();
    let mut opened: BTreeMap<(String, String), String> = BTreeMap::new();
    for (label, units) in snapshots {
        let closing: Vec<(String, String)> = opened
            .keys()
            .filter(|(id, code)| units.get(id) != Some(code))
            .cloned()
            .collect();
        for key in closing {
            if let Some(start) = opened.remove(&key) {
                bridge.push([Some(key.0), Some(key.1), Some(start), Some(label.clone())]);
            }
        }
        for (id, code) in units {
            opened
                .entry((id.clone(), code.clone()))
                .or_insert_with(|| label.clone());
        }
    }
    bridge.extend(
        opened
            .into_iter()
            .map(|((id, code), start)| [Some(id), Some(code), Some(start), None]),
    );
    let current_to_id: BTreeMap<&String, &String> =
        newest.iter().map(|(id, code)| (code, id)).collect();
    let bridged: BTreeSet<String> = bridge.iter().filter_map(|row| row[1].clone()).collect();
    for (old, current) in remap {
        if let Some(id) = current_to_id.get(current) {
            if !ambiguous.contains(old) && !bridged.contains(old) {
                bridge.push([
                    Some((*id).clone()),
                    Some(old.clone()),
                    Some(PAIR_SOURCE.to_owned()),
                    Some(PAIR_SOURCE.to_owned()),
                ]);
            }
        }
    }
    (registry, bridge)
}

/// `place_remap` and `place_ambiguous` as Rust maps (after [`load_remap`]).
///
/// # Errors
/// Returns an error when `DuckDB` cannot read them.
pub fn remap_of(
    connection: &Connection,
) -> anyhow::Result<(BTreeMap<String, String>, BTreeSet<String>)> {
    let remap = connection
        .prepare("SELECT old_code, current_code FROM place_remap")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let ambiguous = connection
        .prepare("SELECT code FROM place_ambiguous")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok((remap, ambiguous))
}

/// Inserts the admin unit's rows into the built tables (empty tables first when they are absent).
///
/// # Errors
/// Returns an error when `DuckDB` refuses a row.
pub fn insert_admin(
    connection: &Connection,
    registry: &[ReleaseRow],
    bridge: &[ReleaseRow],
) -> anyhow::Result<()> {
    let mut appender = connection.appender("built_registry")?;
    for [id, status, code, redirect] in registry {
        appender.append_row(duckdb::params![
            ADMIN_UNIT,
            ADMIN_SCOPE,
            id,
            status,
            code,
            redirect,
            None::<f64>,
            None::<f64>,
            None::<&str>
        ])?;
    }
    appender.flush()?;
    let mut appender = connection.appender("built_bridge")?;
    for [id, code, from, to] in bridge {
        let method = (from.as_deref() == Some(PAIR_SOURCE)).then_some(CODE_CHANGE_METHOD);
        appender.append_row(duckdb::params![
            ADMIN_UNIT,
            ADMIN_SCOPE,
            id,
            code,
            from,
            to,
            method
        ])?;
    }
    appender.flush()?;
    Ok(())
}

/// The rows the built tables hold: (registry, bridge).
///
/// # Errors
/// Returns an error when `DuckDB` cannot count them.
pub fn built_counts(connection: &Connection) -> anyhow::Result<(u64, u64)> {
    let count = |table: &str| -> anyhow::Result<u64> {
        let value: i64 = connection
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .with_context(|| format!("no {table}"))?;
        Ok(u64::try_from(value)?)
    };
    Ok((count("built_registry")?, count("built_bridge")?))
}

#[cfg(test)]
mod tests;
