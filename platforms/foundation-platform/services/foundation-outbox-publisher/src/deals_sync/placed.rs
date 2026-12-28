//! The part of the deals' files that `GET /v1/deals` counts the deals inside a complex from: the deals the parcels'
//! documents list on a parcel some complex's boundary takes in, with the parcels each may be on (`placed.sql`).
//!
//! Which complex a parcel is in is not written: the data API works it out from the boundary when asked. A parcel in no
//! complex is left out only because nobody asks for it.

use std::{collections::BTreeMap, path::Path};

use anyhow::{ensure, Context as _};
use foundation_publisher_silver::duckdb::Connection;
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};

use super::{told_of, YearAbout};
use crate::{
    gold_versions_support::contract as table_contract,
    search_name_index_sync::{complexes::shapes_into, IndexContract},
};

const PLACED_SQL: &str = include_str!("placed.sql");

/// What tells one deal from another: every field the answer shows, and the kind.
const FIELDS: &str = "kind, deal_date, deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, \
                      building_use, land_use, jimok, build_year, floor, jibun_raw, share_dealing_type";

/// The tables it is written from; the registry's snapshot also says which edition the files are of (`edition_place`).
pub(super) fn inputs(contract: &IndexContract) -> [&str; 6] {
    let placed = &contract.deals_by_year.placed;
    [
        &contract.parcels.registry,
        &placed.documents,
        &placed.zonings,
        &contract.complexes.shapes,
        &contract.parcels.markers,
        &contract.regions.codes,
    ]
}

/// `placed_codes`: every 법정동 code a parcel may stand under and the one in force.
pub(super) fn codes_into(
    connection: &Connection,
    contract: &IndexContract,
    source: &dyn Fn(&str) -> anyhow::Result<String>,
) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE placed_codes AS \
           WITH moved AS (SELECT code, current_code FROM {codes} WHERE status = '{in_force}') \
           SELECT * FROM moved UNION SELECT current_code, current_code FROM moved;",
        codes = source(&contract.regions.codes)?,
        in_force = contract.regions.current_status,
    ))?;
    Ok(())
}

/// Every number the rows of `parcels` may stand under (`held`), as SQL: a table not built since a code moved holds the
/// former one.
pub(super) fn held(parcels: &str) -> String {
    format!(
        "SELECT coalesce(c.code, left(p.pnu, 10)) || substr(p.pnu, 11) AS held, p.pnu \
         FROM {parcels} p LEFT JOIN placed_codes c ON c.current_code = left(p.pnu, 10)"
    )
}

/// The marker point (`at`) of each parcel of `points`, by its number under the code in force, as SQL: one that stands
/// under it before one a former code left.
pub(super) fn located(points: &str) -> String {
    format!(
        "SELECT coalesce(c.current_code, left(p.pnu, 10)) || substr(p.pnu, 11) AS pnu, \
                arg_min({{'lat': round(marker_lat, 6), 'lon': round(marker_lon, 6)}}, \
                        c.current_code IS DISTINCT FROM left(p.pnu, 10)) AS at \
         FROM ({points}) p LEFT JOIN placed_codes c ON c.code = left(p.pnu, 10) GROUP BY 1"
    )
}

/// The current rows of `table`, read from `source`, for the parcels `filter` keeps.
pub(super) fn current(
    table: &str,
    source: &str,
    columns: &str,
    filter: &str,
) -> anyhow::Result<String> {
    Ok(table_contract(table)?
        .current_rows_sql_template()
        .with_context(|| format!("{table} keeps no versions per key"))?
        .replace(CURRENT_ROWS_COLUMNS, columns)
        .replace(CURRENT_ROWS_SOURCE, source)
        .replace(CURRENT_ROWS_FILTER, filter))
}

/// The file at `path`, each of [`inputs`] read through the reference `source` gives, `heads` their snapshots.
///
/// # Errors
/// An input is not of its contract's shape, or no parcel lies in a complex.
pub(super) fn write_file(
    connection: &Connection,
    contract: &IndexContract,
    source: &dyn Fn(&str) -> anyhow::Result<String>,
    heads: BTreeMap<String, i64>,
    path: &Path,
) -> anyhow::Result<YearAbout> {
    let _ = std::fs::remove_file(path);
    let copy = &contract.deals_by_year;
    let placed = &copy.placed;
    shapes_into(
        connection,
        &contract.complexes,
        &source(&contract.complexes.shapes)?,
    )?;
    let kinds = copy
        .kinds
        .iter()
        .map(|(kind, dataset_slug)| format!("('{dataset_slug}', '{kind}')"))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE placed_kinds AS SELECT * FROM (VALUES {kinds}) AS t(dataset_slug, kind); \
         ATTACH '{path}' AS deal_part (ROW_GROUP_SIZE 16384);",
        path = path.to_string_lossy().replace('\'', "''"),
    ))?;
    codes_into(connection, contract, source)?;
    let every_point = source(&contract.parcels.markers)?;
    let of_held = "pnu IN (SELECT held FROM placed_held)";
    let points = current(
        &contract.parcels.markers,
        &every_point,
        "pnu, marker_lat, marker_lon",
        "pnu IN (SELECT pnu FROM placed_touched)",
    )?;
    let documents = current(
        &placed.documents,
        &source(&placed.documents)?,
        "pnu, real_transaction_json",
        of_held,
    )?;
    let zonings = current(
        &placed.zonings,
        &source(&placed.zonings)?,
        "pnu, inclusion_code, zone_code",
        of_held,
    )?;
    let official = placed
        .official_zone_codes
        .iter()
        .map(|code| format!("starts_with(z.zone_code, '{code}')"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let target = format!("deal_part.{}", placed.table);
    let sql = [
        ("@target@", target.as_str()),
        ("@every_point@", &every_point),
        ("@located@", &located(&points)),
        ("@held@", &held("placed_parcels")),
        ("@documents@", &documents),
        ("@zonings@", &zonings),
        ("@official@", &official),
        ("@fields@", FIELDS),
        ("@told@", &told_of("kind = 'land'")?),
    ]
    .iter()
    .fold(PLACED_SQL.to_owned(), |sql, (name, value)| {
        sql.replace(name, value)
    });
    connection
        .execute_batch(&sql)
        .context("the deals inside the complexes were not written")?;
    let (deals, parcels): (i64, i64) = connection.query_row(
        &format!("SELECT (SELECT count(*) FROM {target}), (SELECT count(*) FROM placed_parcels)"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    connection.execute_batch(
        "DETACH deal_part; DROP TABLE placed_rows; DROP TABLE placed_official; DROP TABLE placed_held; \
         DROP TABLE placed_parcels; DROP TABLE placed_touched; DROP TABLE complex_shapes;",
    )?;
    ensure!(parcels > 0, "no parcel's point lies in a complex");
    Ok(YearAbout {
        deals: usize::try_from(deals)?,
        left_out: 0,
        no_dong_in_force: 0,
        from: heads,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;

    use super::*;
    use crate::search_name_index_sync::index_contract;

    /// Each of the part's inputs, empty, in `connection`, and the name it is read by.
    pub fn empty_inputs(
        connection: &Connection,
        contract: &IndexContract,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
        inputs(contract)
            .into_iter()
            .map(|table| {
                let name = format!("input_{}", table.replace('.', "_"));
                create_contract_table(connection, table_contract(table)?, &name)?;
                Ok((table.to_owned(), name))
            })
            .collect()
    }

    /// One complex about 127.1235, and three parcels: `1` and `2` in it, `3` beside it. `2` lies in it under the code its
    /// 법정동 had. A document lists `deals` for each parcel named.
    fn inputs_with(
        connection: &Connection,
        contract: &IndexContract,
        deals: &[(&str, &str)],
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let names = empty_inputs(connection, contract)?;
        let of = |table: &str| &names[table];
        let documents = deals
            .iter()
            .map(|(pnu, deals)| {
                format!(
                    "('{pnu}', '{{\"transactions\":[{deals}],\"transactions_omitted\":0}}', '', '', '', 1)"
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        connection.execute_batch(&format!(
            "INSERT INTO {shapes} BY NAME SELECT 'c1' AS complex_id, 4326 AS geometry_srid, 1 AS version_seq, \
               ST_AsWKB(ST_MakeEnvelope(127.1234, 36.1234, 127.1236, 36.1236)) AS geometry_wkb; \
             INSERT INTO {markers} BY NAME SELECT *, 36.1235 AS marker_lat, 1 AS version_seq FROM (VALUES \
               ('9999910101100010000', 127.1235), ('9999920101100020000', 127.12351), ('9999910101100030000', 127.1239)) \
               AS t(pnu, marker_lon); \
             INSERT INTO {codes} BY NAME SELECT * FROM (VALUES ('9999910101', '9999910101', 'current'), \
               ('9999920101', '9999910101', 'current')) AS t(code, current_code, status); \
             INSERT INTO {zonings} (pnu, inclusion_code, zone_code, source_snapshot_id) VALUES \
               ('9999910101100010000', '1', 'UHA200', '1'), ('9999910101100010000', '1', 'UQA220', '1'), \
               ('9999920101100020000', '1', 'UHJ100', '1'), ('9999920101100020000', '3', 'UHA200', '2'); \
             INSERT INTO {documents} (pnu, real_transaction_json, row_digest, source_snapshot_id, published_at_utc, \
                                      version_seq) VALUES {documents_rows};",
            shapes = of(&contract.complexes.shapes),
            markers = of(&contract.parcels.markers),
            codes = of(&contract.regions.codes),
            zonings = of(&contract.deals_by_year.placed.zonings),
            documents = of(&contract.deals_by_year.placed.documents),
            documents_rows = documents,
        ))?;
        Ok(names)
    }

    /// A deal of a document: its price and `more` of its fields.
    fn deal(price: i64, more: &str) -> String {
        format!(
            "{{\"dataset_slug\":\"real_transaction_industrial_trade\",\"deal_date\":\"2099-01-01\",\
              \"deal_amount_10k_krw\":{price},\"land_area_m2\":1.5,\"cancelled\":false,{more}}}"
        )
    }

    #[test]
    fn a_deal_is_once_with_the_parcels_in_a_complex_it_may_be_on() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        let whole = "\"place_identity_grade\":\"code_exact\"";
        let two = "\"place_identity_grade\":\"inferred_score\",\"place_candidate_count\":2";
        let before = "\"place_identity_grade\":\"inferred_same_main_lot_group\"";
        let lots = "\"place_identity_grade\":\"inferred_score\",\"place_candidate_count\":1,\
                    \"place_lots\":[\"9999910101100010000\",\"9999910101100030000\"]";
        let cancelled = deal(6, whole).replace("\"cancelled\":false", "\"cancelled\":true");
        let house = deal(7, whole).replace("industrial", "apartment");
        let names = inputs_with(
            &connection,
            &contract,
            &[
                (
                    "9999910101100010000",
                    // The first two alike: two parcels of one size, sold on one day for one price.
                    &[
                        deal(1, whole),
                        deal(1, whole),
                        deal(2, two),
                        deal(3, before),
                        deal(4, lots),
                        cancelled,
                        house,
                    ]
                    .join(","),
                ),
                ("9999920101100020000", &deal(2, two)),
                (
                    "9999910101100030000",
                    &[deal(4, lots), deal(5, whole)].join(","),
                ),
            ],
        )?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("placed");
        let source = |table: &str| Ok(names[table].clone());
        let about = write_file(&connection, &contract, &source, BTreeMap::new(), &path)?;
        assert_eq!(about.deals, 5);
        let written = Connection::open(&path)?
            .prepare(
                "SELECT concat_ws(' ', kind, legal_dong_code, deal_amount_10k_krw, coalesce(candidates::VARCHAR, '?'), \
                   list_aggregate(list_transform(spots, lambda s: \
                     concat(s.candidate, '/', s.lots, '@', s.lon, CASE WHEN s.official THEN '' ELSE '!' END)), \
                     'string_agg', ' ')) FROM placed",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            written,
            [
                "factory 9999910101 1 1 1/1@127.1235",
                "factory 9999910101 1 1 1/1@127.1235",
                // The second parcel's newest lines say it is only beside a complex.
                "factory 9999910101 2 2 1/1@127.1235 2/1@127.12351!",
                "factory 9999910101 3 ? 1/1@127.1235",
                "factory 9999910101 4 1 1/2@127.1235",
            ],
            "one deal of two places is one, a bundle keeps the parcel outside in its count, and the parcel outside, the \
             cancelled deal and the house are not here"
        );
        Ok(())
    }
}
