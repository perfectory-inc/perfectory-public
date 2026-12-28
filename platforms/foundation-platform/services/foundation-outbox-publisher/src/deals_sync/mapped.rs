//! The parts of the deals' files the map's deals are read from (`GET /v1/deals/cells/14/{x}/{y}`): of each kind and
//! the years a file holds, the deals whose lot number the source gives whole, at their parcel's marker point
//! (`mapped.sql`). A masked lot's deal is not here: it counts in its 법정동 alone.

use std::path::{Path, PathBuf};

use foundation_publisher_silver::duckdb::Connection;

use super::{
    placed::{codes_into, current, held, located},
    priced, standing, KindYears, YearAbout, IN_A_FILE,
};
use crate::search_name_index_sync::IndexContract;

const MAPPED_SQL: &str = include_str!("mapped.sql");

/// The tables it is written from beside the deals'.
pub(super) fn inputs(contract: &IndexContract) -> [&str; 3] {
    [
        &contract.parcels.registry,
        &contract.parcels.markers,
        &contract.regions.codes,
    ]
}

/// The name of the part of `years`: its table's, which every kind's are of, and the years'.
pub(super) fn part(contract: &IndexContract, years: &KindYears) -> String {
    format!("{}-{}", contract.deals_by_year.mapped, years.part())
}

/// Writes the parts of `years` in `dir`, each table read through the reference `source` gives. `left_out` of each is the deals no parcel in force has the number of.
///
/// # Errors
/// An input is not of its contract's shape, or a file cannot be written.
pub(super) fn write_files(
    connection: &Connection,
    contract: &IndexContract,
    source: &dyn Fn(&str) -> anyhow::Result<String>,
    years: Vec<KindYears>,
    dir: &Path,
) -> anyhow::Result<Vec<(String, PathBuf, YearAbout)>> {
    if years.is_empty() {
        return Ok(Vec::new());
    }
    let copy = &contract.deals_by_year;
    let every_deal = source(&copy.source)?;
    let deals = years
        .iter()
        .map(|years| {
            Ok(format!(
                "SELECT '{}' AS part, '{}' AS kind, pnu, legal_dong_code, deal_date, deal_amount_10k_krw, land_area_m2, \
                        building_area_m2, building_type, share_dealing_type, row_key \
                 FROM ({}) WHERE pnu IS NOT NULL AND {IN_A_FILE}",
                years.part(),
                years.kind,
                standing(copy, &every_deal, years)?,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(" UNION ALL ");
    codes_into(connection, contract, source)?;
    let points = current(
        &contract.parcels.markers,
        &source(&contract.parcels.markers)?,
        "pnu, marker_lat, marker_lon",
        "pnu IN (SELECT held FROM mapped_held)",
    )?;
    connection.execute_batch(
        &MAPPED_SQL
            .replace("@deals@", &deals)
            .replace("@held@", &held("mapped_parcels"))
            .replace("@located@", &located(&points)),
    )?;
    let written = years
        .into_iter()
        .map(|years| write_part(connection, contract, years, dir))
        .collect::<anyhow::Result<_>>()?;
    connection.execute_batch(
        "DROP TABLE mapped_rows; DROP TABLE mapped_held; DROP TABLE mapped_parcels; DROP TABLE mapped_deals;",
    )?;
    Ok(written)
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
           SELECT * EXCLUDE (part, row_key), {priced} FROM mapped_rows WHERE {of_years} AND lat IS NOT NULL \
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
mod tests {
    use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;

    use super::*;
    use crate::{
        deals_sync::{placed, tests::write_mapped},
        gold_versions_support::contract as table_contract,
        search_name_index_sync::index_contract,
    };

    /// 법정동 9999920101 became 9999910101. Parcel `1` has a point under both, `2` under the former code alone.
    #[test]
    fn a_whole_lots_deal_is_at_its_parcel_under_the_code_in_force() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        let mut names = placed::tests::empty_inputs(&connection, &contract)?;
        let copy = &contract.deals_by_year;
        create_contract_table(&connection, table_contract(&copy.source)?, "deals")?;
        names.insert(copy.source.clone(), "deals".to_owned());
        connection.execute_batch(&format!(
            "INSERT INTO {markers} BY NAME SELECT *, 36.1235 AS marker_lat, 1 AS version_seq FROM (VALUES \
               ('9999910101100010000', 127.1235), ('9999920101100010000', 127.1239), \
               ('9999920101100020000', 127.1236)) AS t(pnu, marker_lon); \
             INSERT INTO {codes} BY NAME SELECT '9999920101' AS code, '9999910101' AS current_code, 'current' AS status; \
             INSERT INTO deals BY NAME SELECT * EXCLUDE (price), '{factory}' AS dataset_slug, left(pnu, 10) AS legal_dong_code, \
               DATE '2099-01-02' AS deal_date, 'r' || price AS row_key, price AS deal_amount_10k_krw, \
               '1' AS source_snapshot_id, TIMESTAMP '2099-01-01' AS ingested_at_utc FROM (VALUES \
               ('209901', '9999910101100010000', 1, false), ('209901', '9999920101100010000', 2, false), \
               ('209901', '9999910101100020000', 3, false), ('209901', '9999910101100030000', 4, false), \
               ('209901', '9999910101100010000', 5, true), ('209901', NULL, 6, false), \
               ('209801', '9999910101100010000', 7, false)) AS t(deal_ym, pnu, price, cancelled);",
            markers = names[&contract.parcels.markers],
            codes = names[&contract.regions.codes],
            factory = copy.kinds["factory"],
        ))?;
        let dir = tempfile::tempdir()?;
        let source = |table: &str| Ok(names[table].clone());
        let written = write_mapped(&connection, &contract, "deals", &source, dir.path())?;
        let counts: Vec<_> = written
            .iter()
            .map(|(part, _, about)| (part.as_str(), about.deals, about.left_out))
            .collect();
        assert_eq!(
            counts,
            [("mapped-factory-2098", 1, 0), ("mapped-factory-2099", 3, 1)],
            "the masked lot and the cancelled deal are not looked for; the parcel nobody has is told"
        );
        let rows = Connection::open(&written[1].1)?
            .prepare(
                "SELECT concat_ws(' ', x, y, right(pnu, 9), left(pnu, 10), lon, deal_amount_10k_krw) FROM mapped",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            rows,
            [
                "13977 6426 100010000 9999910101 127.1235 1",
                "13977 6426 100010000 9999910101 127.1235 2",
                "13977 6426 100020000 9999910101 127.1236 3",
            ]
        );
        Ok(())
    }
}
