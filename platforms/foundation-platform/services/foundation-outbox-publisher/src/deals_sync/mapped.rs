//! The deals the map shows on their parcels: those whose lot number the source gives whole, at their parcel's marker point
//! (`mapped.sql`). A masked lot's deal is not here: it counts in its 법정동 alone.

use std::collections::BTreeSet;

use anyhow::ensure;
use foundation_publisher_silver::{
    duckdb::Connection,
    input_source::Source,
    place_door::NUMBERS_SOURCE,
    real_transaction_placement_stage::{resolve_addresses, LOT_MACROS},
};

use super::{places_at, points, read, IN_A_FILE};
use crate::{
    gold_versions_support::contract as table_contract, search_index_contract::IndexContract,
};

/// The deals whose lot number the source gives whole ([`LOT_MACROS`]).
const WHOLE_LOT: &str = "rt_lot(jibun_raw, bonbun, bubun).main IS NOT NULL";

const MAPPED_SQL: &str = include_str!("mapped.sql");

/// The tables beside the deals' whose move tells them again. The list of the codes' names an address is read by is not one: it is
/// loaded again every day, and what a code's change does to it moves the codes in force too.
pub(super) fn inputs(contract: &IndexContract) -> [&str; 4] {
    [
        &contract.parcels.registry,
        NUMBERS_SOURCE.as_str(),
        &contract.parcels.markers,
        &contract.regions.codes,
    ]
}

/// Leaves `mapped_rows` (`mapped.sql`), of the kinds of which the source gives any lot number whole: one it
/// masks throughout is not ranked for nothing.
///
/// # Errors
/// An input is not of its contract's shape.
pub(super) fn rows_into(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
) -> anyhow::Result<()> {
    const COLUMNS: &str = "dataset_slug, deal_ym, row_key, address_raw, jibun_raw, bonbun, bubun, legal_dong_code, deal_date, \
                           deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, share_dealing_type";
    connection.execute_batch(LOT_MACROS)?;
    let copy = &contract.deals_by_year;
    let whole: BTreeSet<String> = connection
        .prepare(&format!(
            "SELECT DISTINCT dataset_slug FROM {} WHERE {WHOLE_LOT}",
            read(connection, source, &copy.source)?
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let (mut kinds, mut slugs) = (Vec::new(), Vec::new());
    for (kind, slug) in &copy.kinds {
        if whole.contains(slug) {
            kinds.push(format!("WHEN '{slug}' THEN '{kind}'"));
            slugs.push(format!("'{slug}'"));
        }
    }
    ensure!(!slugs.is_empty(), "no deal has its whole lot number");
    let current = source.current_rows_sql(
        connection,
        table_contract(&copy.source)?,
        &[COLUMNS, "cancelled"],
        &format!("dataset_slug IN ({})", slugs.join(", ")),
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE deals_raw AS \
           SELECT CASE dataset_slug {} END AS kind, {COLUMNS} FROM ({current}) \
           WHERE NOT coalesce(cancelled, false) AND {IN_A_FILE} AND {WHOLE_LOT};",
        kinds.join(" ")
    ))?;
    resolve_addresses(connection, source)?;
    let of_places = "place_id IN (SELECT place_id FROM place_numbers)";
    places_at(
        connection,
        &points(connection, contract, source, of_places)?,
    )?;
    connection.execute_batch(MAPPED_SQL)?;
    Ok(connection.execute_batch(
        "DROP TABLE deal_places; DROP TABLE place_numbers; DROP TABLE resolved; DROP TABLE deals_raw;",
    )?)
}

#[cfg(test)]
pub(super) mod tests {
    use foundation_publisher_silver::real_transaction_placement_stage::LEGAL_DONG_SOURCE;

    use super::*;
    use crate::{deals_sync::tests::empty_inputs, search_index_contract::index_contract};

    /// A town whose 법정동 9999920101 became 9999910101, which the numbers of `a` and `b` tell and the codes alone tell of `c`. The marker
    /// of `b` still says its former number, `c` was renumbered by itself (lot 9 before) and `d` has no marker.
    pub fn town(connection: &Connection, contract: &IndexContract) -> anyhow::Result<()> {
        empty_inputs(connection, contract)?;
        let of = |table: &str| Source::Local.of(table);
        connection.execute_batch(&format!(
            "INSERT INTO {codes} BY NAME SELECT '9999920101' AS code, '9999910101' AS current_code, 'current' AS status, 1 AS hops; \
             INSERT INTO {names} BY NAME SELECT *, '2099-01-01' AS snapshot_date FROM (VALUES \
               ('9999910101', '가상도 새시 임시동', '존재'), ('9999920101', '가상도 옛시 임시동', '폐지')) AS t(region_cd, full_name, status); \
             INSERT INTO {places} BY NAME SELECT 'parcel' AS unit, '99' AS scope, id AS place_id, 'current' AS status, \
               '999991010110' || lot AS current_code, 1 AS version_seq \
               FROM (VALUES ('a', '0010000'), ('b', '0020000'), ('c', '0030000'), ('d', '0040000')) AS t(id, lot); \
             INSERT INTO {numbers} BY NAME SELECT pnu, id AS place_id, '9999920101' AS place_unit, 1 AS version_seq FROM (VALUES \
               ('a', '9999910101100010000'), ('a', '9999920101100010000'), ('b', '9999910101100020000'), \
               ('b', '9999920101100020000'), ('c', '9999910101100030000'), ('c', '9999910101100090000'), \
               ('d', '9999910101100040000')) AS t(id, pnu); \
             INSERT INTO {markers} BY NAME SELECT *, 36.1235 AS marker_lat, 1 AS version_seq FROM (VALUES \
               ('a', '9999910101100010000', 127.1235), ('b', '9999920101100020000', 127.1236), \
               ('c', '9999910101100030000', 127.1237)) AS t(place_id, pnu, marker_lon); \
             INSERT INTO {deals} BY NAME SELECT * EXCLUDE (city, price), '{factory}' AS dataset_slug, \
               '가상도 ' || city || ' 임시동' AS address_raw, \
               CASE city WHEN '새시' THEN '9999910101' ELSE '9999920101' END AS legal_dong_code, \
               DATE '2099-01-02' AS deal_date, 'r' || price AS row_key, price AS deal_amount_10k_krw, \
               '1' AS source_snapshot_id, TIMESTAMP '2099-01-01' AS ingested_at_utc FROM (VALUES \
               ('209901', '새시', '1', 1, false), ('209901', '옛시', '1', 2, false), ('209901', '옛시', '2', 3, false), \
               ('209901', '새시', '9', 4, false), ('209901', '새시', '4', 5, false), ('209901', '새시', '7', 6, false), \
               ('209901', '새시', '1', 7, true), ('209901', '새시', '1*', 8, false), ('209801', '새시', '1', 9, false), \
               ('209901', '옛시', '3', 10, false)) \
               AS t(deal_ym, city, jibun_raw, price, cancelled);",
            codes = of(&contract.regions.codes)?,
            names = of(LEGAL_DONG_SOURCE.as_str())?,
            places = of(&contract.parcels.registry)?,
            numbers = of(NUMBERS_SOURCE.as_str())?,
            markers = of(&contract.parcels.markers)?,
            deals = of(&contract.deals_by_year.source)?,
            factory = contract.deals_by_year.kinds["factory"],
        ))?;
        Ok(())
    }

    #[test]
    fn a_whole_lots_deal_is_at_the_place_that_had_the_number() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        town(&connection, &contract)?;
        rows_into(&connection, &contract, &Source::Local)?;
        let nowhere: i64 = connection.query_row(
            "SELECT count(*) FROM mapped_rows WHERE lat IS NULL",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(
            nowhere, 2,
            "the masked lot and the cancelled deal are not looked for; the parcel without a marker and the one nobody has \
             are on no parcel"
        );
        let rows = connection
            .prepare(
                "SELECT concat_ws(' ', x, y, place_id, pnu, lon, legal_dong_code, deal_amount_10k_krw) FROM mapped_rows \
                 WHERE lat IS NOT NULL ORDER BY deal_amount_10k_krw",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            rows,
            [
                "13977 6426 a 9999910101100010000 127.1235 9999910101 1",
                "13977 6426 a 9999910101100010000 127.1235 9999920101 2",
                "13977 6426 b 9999910101100020000 127.1236 9999920101 3",
                "13977 6426 c 9999910101100030000 127.1237 9999910101 4",
                "13977 6426 a 9999910101100010000 127.1235 9999910101 9",
                "13977 6426 c 9999910101100030000 127.1237 9999920101 10",
            ]
        );
        Ok(())
    }
}
