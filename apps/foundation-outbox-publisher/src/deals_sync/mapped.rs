//! The parts of the deals' files the map's deals are read from (`GET /v1/deals/cells/14/{x}/{y}`): of each kind and
//! the years a file holds, the deals whose lot number the source gives whole, at their parcel's marker point
//! (`mapped.sql`). A masked lot's deal is not here: it counts in its 법정동 alone.

use std::path::{Path, PathBuf};

use foundation_publisher_silver::{
    duckdb::Connection, input_source::Source, place_door::NUMBERS_SOURCE,
    real_transaction_placement_stage::resolve_addresses,
};

use super::{places_at, points, priced, standing, KindYears, YearAbout, IN_A_FILE, WHOLE_LOT};
use crate::search_index_contract::IndexContract;

const MAPPED_SQL: &str = include_str!("mapped.sql");

/// The tables whose move writes the parts again. The list of the codes' names an address is read by is not one: it is
/// loaded again every day, and what a code's change does to it moves the codes in force too.
pub(super) fn inputs(contract: &IndexContract) -> [&str; 4] {
    [
        &contract.parcels.registry,
        NUMBERS_SOURCE.as_str(),
        &contract.parcels.markers,
        &contract.regions.codes,
    ]
}

/// The name of the part of `years`: its table's, which every kind's are of, and the years'.
pub(super) fn part(contract: &IndexContract, years: &KindYears) -> String {
    format!("{}-{}", contract.deals_by_year.mapped, years.part())
}

/// Writes the parts of `years` in `dir`. `left_out` of each is the deals whose number no parcel standing today has had.
///
/// # Errors
/// An input is not of its contract's shape, or a file cannot be written.
pub(super) fn write_files(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
    years: Vec<KindYears>,
    dir: &Path,
) -> anyhow::Result<Vec<(String, PathBuf, YearAbout)>> {
    if years.is_empty() {
        return Ok(Vec::new());
    }
    rows_into(connection, contract, source, &years)?;
    let written = years
        .into_iter()
        .map(|years| write_part(connection, contract, years, dir))
        .collect::<anyhow::Result<_>>()?;
    connection.execute_batch("DROP TABLE mapped_rows;")?;
    Ok(written)
}

/// Leaves `mapped_rows`, the deals of `years`, which are not none (`mapped.sql`).
///
/// # Errors
/// An input is not of its contract's shape.
pub(super) fn rows_into(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
    years: &[KindYears],
) -> anyhow::Result<()> {
    const COLUMNS: &str = "dataset_slug, deal_ym, row_key, address_raw, jibun_raw, bonbun, bubun, legal_dong_code, deal_date, \
                           deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, share_dealing_type";
    let deals = years
        .iter()
        .map(|years| {
            Ok(format!(
                "SELECT '{}' AS part, '{}' AS kind, * FROM ({}) WHERE {IN_A_FILE} AND {WHOLE_LOT}",
                years.part(),
                years.kind,
                standing(connection, &contract.deals_by_year, source, years, COLUMNS)?,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(" UNION ALL ");
    connection.execute_batch(&format!("CREATE OR REPLACE TABLE deals_raw AS {deals};"))?;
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

/// The part of `years`, of `mapped_rows`.
fn write_part(
    connection: &Connection,
    contract: &IndexContract,
    years: KindYears,
    dir: &Path,
) -> anyhow::Result<(String, PathBuf, YearAbout)> {
    let part = part(contract, &years);
    let path = dir.join(format!("{part}.duckdb"));
    let _ = std::fs::remove_file(&path);
    let of_years = format!("part = '{}'", years.part());
    connection.execute_batch(&format!(
        "ATTACH '{path}' AS deal_part (ROW_GROUP_SIZE 16384); \
         CREATE TABLE deal_part.{table} AS \
           SELECT kind, pnu, place_id, legal_dong_code, deal_date, deal_amount_10k_krw, lat, lon, x, y, {priced} \
           FROM mapped_rows WHERE {of_years} AND lat IS NOT NULL \
           ORDER BY x, y, pnu, deal_date DESC, row_key; \
         DETACH deal_part;",
        path = path.to_string_lossy().replace('\'', "''"),
        table = contract.deals_by_year.mapped,
        priced = priced("kind = 'land'"),
    ))?;
    let (deals, left_out): (i64, i64) = connection.query_row(
        &format!("SELECT count(lat), count(*) - count(lat) FROM mapped_rows WHERE {of_years}"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let about = YearAbout {
        deals: usize::try_from(deals)?,
        left_out: usize::try_from(left_out)?,
        no_dong_in_force: 0,
        from: years.from,
    };
    Ok((part, path, about))
}

#[cfg(test)]
pub(super) mod tests {
    use foundation_publisher_silver::real_transaction_placement_stage::LEGAL_DONG_SOURCE;

    use super::*;
    use crate::{
        deals_sync::tests::{empty_inputs, write_mapped},
        search_index_contract::index_contract,
    };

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
        let dir = tempfile::tempdir()?;
        let written = write_mapped(&connection, &contract, dir.path())?;
        let counts: Vec<_> = written
            .iter()
            .map(|(part, _, about)| (part.as_str(), about.deals, about.left_out))
            .collect();
        assert_eq!(
            counts,
            [("mapped-factory-2098", 1, 0), ("mapped-factory-2099", 5, 2)],
            "the masked lot and the cancelled deal are not looked for; the parcel without a marker and the one nobody has \
             are told"
        );
        let rows = Connection::open(&written[1].1)?
            .prepare(
                "SELECT concat_ws(' ', x, y, place_id, pnu, lon, legal_dong_code, deal_amount_10k_krw) FROM mapped",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            rows,
            [
                "13977 6426 a 9999910101100010000 127.1235 9999910101 1",
                "13977 6426 a 9999910101100010000 127.1235 9999920101 2",
                "13977 6426 b 9999910101100020000 127.1236 9999920101 3",
                "13977 6426 c 9999910101100030000 127.1237 9999920101 10",
                "13977 6426 c 9999910101100030000 127.1237 9999910101 4",
            ]
        );
        Ok(())
    }
}
