//! The one reader of the place-id release's bridge, for the two that ask by number and read no door: the search copy and the
//! broker roster.
//!
//! A number's place is the parcel id `gold.place_id_bridge` holds for it (unit `parcel`): the open period of that code, else
//! its latest closed one, which its current code's line holds too. A number whose region has not been released yet has none.
//! The parcel tables take their places from `gold.place_number` (`place_door`).

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{industrial_complex_lakehouse_contracts, PLACE_ID_BRIDGE_UNKNOWN_START};

use crate::input_source::{is_plain, Source};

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

/// The contract of `table` as the tables are kept: the bridge's own constant still says it is replaced whole.
fn listed(
    table: lakehouse_domain::TableName,
) -> anyhow::Result<&'static lakehouse_domain::LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The current rows of `table` (the registry, the bridge or the numbers) at `source` among the keys `within`.
pub(crate) fn current_lines_sql(
    connection: &Connection,
    source: &Source<'_>,
    table: lakehouse_domain::TableName,
    columns: &[&str],
    within: &str,
) -> anyhow::Result<String> {
    source.current_rows_sql(connection, listed(table)?, columns, within)
}

/// The one rule of which of the bridge's lines answers the number in the column `number`: its open period's, else its
/// latest closed one's.
pub(crate) fn newest_line_sql(number: &str) -> String {
    format!(
        "row_number() OVER (PARTITION BY {number} \
         ORDER BY valid_to IS NOT NULL, valid_to DESC, place_id)"
    )
}

/// The regions the parcels' rows of `table` (the registry or the bridge) are of, those no build makes any more among them.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read them or one is no plain name.
pub fn regions_held(connection: &Connection, table: &str) -> anyhow::Result<Vec<String>> {
    let regions = connection
        .prepare(&format!(
            "SELECT DISTINCT scope FROM {table} WHERE unit = 'parcel' ORDER BY scope"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for region in &regions {
        ensure!(is_plain(region), "{region:?} is no region of {table}");
    }
    Ok(regions)
}

/// The 동 a place was born in, over its lines of the bridge: the first digits of its earliest dated code, the lower of two
/// of the same day.
///
/// # Errors
/// Returns an error when the pack policy cannot be read.
pub(crate) fn born_in_sql() -> anyhow::Result<String> {
    let digits = foundation_publisher_core::by_pnu_gateway_contract::section_pack_policy()?
        .unit_prefix_length;
    Ok(format!(
        "substr(arg_min(code, {{'from': coalesce(valid_from, ''), 'code': code}}) \
         FILTER (WHERE valid_from <> '{PLACE_ID_BRIDGE_UNKNOWN_START}'), 1, {digits})"
    ))
}

/// `pnu, place_id, place_unit` of each parcel code of the bridge at `source` among the codes `within`.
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
    Ok(format!(
        "WITH own AS (SELECT code AS pnu, place_id FROM ( \
           SELECT code, place_id, {newest} AS newest FROM ({asked})) \
         WHERE newest = 1), \
         births AS (SELECT place_id, {born_in} AS place_unit FROM ({of_places}) GROUP BY place_id) \
         SELECT own.pnu, own.place_id, births.place_unit \
         FROM own LEFT JOIN births USING (place_id)",
        asked = lines(&["code", "place_id", "valid_to"], within)?,
        of_places = lines(
            &["code", "place_id", "valid_from"],
            "place_id IN (SELECT place_id FROM own)"
        )?,
        newest = newest_line_sql("code"),
        born_in = born_in_sql()?,
    ))
}

#[cfg(test)]
mod place_unit_tests {
    use super::*;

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
                "SELECT concat_ws(' ', pnu, place_id, place_unit) FROM ({sql}) ORDER BY 1"
            ))?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            found,
            [
                "9999922222100010001 p1 9999922222",
                "9999933333100020000 p2 9999933333"
            ]
        );
        Ok(())
    }

    /// A place keeps the unit of the code it was born under after its code moves to another dong.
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
        let sql = place_ids_sql(&connection, &Source::Local, "TRUE")?;
        let units = connection
            .prepare(&format!("SELECT pnu, place_unit FROM ({sql}) ORDER BY pnu"))?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let unit_length =
            foundation_publisher_core::by_pnu_gateway_contract::section_pack_policy()?
                .unit_prefix_length;
        let born = |code: &str| Some(code[..unit_length].to_owned());
        assert_eq!(
            units,
            [
                (
                    "9999911111100010001".to_owned(),
                    born("9999911111100010001")
                ),
                (
                    "9999922222100010001".to_owned(),
                    born("9999911111100010001")
                ),
                (
                    "9999933333100020000".to_owned(),
                    born("9999933333100020000")
                ),
            ]
        );
        Ok(())
    }
}
