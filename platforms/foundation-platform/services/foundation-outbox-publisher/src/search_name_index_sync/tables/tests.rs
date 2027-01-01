//! The tables of a nation of one town, by the columns the data API reads.

use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;

use anyhow::bail;

use super::*;
use crate::{edition_tables::tests::given, search_name_index_sync::index_contract};

/// Two lands of 가동 inside the boundary of 가단지, a land of 라동 outside it that was born in another 시도, and one of a
/// 동 that changed its code, which stands no more. The other complexes have no boundary: the place of one is told by the
/// 동 of its address, of another by its factories, and of the last by its road.
const NATION: &str = "
INSERT INTO silver_legal_dong_code_current BY NAME SELECT * FROM (VALUES
  ('9999900000', '9999900000', 'current', 0), ('9999910100', '9999910100', 'current', 0),
  ('9999910200', '9999910100', 'current', 1), ('9999910300', NULL, 'split', 1),
  ('9999910400', '9999910400', 'current', 0), ('9999920100', '9999920100', 'current', 0),
  ('9999920200', '9999920100', 'current', 1)) AS t(code, current_code, status, hops);
INSERT INTO silver_legal_dong_code BY NAME SELECT * FROM (VALUES
  (DATE '2090-01-01', '9999910300', '가상도 가상시 옛다동', '존재'),
  (DATE '2090-02-01', '9999900000', '가상도 가상시', '존재'), (DATE '2090-02-01', '9999910100', '가상도 가상시 가동', '존재'),
  (DATE '2090-02-01', '9999910200', '가상도 가상시 나동', '폐지'), (DATE '2090-02-01', '9999910300', '가상도 가상시 다동', '폐지'),
  (DATE '2090-02-01', '9999910400', '가상도 가상시 라동', '존재')) AS t(snapshot_date, region_cd, full_name, status);
INSERT INTO gold_search_name BY NAME SELECT * FROM (VALUES
  ('r0', 'region', '가상시', '가상도 가상시', '9999900000', NULL, NULL, 1, NULL),
  ('r1', 'region', '옛가동', '가상도 가상시 옛가동', '9999910100', 36.1231, 127.1231, 1, NULL),
  ('r1', 'region', '가동', '가상도 가상시 가동', '9999910100', 36.1232, 127.1232, 2, NULL),
  ('r2', 'region', '나동', '가상도 가상시 나동', '9999910200', 36.1231, 127.1231, 1, NULL),
  ('r4', 'region', '라동', '가상도 가상시 라동', '9999910400', 36.1234, 127.1234, 1, NULL),
  ('r5', 'region', '마동', '가상도 가상시 마동', '9999910500', 36.1235, 127.1235, 2, 'removed'),
  ('r6', 'region', '코드 모름', '코드 모름', NULL, 36.1236, 127.1236, 1, NULL),
  ('c1', 'complex', '가단지', '가단지', '9999910100', 36.1232, 127.1232, 1, NULL))
  AS t(name_id, kind, name, display_name, legal_dong_code, lat, lon, version_seq, row_state);
INSERT INTO gold_place_id_registry BY NAME SELECT 1 AS version_seq, * FROM (VALUES
  ('admin', 'national', 'x', 'current', '9999910100'), ('parcel', '99', 'p1', 'current', '9999910100100010000'),
  ('parcel', '99', 'p2', 'current', '9999910100100020000'), ('parcel', '99', 'p3', 'historic', '9999920200100010000'),
  ('parcel', '98', 'p4', 'current', '9999910400100010000')) AS t(unit, scope, place_id, status, current_code);
INSERT INTO gold_place_id_bridge BY NAME SELECT 1 AS version_seq, 'parcel' AS unit, '2090-01-01' AS valid_from, * FROM (VALUES
  ('99', 'p1', '9999910100100010000'), ('99', 'p2', '9999910100100020000'), ('99', 'p3', '9999920200100010000'),
  ('98', 'p4', '98' || '99910100100010000'), ('98', 'p4', '9999910400100010000')) AS t(scope, place_id, code);
INSERT INTO gold_place_id_bridge BY NAME SELECT 1 AS version_seq, 'admin' AS unit, '2090-01-01' AS valid_from,
  'national' AS scope, 'y' AS place_id, '9999920100' AS code;
INSERT INTO gold_parcel_marker BY NAME SELECT 1 AS version_seq, * FROM (VALUES
  ('p1', '9999910100', 127.1231, 36.1231), ('p2', '9999910100', 127.1232000004, 36.1232),
  ('p4', '9899910100', 127.1239, 36.1239)) AS t(place_id, place_unit, marker_lon, marker_lat);
INSERT INTO gold_industrial_complex_boundary BY NAME
SELECT 1 AS version_seq, 4326 AS geometry_srid, complex_id, ST_AsWKB(ST_GeomFromText(shape))::BLOB AS geometry_wkb FROM (VALUES
  ('c1', 'POLYGON((127.1230 36.1230, 127.1235 36.1230, 127.1235 36.1235, 127.1230 36.1235, 127.1230 36.1230))'),
  ('c3', 'POLYGON((127.1236 36.1230, 127.1237 36.1230, 127.1237 36.1231, 127.1236 36.1230))')) AS t(complex_id, shape);
INSERT INTO gold_industrial_complex_profile BY NAME SELECT 1 AS version_seq, '99999' AS sigungu_code, * FROM (VALUES
  ('c1', '가단지', '가상도 가상시 다동'), ('c2', '나단지', '가상도 가상시 라동, 나동'), ('c4', '라단지', '가상도 가상시'),
  ('c5', '마단지', '가상도 가상시 가로 7')) AS t(complex_id, name, address_text);
INSERT INTO silver_registered_factory BY NAME SELECT '1' AS source_snapshot_id, 1 AS source_line_number,
  TIMESTAMP '2090-01-01' AS ingested_at_utc, '라단지' AS complex_name, '9999910400' AS legal_dong_code;
INSERT INTO silver_juso_road_address BY NAME SELECT '99999' AS sigungu_code, '1' AS source_snapshot_id, * FROM (VALUES
  ('m1', '9999910100100010000', '가상로', 12, 0, false), ('m2', '9999910100100010000', '가상로', 12, 0, false),
  ('m3', '9999910100100020000', '가상로', 12, 3, true), ('m4', '9999910400100010000', '가로', 7, 0, false),
  ('m5', '9999920200100010000', '가상로', 12, 1, false), ('m6', '9999910100100020000', '', 5, 0, false))
  AS t(road_address_management_no, pnu, road_name, building_main_no, building_sub_no, underground);
";

fn nation(contract: &IndexContract) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
    for table in inputs(contract) {
        let name = table.replace('.', "_");
        create_contract_table(&connection, table_contract(table)?, &name)?;
    }
    connection.execute_batch(NATION)?;
    Ok(connection)
}

#[tokio::test]
async fn each_table_says_what_its_sources_do() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = nation(&contract)?;
    prepare(&connection, &Source::Local, &contract, &|_| true)?;
    let tables = tables(&contract, "", "7");
    // What names parcels is of the edition of the registry it names them by.
    let of_the_registry = tables.iter().filter(|table| table.edition == "7");
    let of_the_registry: Vec<_> = of_the_registry.map(|table| table.dataset).collect();
    assert_eq!(of_the_registry, [ROAD_ADDRESS]);
    let edition = given(&connection, tables, None).await?;
    for (dataset, columns, rows) in [
        // Not a code that moved, nor what is no region.
        (
            REGION,
            &["key", "name", "full_name", "lat", "lon"] as &[&str],
            &[
                "9999900000 가상시 가상도 가상시 - -",
                "9999910100 가동 가상도 가상시 가동 36.1232 127.1232",
                "9999910400 라동 가상도 가상시 라동 36.1234 127.1234",
            ] as &[&str],
        ),
        // The code it became, nothing where it became several, and the last name of its own.
        (
            REGION_MOVE,
            &["key", "now", "full_name"],
            &[
                "9999910200 9999910100 가상도 가상시 나동",
                "9999910300  가상도 가상시 다동",
                "9999920200 9999920100 ",
            ],
        ),
        // The registry knows the one 동 by its code of today and the other by the one before.
        (
            OTHER_CODE,
            &["key", "code"],
            &["9999910200 9999910100", "9999920100 9999920200"],
        ),
        // Not the boundary of what has no name.
        (
            COMPLEX_EDGE,
            &["key", "name", "x1", "y1", "x2", "y2"],
            &[
                "c1 가단지 127.123 36.123 127.123 36.1235",
                "c1 가단지 127.1235 36.123 127.1235 36.1235",
            ],
        ),
        // By the lands inside, whatever the address says; where nothing is drawn in the order of the address.
        (
            COMPLEX_REGION,
            &["key", "code", "partial", "drawn"],
            &[
                "c1 9999910100 false true",
                "c2 9999910400 false false",
                "c2 9999910100 false false",
                "c4 9999910400 false false",
                "c5 9999910400 false false",
            ],
        ),
        (
            ROAD_ADDRESS,
            &["key", "sigungu", "sub_no", "underground", "pnu", "place_id"],
            &[
                "00007가로 99999 0 false 9999910400100010000 p4",
                "00012가상로 99999 0 false 9999910100100010000 p1",
                "00012가상로 99999 3 true 9999910100100020000 p2",
            ],
        ),
    ] {
        assert_eq!(edition.rows(dataset, columns).await?, rows, "{dataset}");
    }
    Ok(())
}

/// Else one is not given again when what it says changed. The names of the 법정동 (`complexes.dongs`) put none behind
/// ([`inputs`]).
#[test]
fn each_table_is_of_those_that_change_it() -> anyhow::Result<()> {
    let contract = index_contract()?;
    for table in tables(&contract, "", "7") {
        let dataset = table.dataset;
        let Says::Rows(_, query) = &table.says else {
            bail!("{dataset} is no table")
        };
        let told = |without: &[&str]| -> anyhow::Result<String> {
            let connection = nation(&contract)?;
            for input in without {
                connection.execute_batch(&format!("DELETE FROM {};", input.replace('.', "_")))?;
            }
            let behind = |any: &[&str]| any.contains(&dataset);
            prepare(&connection, &Source::Local, &contract, &behind)?;
            let all = format!(
                "SELECT coalesce(string_agg(told::VARCHAR, ';'), '') FROM ({query}) AS told"
            );
            Ok(connection.query_row(&all, [], |row| row.get(0))?)
        };
        let whole = told(&[])?;
        let inputs = inputs(&contract)
            .into_iter()
            .filter(|input| *input != contract.complexes.dongs);
        let (of, others): (Vec<_>, Vec<_>) = inputs.partition(|input| table.of.contains(input));
        assert_eq!(told(&others)?, whole, "{dataset} is of more than it says");
        for input in of {
            let is_same = told(&[input]).is_ok_and(|told| told == whole);
            assert!(!is_same, "{dataset} is not of {input}");
        }
    }
    Ok(())
}

/// The names are new every day.
#[tokio::test]
async fn a_day_of_new_names_reads_nothing_of_the_parcels() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = nation(&contract)?;
    for table in &inputs(&contract)[2..] {
        connection.execute_batch(&format!("DROP TABLE {};", table.replace('.', "_")))?;
    }
    let behind = |any: &[&str]| any.contains(&REGION);
    prepare(&connection, &Source::Local, &contract, &behind)?;
    let mut tables = tables(&contract, "", "7");
    tables.retain(|table| table.dataset == REGION);
    let edition = given(&connection, tables, None).await?;
    assert_eq!(edition.rows(REGION, &["key"]).await?.len(), 3);
    Ok(())
}

/// The complexes' 법정동 are counted by them; a building number needs none.
#[test]
fn without_the_parcels_points_no_complex_is_placed() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = nation(&contract)?;
    connection.execute_batch("UPDATE gold_parcel_marker SET place_id = NULL;")?;
    let of = |dataset: &'static str| move |any: &[&str]| any.contains(&dataset);
    prepare(&connection, &Source::Local, &contract, &of(ROAD_ADDRESS))?;
    let roads =
        connection.query_row("SELECT count(*) FROM roads", [], |row| row.get::<_, i64>(0))?;
    assert_eq!(roads, 3);
    let connection = nation(&contract)?;
    connection.execute_batch("UPDATE gold_parcel_marker SET place_id = NULL;")?;
    let refused = prepare(&connection, &Source::Local, &contract, &of(COMPLEX_REGION));
    let refused = refused.expect_err("placed by nothing").to_string();
    assert!(refused.contains("no point is held for"), "{refused}");
    Ok(())
}
