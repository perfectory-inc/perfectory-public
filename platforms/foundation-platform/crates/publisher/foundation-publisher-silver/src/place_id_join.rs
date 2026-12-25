//! The place-id join of every parcel kind (it replaced the Spark `place_id_join.py`, deleted 2026-12-15).
//!
//! Every parcel kind's Gold row carries its parcel's stable place id,
//! read by every kind stage that joins it.
//!
//! `place_id` is the parcel id `gold.place_id_bridge` holds for the row's PNU (unit `parcel`, the
//! release): the open period of that code, else its latest closed one. A code
//! change's line is a dated period of its own (PR 3): a PNU under a superseded
//! code reads its closed period's id, the same id its current code's line holds. A PNU whose region
//! has not been released yet has none (null).

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::industrial_complex_lakehouse_contracts;

use crate::duckdb_parquet_stage::with_contract_columns;
use crate::parcel_nearby_stage::Source;

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "5";

/// The place-id release.
pub const BRIDGE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::GOLD_PLACE_ID_BRIDGE.table_name;

/// The places of the release and the code each stands under.
pub const PLACES_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::GOLD_PLACE_ID_REGISTRY.table_name;

/// Leaves `into(pnu)`: the current code of each parcel place that stands today, every parcel that
/// gets a document.
///
/// A parcel an edition of the map left out keeps its place while the ledger holds it, so it keeps its
/// document too. The one reader of that set. The registry is read a region at a time: its newest
/// rows are chosen by a window, which would hold the nation's 40M places at once.
///
/// # Errors
/// Returns an error when `source` does not pin the registry or `DuckDB` cannot read it.
pub fn leave_current_places(
    connection: &Connection,
    source: &Source<'_>,
    into: &str,
) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {into} (pnu VARCHAR);"
    ))?;
    for region in regions(connection, source)? {
        connection.execute_batch(&format!(
            "INSERT INTO {into} SELECT DISTINCT current_code FROM ({places}) \
             WHERE status = 'current' AND current_code IS NOT NULL;",
            places = current_lines_sql(
                connection,
                source,
                PLACES_SOURCE,
                &["status", "current_code"],
                &region
            )?
        ))?;
    }
    Ok(())
}

/// Leaves `into(pnu, code)`: every code the place standing under each `pnu` of the table `places`
/// has held, its own among them.
///
/// # Errors
/// As [`leave_current_places`], for the registry and the bridge.
pub fn leave_codes_of_places(
    connection: &Connection,
    source: &Source<'_>,
    places: &str,
    into: &str,
) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {into} (pnu VARCHAR, code VARCHAR);"
    ))?;
    for region in regions(connection, source)? {
        let registry = current_lines_sql(
            connection,
            source,
            PLACES_SOURCE,
            &["place_id", "status", "current_code"],
            &region,
        )?;
        let lines = current_lines_sql(
            connection,
            source,
            BRIDGE_SOURCE,
            &["place_id", "code"],
            &format!("{region} AND place_id IN (SELECT place_id FROM asked_places)"),
        )?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE asked_places AS \
               SELECT current_code AS pnu, place_id FROM ({registry}) \
               WHERE status = 'current' AND current_code IN (SELECT pnu FROM {places}); \
             INSERT INTO {into} SELECT DISTINCT p.pnu, l.code \
               FROM ({lines}) l JOIN asked_places p USING (place_id); \
             DROP TABLE asked_places;"
        ))?;
    }
    Ok(())
}

/// The predicate of each region of the parcel unit the registry at `source` holds.
fn regions(connection: &Connection, source: &Source<'_>) -> anyhow::Result<Vec<String>> {
    let scopes = connection
        .prepare(&format!(
            "SELECT DISTINCT scope FROM {} WHERE unit = 'parcel' ORDER BY scope",
            source.current(PLACES_SOURCE.as_str())?
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    scopes
        .iter()
        .map(|scope| {
            ensure!(
                scope.bytes().all(|byte| byte.is_ascii_alphanumeric()),
                "the region {scope:?} is not a plain name"
            );
            Ok(format!("unit = 'parcel' AND scope = '{scope}'"))
        })
        .collect()
}

/// The contract of `table` as the tables are kept: the bridge's own constant still says it is replaced whole.
fn listed(
    table: lakehouse_domain::TableName,
) -> anyhow::Result<&'static lakehouse_domain::LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The current rows of `table` (the registry or the bridge) at `source` among the keys `within`.
fn current_lines_sql(
    connection: &Connection,
    source: &Source<'_>,
    table: lakehouse_domain::TableName,
    columns: &[&str],
    within: &str,
) -> anyhow::Result<String> {
    let contract = listed(table)?;
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    let read = with_contract_columns(connection, contract, &source.current(table.as_str())?)?;
    Ok(latest.current_rows_sql(&read, columns, within))
}

/// `pnu, place_id, place_unit, place_code_until` of each parcel code of the bridge at `source` among the codes `within`.
///
/// `within` is a predicate on `code` (`TRUE` for every code). A code's id is its open period's, else
/// its latest closed one's (`place_id_join.place_ids`: `valid_to` null first, then the latest
/// `valid_to`, then the id).
///
/// The one reader of the bridge: a caller names [`BRIDGE_SOURCE`] among its inputs (its pin) and
/// asks this function, so a change of where the ids live is a change here alone.
///
/// It reads the bridge's current rows: a line the release took back (a former number whose lot was split since) names no
/// place.
///
/// # Errors
/// Returns an error when `source` does not pin the bridge or `DuckDB` cannot describe it.
pub fn place_ids_sql(
    connection: &Connection,
    source: &Source<'_>,
    within: &str,
) -> anyhow::Result<String> {
    let lines = |columns: &[&str], keys: &str| {
        let keys = format!("unit = 'parcel' AND ({keys})");
        current_lines_sql(connection, source, BRIDGE_SOURCE, columns, &keys)
    };
    let unit_length = foundation_publisher_core::by_pnu_gateway_contract::section_pack_policy()?
        .unit_prefix_length;
    Ok(format!(
        "WITH own AS (SELECT code AS pnu, place_id, valid_to AS place_code_until FROM ( \
           SELECT code, place_id, valid_to, row_number() OVER (PARTITION BY code \
             ORDER BY valid_to IS NOT NULL, valid_to DESC, place_id) AS newest \
           FROM ({asked})) \
         WHERE newest = 1), \
         births AS (SELECT place_id, substr(arg_min(code, {{'from': coalesce(valid_from, ''), 'code': code}}) \
             FILTER (WHERE valid_from <> '{unknown}'), 1, {unit_length}) AS place_unit \
           FROM ({of_places}) GROUP BY place_id) \
         SELECT own.pnu, own.place_id, births.place_unit, own.place_code_until \
         FROM own LEFT JOIN births USING (place_id)",
        asked = lines(&["code", "place_id", "valid_to"], within)?,
        of_places = lines(
            &["code", "place_id", "valid_from"],
            "place_id IN (SELECT place_id FROM own)"
        )?,
        unknown = crate::place_id_release_stage::UNKNOWN_START
    ))
}

/// Gives each row of `built` its place's unit and its code's period end, folded into its digest.
///
/// A place's unit is the pack unit (`by_pnu_section_packs.unit_prefix_length` digits, the legal
/// dong) of the code the place was born under: its earliest bridge line. The by-PNU bake packs a
/// place there and never moves it when its code changes, nor when a number from before the first edition is learnt. `place_code_until`
/// is the end of the row's own code's period (null while the code is the place's open one): of a
/// place's rows under several codes, the bake answers a code with no row of its own by the newest.
/// The resolver decides both here, after a stage that carries place ids built its rows, from the
/// place ids it spooled ([`place_ids_sql`]); no stage and no lane sets them. The digest takes them
/// in so a row whose place's unit or code period moves is appended again.
///
/// # Errors
/// Returns an error when `DuckDB` refuses the statements.
pub fn fill_place_units(connection: &Connection, place_ids: &str) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "ALTER TABLE built ADD COLUMN IF NOT EXISTS place_unit VARCHAR; \
         ALTER TABLE built ADD COLUMN IF NOT EXISTS place_code_until VARCHAR; \
         UPDATE built SET place_unit = places.place_unit, place_code_until = places.place_code_until \
           FROM (SELECT pnu, place_id, place_unit, place_code_until FROM {place_ids} \
                 WHERE place_id IS NOT NULL) places \
           WHERE built.pnu = places.pnu AND built.place_id = places.place_id; \
         UPDATE built SET row_digest = sha256(row_digest || ':' || place_unit || ':' \
             || coalesce(place_code_until, '')) \
           WHERE place_unit IS NOT NULL;"
    ))?;
    Ok(())
}

/// A bridge holding one parcel line no test row holds.
///
/// For a test whose stage carries place ids: the place-id spool refuses a bridge without a parcel line ([`ensure_bridge_held`]), and every
/// row the test builds stays unplaced.
#[cfg(test)]
pub const TEST_BRIDGE: &str = "\
CREATE OR REPLACE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, \
  code VARCHAR, valid_from VARCHAR, valid_to VARCHAR, release_id VARCHAR, published_at_utc TIMESTAMP, \
  version_seq BIGINT); \
INSERT INTO gold_place_id_bridge VALUES ('parcel', '99', 'synthetic-place', '9999999999999999999', \
  '2099-01-01', NULL, 'synthetic-release', TIMESTAMP '2099-01-01', 1);";

/// A registry of the parcel places standing under `current` and of retired ones, each its own id.
#[cfg(test)]
#[must_use]
pub fn test_places(current: &[&str], retired: &[&str]) -> String {
    format!(
        "CREATE OR REPLACE TABLE gold_place_id_registry (unit VARCHAR, scope VARCHAR, \
           place_id VARCHAR, status VARCHAR, current_code VARCHAR, version_seq BIGINT); {}{}",
        test_place_rows("current", current),
        test_place_rows("historic", retired)
    )
}

/// The rows [`test_places`] adds of `pnus`.
#[cfg(test)]
#[must_use]
pub fn test_place_rows(status: &str, pnus: &[&str]) -> String {
    pnus.iter().fold(String::new(), |rows, pnu| {
        let code = if status == "current" {
            format!("'{pnu}'")
        } else {
            "NULL".to_owned()
        };
        rows + &format!(
            "INSERT INTO gold_place_id_registry VALUES ('parcel', '99', '{pnu}', '{status}', {code}, 1); "
        )
    })
}

/// The rule of [`official_pnus_sql`].
///
/// `@lines@` is the bridge's current parcel lines (`code`, `place_id`, `valid_to`), `@within@` a
/// predicate on `code`. A code's own line is its open
/// period, else its latest closed one (the rule of [`place_ids_sql`]); a code whose own line is
/// closed takes the one code its place holds open, when the place holds exactly one open code.
pub const OFFICIAL_PNUS_SQL: &str = "\
WITH lines AS (@lines@), \
own AS (SELECT code, place_id, valid_to FROM ( \
  SELECT code, place_id, valid_to, row_number() OVER (PARTITION BY code \
    ORDER BY valid_to IS NOT NULL, valid_to DESC, place_id) AS newest \
  FROM lines WHERE (@within@)) WHERE newest = 1), \
open AS (SELECT place_id, min(code) AS code FROM lines WHERE valid_to IS NULL \
  GROUP BY place_id HAVING count(DISTINCT code) = 1) \
SELECT own.code AS pnu, open.code AS official_pnu FROM own JOIN open USING (place_id) \
WHERE own.valid_to IS NOT NULL AND open.code <> own.code";

/// `pnu, official_pnu` of each parcel code whose place now stands under another code.
///
/// The codes are the bridge's at `source` among those `within`; the official PNU is the latest
/// official form a document shows, along 1:1 official pairs
/// only. The code has no open period
/// of its own, and its place holds exactly one open parcel code, another one. A place a split or a
/// merge retired holds no open line, and one holding several has no single latest form: neither
/// is relabelled, and a document shows its own PNU.
///
/// The one reader of that form, beside [`place_ids_sql`]: every document, tile and API label asks
/// it. It reads the bridge's current rows (its contract's newest row per key), not every version
/// the bridge appended, and ranks only the lines a closed one shares a code or a place with
/// ([`beside_closed`]).
///
/// # Errors
/// Returns an error when `source` does not pin the bridge, its contract keeps no versions per key,
/// or `DuckDB` cannot describe it.
pub fn official_pnus_sql(
    connection: &Connection,
    source: &Source<'_>,
    within: &str,
) -> anyhow::Result<String> {
    let lines = current_lines_sql(
        connection,
        source,
        BRIDGE_SOURCE,
        &["code", "place_id", "valid_to"],
        &beside_closed(&source.current(BRIDGE_SOURCE.as_str())?),
    )?;
    Ok(OFFICIAL_PNUS_SQL
        .replace("@lines@", &lines)
        .replace("@within@", within))
}

/// The predicate of the parcel lines of `bridge` [`OFFICIAL_PNUS_SQL`] can answer from: those whose code or whose
/// place any version closes a line of.
///
/// A code it relabels has a closed line, and so has the place that line names; the bridge's key holds
/// both columns, so a line's versions pass together and the newest one stays the newest. Nearly every
/// code never moved, and ranking those too sorted the whole bridge.
fn beside_closed(bridge: &str) -> String {
    let closed = |column: &str| {
        format!(
            "{column} IN (SELECT {column} FROM {bridge} WHERE unit = 'parcel' AND valid_to IS NOT NULL)"
        )
    };
    format!(
        "unit = 'parcel' AND ({} OR {})",
        closed("code"),
        closed("place_id")
    )
}

/// Refuses a bridge at `source` that holds no parcel line: a table made again before its first
/// release would give every row no id, and a kind would publish its documents without one.
///
/// # Errors
/// Returns an error when the bridge holds no parcel line or cannot be read.
pub fn ensure_bridge_held(connection: &Connection, source: &Source<'_>) -> anyhow::Result<()> {
    let held: i64 = connection.query_row(
        &format!(
            "SELECT count(*) FROM (SELECT 1 FROM {} WHERE unit = 'parcel' LIMIT 1)",
            source.of(BRIDGE_SOURCE.as_str())?
        ),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        held > 0,
        "{BRIDGE_SOURCE} holds no parcel line: no row can take a place id"
    );
    Ok(())
}

#[cfg(test)]
mod place_unit_tests {
    use super::*;

    /// The lines beside a closed one give the answer every line gives: a moved code, one that moved twice, one closed
    /// by a later version, one opened again, a merge and a split.
    #[test]
    fn the_lines_beside_a_closed_one_answer_for_the_whole_bridge() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE lines (place_id VARCHAR, code VARCHAR, valid_from VARCHAR, valid_to VARCHAR, version INT); \
             INSERT INTO lines VALUES \
               ('stays', 'a', '1', NULL, 1), \
               ('moved', 'b1', '1', '2', 1), ('moved', 'b2', '2', NULL, 1), \
               ('twice', 'c1', '1', '2', 1), ('twice', 'c2', '2', '3', 1), ('twice', 'c3', '3', NULL, 1), \
               ('later', 'd1', '1', NULL, 1), ('later', 'd1', '1', '2', 2), ('later', 'd2', '2', NULL, 2), \
               ('again', 'e1', '1', '2', 1), ('again', 'e1', '1', NULL, 2), ('again', 'e2', '2', NULL, 1), \
               ('merged', 'f1', '1', '2', 1), \
               ('split', 'g1', '1', '2', 1), ('split', 'g2', '2', NULL, 1), ('split', 'g3', '2', NULL, 1), \
               ('taken', 'h1', '1', '2', 1), ('taken', 'h2', '2', NULL, 1), ('taker', 'h1', '2', NULL, 1);",
        )?;
        connection.execute_batch("CREATE VIEW bridge AS SELECT 'parcel' AS unit, * FROM lines;")?;
        let answers = |within: &str| -> anyhow::Result<Vec<(String, String)>> {
            let current = format!(
                "SELECT * EXCLUDE (newest) FROM (SELECT *, row_number() OVER (PARTITION BY place_id, code, valid_from \
                 ORDER BY version DESC) AS newest FROM bridge WHERE {within}) WHERE newest = 1"
            );
            let sql = OFFICIAL_PNUS_SQL
                .replace("@lines@", &current)
                .replace("@within@", "TRUE");
            let mut statement = connection.prepare(&format!("{sql} ORDER BY 1"))?;
            let rows = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        };
        let whole = answers("unit = 'parcel'")?;
        assert_eq!(answers(&beside_closed("bridge"))?, whole);
        let moved = [("b1", "b2"), ("c1", "c3"), ("c2", "c3"), ("d1", "d2")];
        assert_eq!(
            whole,
            moved.map(|(old, new)| (old.to_owned(), new.to_owned()))
        );
        Ok(())
    }

    /// A line the release took back names no place, and neither its code nor its start is the place's any more.
    #[test]
    fn a_line_taken_back_names_no_place() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        let removed = crate::silver_changes::removal_column(listed(BRIDGE_SOURCE)?)
            .context("the bridge marks what it takes back")?;
        connection.execute_batch(&format!(
            "CREATE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, code VARCHAR, \
               valid_from VARCHAR, valid_to VARCHAR, version_seq BIGINT, {removed} VARCHAR); \
             INSERT INTO gold_place_id_bridge VALUES \
               ('parcel', '99', 'p1', '9999911111100010001', '2090-01-01', '2095-01-01', 1, NULL), \
               ('parcel', '99', 'p1', '9999911111100010001', '2090-01-01', NULL, 2, 'removed'), \
               ('parcel', '99', 'p1', '9999922222100010001', '2095-01-01', NULL, 1, NULL), \
               ('parcel', '99', 'p2', '9999933333100020000', '2091-01-01', NULL, 1, NULL), \
               ('parcel', '99', 'p2', '9999933333100020000', '2091-01-01', '2096-01-01', 2, NULL);"
        ))?;
        let sql = place_ids_sql(&connection, &Source::Local, "TRUE")?;
        let found = connection
            .prepare(&format!(
                "SELECT concat_ws(' ', pnu, place_id, place_unit, place_code_until) FROM ({sql}) ORDER BY 1"
            ))?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            found,
            [
                "9999922222100010001 p1 9999922222",
                "9999933333100020000 p2 9999933333 2096-01-01"
            ]
        );
        Ok(())
    }

    /// A place keeps the unit of the code it was born under after its code moves to another dong,
    /// each row knows when its own code closed, and both move the row's digest.
    #[test]
    fn a_place_is_packed_where_it_was_born() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, code VARCHAR, \
               valid_from VARCHAR, valid_to VARCHAR, version_seq BIGINT); \
             INSERT INTO gold_place_id_bridge VALUES \
               ('parcel', '99', 'p1', '9999911111100010001', '2090-01-01', '2095-01-01', 1), \
               ('parcel', '99', 'p1', '9999922222100010001', '2095-01-01', NULL, 1), \
               ('parcel', '99', 'p2', '9999933333100020000', '2091-01-01', NULL, 1);",
        )?;
        let within =
            "code IN ('9999911111100010001', '9999922222100010001', '9999933333100020000')";
        connection.execute_batch(&format!(
            "CREATE TABLE place_ids AS {}; \
             CREATE TABLE built (pnu VARCHAR, place_id VARCHAR, row_digest VARCHAR); \
             INSERT INTO built VALUES ('9999911111100010001', 'p1', 'd0'), \
               ('9999922222100010001', 'p1', 'd1'), \
               ('9999933333100020000', 'p2', 'd2'), ('9999944444100030000', NULL, 'd3');",
            place_ids_sql(&connection, &Source::Local, within)?
        ))?;
        fill_place_units(&connection, "place_ids")?;
        let mut rows = connection
            .prepare("SELECT pnu, place_unit, place_code_until FROM built ORDER BY pnu")?;
        let units = rows
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let unit_length =
            foundation_publisher_core::by_pnu_gateway_contract::section_pack_policy()?
                .unit_prefix_length;
        let born = |code: &str| Some(code[..unit_length].to_owned());
        // The old code's row keeps its closed period's end; the place's open code has none.
        assert_eq!(
            units,
            [
                (
                    "9999911111100010001".to_owned(),
                    born("9999911111100010001"),
                    Some("2095-01-01".to_owned())
                ),
                (
                    "9999922222100010001".to_owned(),
                    born("9999911111100010001"),
                    None
                ),
                (
                    "9999933333100020000".to_owned(),
                    born("9999933333100020000"),
                    None
                ),
                ("9999944444100030000".to_owned(), None, None),
            ]
        );
        let untouched: i64 = connection.query_row(
            "SELECT count(*) FROM built WHERE row_digest IN ('d0', 'd1', 'd2', 'd3')",
            [],
            |row| row.get(0),
        )?;
        // Only the row without a place keeps its digest.
        assert_eq!(untouched, 1);
        Ok(())
    }
}
