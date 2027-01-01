//! The deals inside the industrial complexes: those the parcels' documents list on a parcel some complex's boundary takes
//! in, with the parcels each may be on (`placed.sql`).

use anyhow::{ensure, Context as _};
use foundation_publisher_silver::{
    duckdb::Connection, input_source::Source, place_door::NUMBERS_SOURCE,
    real_transaction_placement_stage::place_numbers_of,
};

use super::{places_at, points, read, told_of};
use crate::{
    gold_versions_support::contract as table_contract, search_index_contract::IndexContract,
    search_name_index_sync::complexes::shapes_into,
};

const PLACED_SQL: &str = include_str!("placed.sql");

/// Every field the answer shows of a deal, and the kind.
const FIELDS: &str = "kind, deal_date, deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, \
                      building_use, land_use, jimok, build_year, floor, jibun_raw, share_dealing_type";

/// The tables they are read from.
pub(super) fn inputs(contract: &IndexContract) -> [&str; 7] {
    let placed = &contract.deals_by_year.placed;
    [
        &contract.parcels.registry,
        NUMBERS_SOURCE.as_str(),
        &placed.documents,
        &placed.zonings,
        &contract.complexes.shapes,
        &contract.parcels.markers,
        &contract.regions.codes,
    ]
}

/// Leaves `deal_places` (`places_at`), the parcels whose marker point a complex takes in, `point_complexes` (`lat`, `lon`,
/// `complexes`), the complexes that take in each of those points, and `placed_official` (`place_id`), the parcels the
/// government's record says are in 산업단지.
fn places_inside(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
) -> anyhow::Result<()> {
    let (complexes, placed) = (&contract.complexes, &contract.deals_by_year.placed);
    shapes_into(
        connection,
        complexes,
        &read(connection, source, &complexes.shapes)?,
    )?;
    let official = placed
        .official_zone_codes
        .iter()
        .map(|code| format!("starts_with(zone_code, '{code}')"))
        .collect::<Vec<_>>()
        .join(" OR ");
    // 1 포함, 2 저촉; 3 is 접함, a parcel only beside it.
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE placed_within AS \
           SELECT p.*, s.complex_id FROM ({every_point}) p \
           JOIN (SELECT complex_id, ST_GeomFromWKB(wkb) AS shape FROM complex_shapes) s \
             ON ST_Contains(s.shape, ST_Point(p.lon, p.lat)); \
         CREATE OR REPLACE TEMP TABLE placed_touched AS SELECT DISTINCT * EXCLUDE (complex_id) FROM placed_within; \
         CREATE OR REPLACE TEMP TABLE point_complexes AS \
           SELECT lat, lon, list(DISTINCT complex_id ORDER BY complex_id) AS complexes FROM placed_within GROUP BY lat, lon; \
         CREATE OR REPLACE TEMP TABLE placed_zoned AS \
           SELECT DISTINCT pnu FROM ({zonings}) WHERE inclusion_code IN ('1', '2') AND ({official});",
        every_point = points(connection, contract, source, "TRUE")?,
        zonings = source.current_rows_sql(
            connection,
            table_contract(&placed.zonings)?,
            &["pnu", "inclusion_code", "zone_code"],
            "TRUE",
        )?,
    ))?;
    place_numbers_of(connection, source, &["placed_touched", "placed_zoned"])?;
    places_at(connection, "SELECT * FROM placed_touched")?;
    Ok(connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE placed_official AS \
           SELECT DISTINCT place_id FROM placed_zoned JOIN place_numbers USING (pnu); \
         DROP TABLE placed_within; DROP TABLE placed_touched; DROP TABLE placed_zoned; DROP TABLE place_numbers; DROP TABLE complex_shapes;",
    )?)
}

/// Leaves `placed_deals` with `point_complexes` beside it ([`places_inside`]). False, and no `placed_deals`, while a
/// document names no deal: by such ones every deal would be one. They are written anew with the names a 시도 at a time.
///
/// # Errors
/// An input is not of its contract's shape, or no parcel lies in a complex.
pub(super) fn into(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
) -> anyhow::Result<bool> {
    let copy = &contract.deals_by_year;
    let placed = &copy.placed;
    places_inside(connection, contract, source)?;
    let kinds = copy
        .kinds
        .iter()
        .map(|(kind, dataset_slug)| format!("('{dataset_slug}', '{kind}')"))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE placed_kinds AS SELECT * FROM (VALUES {kinds}) AS t(dataset_slug, kind);"
    ))?;
    let documents = source.current_rows_sql(
        connection,
        table_contract(&placed.documents)?,
        &["place_id", "real_transaction_json"],
        "place_id IN (SELECT place_id FROM deal_places)",
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE placed_documents AS {documents};"
    ))?;
    let nameless: bool = connection.query_row(
        "SELECT EXISTS (FROM placed_documents WHERE json_array_length(real_transaction_json, '$.transactions') \
           > len(json_extract(real_transaction_json, '$.transactions[*].row_key')))",
        [],
        |row| row.get(0),
    )?;
    if nameless {
        return Ok(false);
    }
    let sql = PLACED_SQL
        .replace("@fields@", FIELDS)
        .replace("@told@", &told_of("kind = 'land'")?);
    connection
        .execute_batch(&sql)
        .context("the deals inside the complexes were not written")?;
    let parcels: i64 =
        connection.query_row("SELECT count(*) FROM deal_places", [], |row| row.get(0))?;
    connection.execute_batch(
        "DROP TABLE placed_rows; DROP TABLE placed_documents; DROP TABLE placed_official; DROP TABLE placed_kinds; DROP TABLE deal_places;",
    )?;
    ensure!(parcels > 0, "no parcel's point lies in a complex");
    Ok(true)
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::{deals_sync::tests::empty_inputs, search_index_contract::index_contract};

    /// One complex about 127.1235, and three places: `a` and `b` in it, `c` beside it. The zoning lines of `b` are written
    /// under the number its 법정동's former code gave it, which only the codes tell. A document lists `deals` for each place
    /// named.
    pub fn inputs_with(
        connection: &Connection,
        contract: &IndexContract,
        deals: &[(&str, Vec<Value>)],
    ) -> anyhow::Result<()> {
        empty_inputs(connection, contract)?;
        let of = |table: &str| Source::Local.of(table);
        let documents = deals
            .iter()
            .map(|(place, deals)| {
                let document = json!({"transactions": deals, "transactions_omitted": 0});
                format!("('{place}', '{document}')")
            })
            .collect::<Vec<_>>()
            .join(", ");
        connection.execute_batch(&format!(
            "INSERT INTO {shapes} BY NAME SELECT 'c1' AS complex_id, 4326 AS geometry_srid, 1 AS version_seq, \
               ST_AsWKB(ST_MakeEnvelope(127.1234, 36.1234, 127.1236, 36.1236)) AS geometry_wkb; \
             INSERT INTO {markers} BY NAME SELECT *, 36.1235 AS marker_lat, 1 AS version_seq FROM (VALUES \
               ('a', '9999910101100010000', 127.1235), ('b', '9999910101100020000', 127.12351), \
               ('c', '9999910101100030000', 127.1239)) AS t(place_id, pnu, marker_lon); \
             INSERT INTO {places} BY NAME SELECT 'parcel' AS unit, '99' AS scope, id AS place_id, 'current' AS status, \
               '999991010110' || lot AS current_code, 1 AS version_seq \
               FROM (VALUES ('a', '0010000'), ('b', '0020000'), ('c', '0030000')) AS t(id, lot); \
             INSERT INTO {numbers} BY NAME SELECT pnu, id AS place_id, '9999920101' AS place_unit, 1 AS version_seq \
               FROM (VALUES ('a', '9999910101100010000'), ('a', '9999920101100010000'), ('b', '9999910101100020000'), \
                 ('c', '9999910101100030000')) AS t(id, pnu); \
             INSERT INTO {codes} BY NAME SELECT '9999920101' AS code, '9999910101' AS current_code, 'current' AS status, 1 AS hops; \
             INSERT INTO {zonings} (pnu, inclusion_code, zone_code, source_snapshot_id) VALUES \
               ('9999910101100010000', '1', 'UHA200', '1'), ('9999910101100010000', '1', 'UQA220', '1'), \
               ('9999920101100020000', '1', 'UHJ100', '1'), ('9999920101100020000', '3', 'UHA200', '2'); \
             INSERT INTO {documents} BY NAME SELECT *, 1 AS version_seq \
               FROM (VALUES {documents_rows}) AS t(place_id, real_transaction_json);",
            shapes = of(&contract.complexes.shapes)?,
            markers = of(&contract.parcels.markers)?,
            places = of(&contract.parcels.registry)?,
            numbers = of(NUMBERS_SOURCE.as_str())?,
            codes = of(&contract.regions.codes)?,
            zonings = of(&contract.deals_by_year.placed.zonings)?,
            documents = of(&contract.deals_by_year.placed.documents)?,
            documents_rows = documents,
        ))?;
        Ok(())
    }

    /// A deal of a document: its key, its price and `more` of its fields, the rest as nothing is said.
    pub fn deal(key: &str, price: i64, more: &Value) -> Value {
        let mut deal = json!({
            "row_key": key, "dataset_slug": "real_transaction_industrial_trade", "deal_date": "2099-01-01",
            "deal_amount_10k_krw": price, "land_area_m2": 1.5, "building_area_m2": null, "building_type": null,
            "building_use": null, "land_use": null, "jimok": null, "build_year": null, "floor": null, "jibun_raw": null,
            "share_dealing_type": null, "cancelled": false, "place_identity_grade": "code_exact",
            "place_candidate_count": null, "place_lots": null,
        });
        if let (Some(deal), Some(more)) = (deal.as_object_mut(), more.as_object()) {
            deal.extend(more.clone());
        }
        deal
    }

    /// Finds those of `deals` and says each row in a line.
    fn placed(deals: &[(&str, Vec<Value>)]) -> anyhow::Result<Vec<String>> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        inputs_with(&connection, &contract, deals)?;
        ensure!(
            into(&connection, &contract, &Source::Local)?,
            "a document names no deal"
        );
        let lines = connection
            .prepare(
                "SELECT concat_ws(' ', kind, legal_dong_code, deal_amount_10k_krw, candidates, \
                   list_aggregate(list_transform(spots, lambda s: \
                     concat(s.candidate, '/', s.lots, '@', s.lon, CASE WHEN s.official THEN '' ELSE '!' END)), \
                     'string_agg', ' ')) FROM placed_deals ORDER BY rowid",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(lines)
    }

    #[test]
    fn a_deal_is_once_with_the_parcels_in_a_complex_it_may_be_on() -> anyhow::Result<()> {
        let whole = json!({});
        let (one, two) = (
            json!({"place_identity_grade": "inferred_score", "place_candidate_count": 1}),
            json!({"place_identity_grade": "inferred_score", "place_candidate_count": 2}),
        );
        let lots = json!({
            "place_identity_grade": "inferred_score", "place_candidate_count": 1,
            "place_lots": ["9999910101100010000", "9999910101100030000"],
        });
        let lines = placed(&[
            (
                "a",
                vec![
                    // Two deals alike in every field: on one parcel, and on a parcel each.
                    deal("k-1", 1, &whole),
                    deal("k-2", 1, &whole),
                    deal("k-3", 2, &two),
                    deal("k-4", 3, &one),
                    deal("k-6", 4, &lots),
                    deal("k-7", 6, &json!({"cancelled": true})),
                    deal(
                        "k-8",
                        7,
                        &json!({"dataset_slug": "real_transaction_apartment_trade"}),
                    ),
                ],
            ),
            ("b", vec![deal("k-3", 2, &two), deal("k-5", 3, &one)]),
            ("c", vec![deal("k-6", 4, &lots), deal("k-9", 5, &whole)]),
        ])?;
        assert_eq!(
            lines,
            [
                "factory 9999910101 1 1 1/1@127.1235",
                "factory 9999910101 1 1 1/1@127.1235",
                // The second parcel's newest lines say it is only beside a complex.
                "factory 9999910101 2 2 1/1@127.1235 2/1@127.12351!",
                "factory 9999910101 3 1 1/1@127.1235",
                "factory 9999910101 3 1 1/1@127.12351!",
                "factory 9999910101 4 1 1/2@127.1235",
            ],
            "one deal of two places is one and two deals alike are two, a bundle keeps the parcel outside in its count, and \
             the parcel outside, the cancelled deal and the house are not here"
        );
        Ok(())
    }

    /// A deal of a document written before they were named.
    pub fn nameless() -> Value {
        let mut nameless = deal("", 1, &json!({}));
        if let Some(fields) = nameless.as_object_mut() {
            fields.remove("row_key");
        }
        nameless
    }
}
