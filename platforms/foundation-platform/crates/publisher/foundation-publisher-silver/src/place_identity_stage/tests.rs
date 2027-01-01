//! The place-identity stage places rows as the Spark resolver did.
//!
//! The case is the one the Spark job's own test held (`OnbidPlacementTest`, removed with the job):
//! the code first, then the item name's jibun, then its road address, each naming how; prose reads
//! as nothing and keeps the code path's reason. Synthetic codes under 99999 only.

use anyhow::Context;

use super::{offers, read_served_from, ParcelsRead, LOT_SQL, PLACE_SQL, TITLE_TABLE};
use crate::duckdb_parquet_stage::{DuckDbParquetStage, PYTHON_VALUES_SQL};

/// The columns of `silver.juso_road_address` the stage reads.
const OFFICIAL_COLUMNS: &str = "(pnu VARCHAR, road_address_management_no VARCHAR, road_name VARCHAR, underground BOOLEAN, \
     building_main_no INTEGER, building_sub_no INTEGER, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMPTZ, \
     row_state VARCHAR)";

fn stage() -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(PYTHON_VALUES_SQL)?;
    Ok((directory, stage))
}

/// Each text a source writes for a lot, with the PNU it names and why it is no lot.
#[test]
fn a_lot_is_read_by_one_rule_however_its_source_wrote_it() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    connection.execute_batch(LOT_SQL)?;
    let cases = [
        ("12", "9999900000100120000", ""),
        ("0012-0003", "9999900000100120003", ""),
        ("산 12-3", "9999900000200120003", ""),
        ("산12", "9999900000200120000", ""),
        (" 12 - 3 번지 ", "9999900000100120003", ""),
        ("１２-３", "9999900000100120003", ""),
        // Read, and no number a parcel can have.
        ("0", "", ""),
        ("12345", "", ""),
        ("12-12345", "", ""),
        ("", "", "no_jibun"),
        ("산 3**", "", "jibun_masked"),
        ("12-3*", "", "jibun_masked"),
        ("BL-3", "", "block_lot"),
        ("3블록 2롯트", "", "block_lot"),
        ("가-12", "", "provisional_lot"),
        ("12 3", "", "unparsed"),
        ("12-3외 2필지", "", "unparsed"),
        ("산업단지 12", "", "unparsed"),
    ];
    for (written, pnu, unread) in cases {
        let found: (String, String) = connection.query_row(
            "SELECT coalesce(lot_pnu('9999900000', lot), ''), coalesce(lot.unread, '') FROM (SELECT lot_of(?) AS lot)",
            [written],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(found, (pnu.to_owned(), unread.to_owned()), "{written:?}");
    }
    let masks: String = connection.query_row(
        "SELECT lot_of('산 3**').masked || coalesce(lot_of('12-3*').masked, ' and none')",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(masks, "3** and none");
    Ok(())
}

#[test]
fn the_code_comes_first_then_the_jibun_then_the_road_and_each_says_how() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999910100', '합성도 가상시 가나동', '존재')) t(region_cd, full_name, status);
         {reference}
         CREATE TABLE place_rows AS SELECT * FROM (VALUES
           (0, '9999910100100070000', '합성도 가상시 가나동 8'),
           (1, NULL, '합성도 가상시 가나동 8, 101호 근린생활시설'),
           (2, NULL, '합성도 가상시 가나대로 3 상가'),
           (3, NULL, '합성도 가상시 가나동 9구역9블록'),
           (4, '9999910100100090000', '합성도 가상시 가나동 9')) t(_row, pnu, address);"
    ))?;
    offers(&stage)?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_parcels AS SELECT * FROM (VALUES ('9999910100100070000'), ('9999910100100080000')) t(pnu);
         CREATE TABLE place_titles AS SELECT * FROM (VALUES ('9999910100100070000', '합성도 가상시 가나대로 3', true)) t(pnu, road_address_raw, served);
         CREATE TABLE place_official (pnu VARCHAR, served BOOLEAN, road_name VARCHAR, road_main_no INTEGER, road_sub_no INTEGER, ended BOOLEAN);
         {PLACE_SQL}"
    ))?;
    let mut query = connection.prepare(
        "SELECT _row, coalesce(pnu, '-'), coalesce(pnu_basis, '-'), coalesce(pnu_unresolved_reason, '-') \
         FROM place_result ORDER BY _row",
    )?;
    let found = query
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let expected = [
        (0, "9999910100100070000", "legal_dong_code", "-"),
        (1, "9999910100100080000", "jibun_address", "-"),
        (2, "9999910100100070000", "road_address", "-"),
        (3, "-", "-", "no_source_code"),
        (4, "-", "-", "parcel_absent"),
    ]
    .map(|(row, pnu, basis, reason)| (row, pnu.to_owned(), basis.to_owned(), reason.to_owned()));
    assert_eq!(found, expected);
    Ok(())
}

/// A 행정동 on one 법정동 reads as it, under its old code too; one on two, or one whose name is a 법정동's own, does not.
#[test]
fn an_administrative_dong_reads_as_the_one_legal_dong_it_stands_on() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes AS SELECT * FROM (VALUES
           ('pair', '9999810100', '9999910100', 'dong', '2099-01-01', 'derived:x'))
           t(kind, old_code, new_code, level, effective_date, source);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999910100', '합성도 가상시 첫구 가나동', '존재'),
           ('9999910200', '합성도 가상시 첫구 다라동', '존재'), ('9999910300', '합성도 가상시 첫구 마바동', '존재'))
           t(region_cd, full_name, status);
         {reference}
         CREATE TABLE linkage AS SELECT dong || code || day AS row_key, '{{\"시도명\":\"합성도\",\"시군구명\":\"가상시 첫구\",\"행정동명\":\"' || dong || '\"}}' AS provider_fields_json,
           code AS legal_dong_code, TIMESTAMPTZ '2099-01-01' AS ingested_at_utc, NULL::VARCHAR AS row_state
         FROM (VALUES ('가나1동', '9999810100', '1'), ('가나1동', '9999910100', '2'), ('다라1동', '9999910200', '1'),
           ('다라1동', '9999910300', '1'), ('마바동', '9999910200', '1')) t(dong, code, day);
         CREATE TABLE place_rows AS SELECT row_number() OVER () AS _row, NULL::VARCHAR AS pnu, address FROM (VALUES
           ('합성도 가상시 첫구 가나1동 7'), ('합성도 가상시 가나1동 7-1번지'), ('합성도 가상시 첫구 다라1동 7'),
           ('합성도 가상시 첫구 마바동 7')) t(address);"
    ))?;
    super::add_administrative_dongs(connection, "linkage")?;
    offers(&stage)?;
    let mut query =
        connection.prepare("SELECT coalesce(jibun_pnu, reason) FROM place_offers ORDER BY _row")?;
    let found = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        found,
        [
            "9999910100100070000",
            "9999910100100070001",
            "no_legal_dong",
            "9999910300100070000"
        ]
    );
    Ok(())
}

/// Two 리 of one 읍 that share their hangul are told apart by the 한자 alone; without it neither is chosen.
#[test]
fn the_hanja_tells_two_places_of_one_name_apart() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes AS SELECT * FROM (VALUES
           ('pair', '9999931001', '9999930001', 'ri', '2099-01-01', 'derived:x'))
           t(kind, old_code, new_code, level, effective_date, source);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999930001', '합성도 가상시 첫읍 마바리(佳那)', '존재'),
           ('9999930002', '합성도 가상시 첫읍 마바리(加那)', '존재'), ('9999930003', '합성도 가상시 첫읍 사아리', '존재'),
           ('9999931001', '합성도 가상시 첫면 마바리(佳那)', '폐지')) t(region_cd, full_name, status);
         {reference}
         CREATE TABLE place_rows AS SELECT row_number() OVER () AS _row, NULL::VARCHAR AS pnu, address FROM (VALUES
           ('합성도 가상시 첫읍 마바리(佳那) 7'), ('합성도 가상시 첫읍 마바리 (加那) 7-1번지 외 2필지'),
           ('합성도 가상시 첫읍 마바리 7'), ('합성도 가상시 첫읍 사아리 (佳那) 7'),
           ('합성도 가상시 첫면 마바리 (佳那) 산7')) t(address);"
    ))?;
    offers(&stage)?;
    let mut query =
        connection.prepare("SELECT coalesce(jibun_pnu, reason) FROM place_offers ORDER BY _row")?;
    let found = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        found,
        [
            "9999930001100070000",
            "9999930002100070001",
            "no_legal_dong",
            "9999930003100070000",
            "9999930001200070000",
        ]
    );
    Ok(())
}

/// A number the source spaced otherwise is the same number: read short ('63' of '63 -10') it names a neighbour's lot.
#[test]
fn a_number_is_read_whole_however_the_source_spaced_it() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999910100', '합성도 가상시 첫구 가나동', '존재'),
           ('9999920100', '합성도 합성시 가나동', '존재')) t(region_cd, full_name, status);
         {reference}
         CREATE TABLE place_rows AS SELECT row_number() OVER () AS _row, NULL::VARCHAR AS pnu, address FROM (VALUES
           ('합성도 가상시 첫구 가나동 63 -10'), ('합성도 가상시 첫구 가나동 63 - 10번지 외 1필지'),
           ('합성도 가상시 첫구 가나동번지 63-10번지'), ('합성도 가상시 첫구 가나동 -63번지'),
           ('합성도 가상시 첫구 가나동(佳那) 63-10'), ('합성도 가상시 첫구 가나동 63- 10(다라빌딩)'),
           ('합성도 가상시 첫구 가나동 63－10외 2필지'), ('합성도 가상시 첫구 가나동 산63 -10'),
           ('합성도 가상시 첫구 가나동 63 -10층'), ('합성도 가상시 첫구 다라로12번길 7 -5층'),
           ('합성도 가상시 첫구 다라로12번길 7 -5(가나동)'),
           ('합성도 가상시 첫구다라로12번길 7'), ('합성도 합성시 첫구다라로 7')) t(address);"
    ))?;
    offers(&stage)?;
    let mut query = connection.prepare(
        "SELECT coalesce(substr(jibun_pnu, 11), concat_ws(' ', road_sigungu, road_name, road_main_no, road_sub_no)) \
         FROM place_offers ORDER BY _row",
    )?;
    let found = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        found,
        [
            "100630010",
            "100630010",
            "100630010",
            "100630000",
            "100630010",
            "100630010",
            "100630010",
            "200630010",
            // A floor is not a part of the number before it.
            "100630000",
            "가상시 첫구 다라로12번길 7 0",
            "가상시 첫구 다라로12번길 7 5",
            "가상시 첫구 다라로12번길 7 0",
            // 합성시 has no 첫구: the word is the road's own name.
            "합성시 첫구다라로 7 0",
        ]
    );
    Ok(())
}

/// Places `rows` (a lot, a road address) by `cells`, where 마바로 is a road and the 법정동 2.
///
/// Each row as its 법정동 and lot, how it was placed or why not, and how many parcels it could be.
fn placed_where_a_road_and_a_dong_share_a_name(
    rows: &str,
    cells: &[&str],
) -> anyhow::Result<Vec<String>> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999900000', '합성도 가상시 첫구', '존재'),
           ('9999910100', '합성도 가상시 첫구 가나동', '존재'), ('9999910200', '합성도 가상시 첫구 마바로', '존재'),
           ('9999910300', '합성도 가상시 첫구 사아로1가', '존재'), ('9999920100', '합성도 합성시 가나동', '존재'))
           t(region_cd, full_name, status);
         {reference}
         CREATE TABLE input AS SELECT row_number() OVER () AS _row, lot, road FROM (VALUES {rows}) t(lot, road);"
    ))?;
    let cells: Vec<String> = cells.iter().map(|cell| (*cell).to_owned()).collect();
    super::offer_addresses(&stage, "input", None, &cells)?;
    connection.execute_batch(&format!(
        "-- No edition holds a lot 11 or 13. The titles know the buildings 3, 7, 9 (two lots), 12 and 13, the
         -- official base 10, on a lot no edition holds, and 14.
         CREATE TABLE place_parcels AS SELECT pnu FROM place_asked WHERE substr(pnu, 12, 4) NOT IN ('0011', '0013');
         CREATE TABLE place_titles AS SELECT * FROM (VALUES
           ('9999910100100010000', '합성도 가상시 첫구 마바로 7', true), ('9999910100100020000', '합성도 가상시 첫구 마바로 9', true),
           ('9999910100100030000', '합성도 가상시 첫구 마바로 9', true), ('9999910100100030000', '합성도 가상시 첫구 다라로 3', true),
           ('9999910200100120000', '합성도 가상시 첫구 마바로 12', true), ('9999910100100050000', '합성도 가상시 첫구 마바로 13', true))
           t(pnu, road_address_raw, served);
         CREATE TABLE place_official AS SELECT pnu, served, '마바로' AS road_name, main_no AS road_main_no, 0 AS road_sub_no,
           false AS ended FROM (VALUES ('9999910100100040000', false, 10), ('9999910100100060000', true, 14)) t(pnu, served, main_no);
         {PLACE_SQL}"
    ))?;
    let mut query = connection.prepare(
        "SELECT concat_ws(' ', substr(pnu, 8, 1) || '-' || CAST(substr(pnu, 12, 4) AS INTEGER), coalesce(pnu_basis, reason), candidate_count) \
         FROM place_address_result ORDER BY _row",
    )?;
    let found = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(found)
}

#[test]
fn words_that_are_a_road_address_and_a_lot_alike_place_where_one_parcel_is_meant(
) -> anyhow::Result<()> {
    let found = placed_where_a_road_and_a_dong_share_a_name(
        "(NULL, '합성도 가상시 첫구 마바로 7'), (NULL, '합성도 가상시 첫구 마바로 14'),
         (NULL, '합성도 가상시 첫구 마바로 7 (가나동)'), (NULL, '합성도 가상시 첫구 마바로 7, 2층 (마바로, 합성빌딩)'),
         (NULL, '합성도 가상시 첫구 마바로 8 (가나동)'), (NULL, '합성도 가상시 첫구 마바로 8'),
         (NULL, '합성도 가상시 첫구 마바로 13'), (NULL, '합성도 가상시 첫구 마바로 12'),
         (NULL, '합성도 가상시 첫구 마바로 9'), (NULL, '합성도 가상시 첫구 마바로 10'), (NULL, '합성도 가상시 첫구 마바로 11'),
         (NULL, '합성도 가상시 첫구 마바로 7번지'), (NULL, '합성도 가상시 첫구 사아로1가 7'),
         (NULL, '합성도 합성시 마바로 8'), (NULL, '합성도 가상시 첫구 7')",
        &["road"],
    )?;
    assert_eq!(
        found,
        [
            // A building and a lot, each a parcel of its own.
            "road_ambiguous 2",
            "road_ambiguous 2",
            // The 법정동 in parentheses says it is a road address, found or not.
            "1-1 road_address 1",
            "1-1 road_address 1",
            "road_not_found 0",
            // Only one of the two is a parcel, or both are the same one.
            "2-8 jibun_address 1",
            "1-5 road_address 1",
            "2-12 road_address 1",
            // A building there is, of no one parcel, is not left for the lot.
            "road_ambiguous 2",
            "road_not_found 0",
            "parcel_absent 0",
            // No road address is written so.
            "2-7 jibun_address 1",
            "3-7 jibun_address 1",
            // The road of that name in another 시.
            "road_not_found 0",
            "unparsed",
        ]
    );
    Ok(())
}

#[test]
fn a_column_of_lots_and_one_of_road_addresses_say_which_their_words_are() -> anyhow::Result<()> {
    let found = placed_where_a_road_and_a_dong_share_a_name(
        "('합성도 가상시 첫구 마바로 7', '합성도 가상시 첫구 다라로 3'), ('합성도 가상시 첫구 마바로 7', NULL),
         ('합성도 가상시 첫구 마바로 11', '합성도 가상시 첫구 다라로 3'), ('합성도 가상시 첫구 마바로 7 (가나동)', NULL),
         (NULL, '합성도 가상시 첫구 마바로 7'), (NULL, '합성도 가상시 첫구 마바로 8')",
        &["lot", "road"],
    )?;
    assert_eq!(
        found,
        [
            "2-7 jibun_address 1",
            "2-7 jibun_address 1",
            // A lot no edition holds leaves the row to its road address.
            "1-3 road_address 1",
            // The words say more than their column.
            "1-1 road_address 1",
            "1-1 road_address 1",
            "road_not_found 0",
        ]
    );
    Ok(())
}

#[test]
fn a_superseded_code_is_carried_and_a_split_or_withdrawn_pair_is_not() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes AS SELECT * FROM (VALUES
           ('pair', '9999910100', '9999920100', 'eupmyeondong', '2099-01-01', 'derived:x'),
           ('pair', '9999920100', '9999921100', 'eupmyeondong', '2099-02-01', 'derived:x'),
           ('pair', '9999930100', '9999940100', 'eupmyeondong', '2099-01-01', 'derived:x'),
           ('pair', '9999930100', '9999950100', 'eupmyeondong', '2099-01-01', 'derived:x'),
           ('pair', '9999960100', '9999970100', 'eupmyeondong', '2099-01-01', 'derived:x'),
           ('supersession', '9999960100', '9999970100', 'eupmyeondong', '2099-01-02', 'official:parcel-history'),
           ('pair', '9999980100', '9999990100', 'eupmyeondong', '2099-01-01', 'steward:someone'),
           ('supersession', '9999980100', '9999990100', 'eupmyeondong', '2099-01-02', 'official:parcel-history'))
           t(kind, old_code, new_code, level, effective_date, source);
         CREATE TABLE place_dong_names (region_cd VARCHAR, full_name VARCHAR, status VARCHAR);
         {reference}"
    ))?;
    let mut remap =
        connection.prepare("SELECT old_code, current_code FROM place_remap ORDER BY 1")?;
    let found = remap
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        found,
        [
            ("9999910100", "9999921100"),
            ("9999920100", "9999921100"),
            ("9999980100", "9999990100"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
    );
    let ambiguous: String = connection.query_row(
        "SELECT string_agg(code, ',' ORDER BY code) FROM place_ambiguous",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(ambiguous, "9999930100");
    Ok(())
}

/// A 법정동's whole name finds the code its lots are numbered under, however a source spaces it, and the code it is
/// carried to.
#[test]
fn a_whole_name_finds_its_code_however_it_is_spaced() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes AS SELECT * FROM (VALUES
           ('pair', '9999910300', '9999920300', 'eupmyeondong', '2099-01-01', 'derived:x'),
           ('pair', '9999910400', '9999940100', 'eupmyeondong', '2099-01-01', 'derived:x'),
           ('pair', '9999910400', '9999950100', 'eupmyeondong', '2099-01-01', 'derived:x'))
           t(kind, old_code, new_code, level, effective_date, source);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9999900000', '합성도 가상시', '존재'),
           ('9999910100', '합성도 가상시 첫동', '존재'), ('9999910200', '합성도 가상시 첫동', '폐지'),
           ('9999910300', '합성도 가상시 옮긴동', '폐지'), ('9999910400', '합성도 가상시 나뉜동', '폐지'),
           ('9999910500', '합성도 가상시 같은동', '존재'), ('9999910600', '합성도 가상시 같은동', '존재'),
           ('9999925300', '합성도 가상시 가상읍', '존재'),
           ('9999925331', '합성도 가상시 가상읍 가리(坪沙)', '존재'), ('9999925332', '합성도 가상시 가상읍 가리(平沙)', '존재'))
           t(region_cd, full_name, status);
         {reference}"
    ))?;
    for (written, codes) in [
        ("합성도 가상시 첫동", "9999910100 9999910100"),
        (
            "  합성도\t가상시\u{a0}첫동\u{3000}",
            "9999910100 9999910100",
        ),
        ("합성도 가상시 옮긴동", "9999910300 9999920300"),
        ("합성도 가상시 나뉜동", "9999910400 none"),
        ("합성도 가상시 가상읍 가리 (坪沙)", "9999925331 9999925331"),
        (
            "합성도 가상시 가상읍 가리 \u{3000}（ 平沙 ）",
            "9999925332 9999925332",
        ),
        // Two codes in force, a name without its 한자, a 읍 that holds 리, a 시, and no name.
        ("합성도 가상시 같은동", ""),
        ("합성도 가상시 가상읍 가리", ""),
        ("합성도 가상시 가상읍", ""),
        ("합성도 가상시", ""),
        ("", ""),
    ] {
        let found: String = connection.query_row(
            "SELECT coalesce(string_agg(code || ' ' || coalesce(current_code, 'none')), '') \
             FROM place_whole_names WHERE name = place_whole_name(?)",
            [written],
            |row| row.get(0),
        )?;
        assert_eq!(found, codes, "{written:?}");
    }
    Ok(())
}

/// The titles as a snapshot from before `row_state` holds them.
///
/// A read pinned by snapshot id has that snapshot's schema. On 2026-11-19 the first production
/// load refused them ("Referenced column `row_state` not found"): the contract's current-row query
/// names the column.
#[test]
fn titles_pinned_before_a_column_the_contract_gained_are_read_with_it_null() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999910100', '합성도 가상시 가나동', '존재')) t(region_cd, full_name, status);
         {reference}
         CREATE TABLE place_rows AS SELECT * FROM (VALUES (0, NULL, '합성도 가상시 가나대로 3 상가')) t(_row, pnu, address);"
    ))?;
    offers(&stage)?;
    // Two versions of one building: the newer one is current. No `row_state` column.
    connection.execute_batch(
        "CREATE TABLE old_parcels AS SELECT * FROM (VALUES ('9999910100100070000', 'e1', NULL::TIMESTAMPTZ)) \
           t(pnu, source_snapshot_id, valid_to_utc);
         CREATE TABLE old_titles AS SELECT * FROM (VALUES
           ('k1', '9999910100100060000', '합성도 가상시 가나대로 3', TIMESTAMPTZ '2026-01-01 00:00:00+00', TIMESTAMPTZ '2026-01-01 00:00:00+00'),
           ('k1', '9999910100100070000', '합성도 가상시 가나대로 3', TIMESTAMPTZ '2026-02-01 00:00:00+00', TIMESTAMPTZ '2026-02-01 00:00:00+00'))
           t(mgm_bldrgst_pk, pnu, road_address_raw, valid_from_utc, ingested_at_utc);",
    )?;
    let contract =
        lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(TITLE_TABLE.as_str())
            .context("the titles have a contract")?;
    let rule = contract
        .current_rows_sql_template()
        .context("the titles keep versions per key")?;
    assert!(
        rule.contains("row_state"),
        "the rule names the column the old snapshot lacks: {rule}"
    );
    let unwrapped = rule
        .replace("{columns}", "pnu")
        .replace("{source}", "old_titles")
        .replace("{filter}", "TRUE");
    let Err(refused) = connection.execute_batch(&unwrapped) else {
        anyhow::bail!("the bare rule read a schema without row_state");
    };
    assert!(refused.to_string().contains("row_state"), "{refused}");

    connection.execute_batch(&format!("CREATE TABLE no_official {OFFICIAL_COLUMNS};"))?;
    let read_titles = || {
        read_served_from(
            &stage,
            "old_parcels",
            "old_titles",
            "no_official",
            "e1",
            contract,
        )
    };
    let read = read_titles()?;
    assert_eq!(read, ParcelsRead { asked: 0, held: 0 });
    let titles: Vec<String> = connection
        .prepare("SELECT pnu FROM place_titles ORDER BY pnu")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        titles,
        ["9999910100100070000"],
        "the building's current title, once"
    );

    // A source that holds every column is read as it is.
    connection.execute_batch("ALTER TABLE old_titles ADD COLUMN row_state VARCHAR; UPDATE old_titles SET row_state = 'removed' WHERE pnu = '9999910100100070000';")?;
    read_titles()?;
    let left: i64 =
        connection.query_row("SELECT count(*) FROM place_titles", [], |row| row.get(0))?;
    assert_eq!(
        left, 0,
        "a building whose newest title is a removal marker has no current title"
    );
    Ok(())
}

/// A 시군구 that became two, whose addresses still say the old name, and a register that still holds the
/// old codes: the case that left 35,252 factories without a lot.
///
/// The road is read by the 법정동 its 시군구 holds, never by the 시군구's name alone, and the official base
/// answers only where the register names no lot, one that is off the map, or several with the official one
/// among them.
#[test]
fn an_old_region_s_road_address_is_read_as_today_s_and_two_answers_place_nothing(
) -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes AS SELECT * FROM (VALUES
           ('pair', '9999910100', '9999920100', 'eupmyeondong', '2099-01-01', 'steward:someone'),
           ('pair', '9999910200', '9999930200', 'eupmyeondong', '2099-01-01', 'steward:someone'))
           t(kind, old_code, new_code, level, effective_date, source);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'),
           ('9999910100', '합성도 옛구 가나동', '폐지'), ('9999910200', '합성도 옛구 다라동', '폐지'),
           ('9999920100', '합성도 첫구 가나동', '존재'), ('9999930200', '합성도 둘구 다라동', '존재'),
           ('9800000000', '가상특별자치시', '존재'), ('9800010100', '가상특별자치시 마바동', '존재'))
           t(region_cd, full_name, status);
         {reference}
         CREATE TABLE place_rows AS SELECT row_number() OVER () AS _row, NULL::VARCHAR AS pnu, address FROM (VALUES
           ('합성도 옛구 가나로 1'), ('합성도 첫구 가나로 1'), ('합성도 둘구 가나로 1'), ('합성도 옛구 가나로 2'),
           ('합성도 옛구 가나로 3'), ('합성도 옛구 가나로 4'), ('합성도 옛구 가나로 5'), ('합성도 옛구 가나로 6'),
           ('합성도 옛구 가나로 12번길 7'), ('합성도 옛구 남외1길 8 (가나동)'), ('가상특별자치시 사아로 9'),
           ('합성도 가나로 1'), ('합성도 옛구 가나로 7'), ('합성도 옛구 가나로 8'),
           ('합성도 옛구 가나로 31'), ('합성도 옛구 가나로 32'), ('합성도 옛구 가나로 33'), ('합성도 옛구 가나로 34')) t(address);"
    ))?;
    offers(&stage)?;
    connection.execute_batch(&format!(
        "CREATE TABLE lots AS SELECT code || '1' || lpad(lot::VARCHAR, 4, '0') || '0000' AS pnu, road, lot NOT IN (14, 15) AS served FROM (VALUES
           ('9999910100', 1, '합성도 첫구 가나로 1'), ('9999910100', 2, '합성도 첫구 가나로 2'),
           ('9999930200', 2, '합성도 둘구 가나로 2'), ('9999910100', 4, '합성도 첫구 가나로 4'),
           ('9999920100', 5, '합성도 첫구 가나로 4'), ('9999910100', 6, '합성도 첫구 가나로 5'),
           ('9999910100', 7, '합성도 첫구 가나로 5'), ('9999910100', 12, '합성도 첫구 가나로12번길 7'),
           ('9999910100', 13, '합성도 첫구 남외1길 8'), ('9800010100', 9, '가상특별자치시 사아로 9 (마바동)'),
           ('9999910100', 14, '합성도 첫구 가나로 7'), ('9999910100', 15, '합성도 첫구 가나로 8'))
           t(code, lot, road);
         CREATE TABLE place_titles AS SELECT pnu, road AS road_address_raw, served FROM lots;
         CREATE TABLE place_parcels (pnu VARCHAR);
         CREATE TABLE place_official AS SELECT code || '1' || lpad(lot::VARCHAR, 4, '0') || '0000' AS pnu, served,
           '가나로' AS road_name, main_no AS road_main_no, 0 AS road_sub_no, ended FROM (VALUES
           ('9999920100', 20, true, 1, false), ('9999920100', 3, true, 3, false), ('9999920100', 4, true, 4, false),
           ('9999920100', 21, true, 5, false), ('9999920100', 22, false, 6, false),
           ('9999920100', 23, true, 7, false), ('9999920100', 24, false, 8, false),
           -- 31 ended; 32 was given to another building since; 33 and 34 ended twice, of 34 one lot is held.
           ('9999910100', 41, true, 31, true), ('9999920100', 41, true, 31, true),
           ('9999920100', 42, true, 32, true), ('9999920100', 43, true, 32, false),
           ('9999920100', 44, true, 33, true), ('9999920100', 45, true, 33, true),
           ('9999920100', 46, true, 34, true), ('9999920100', 47, false, 34, true)) t(code, lot, served, main_no, ended);
         {PLACE_SQL}"
    ))?;
    let mut query = connection.prepare(
        "SELECT concat_ws('|', address, coalesce(left(a.pnu, 10) || ' ' || CAST(substr(a.pnu, 12, 4) AS INTEGER), '-'), \
                coalesce(a.pnu_basis, reason), candidate_count, \
                CAST(substr(a.register_pnu, 12, 4) AS INTEGER)) \
         FROM place_rows r JOIN place_address_result a USING (_row) ORDER BY _row",
    )?;
    let found = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        found,
        [
            "합성도 옛구 가나로 1|9999910100 1|road_address|1",
            "합성도 첫구 가나로 1|9999910100 1|road_address|1",
            "합성도 둘구 가나로 1|-|road_not_found|0",
            "합성도 옛구 가나로 2|-|road_ambiguous|2",
            "합성도 옛구 가나로 3|9999920100 3|road_address_official|1",
            "합성도 옛구 가나로 4|9999920100 4|road_address_representative|2",
            "합성도 옛구 가나로 5|-|road_ambiguous|2",
            "합성도 옛구 가나로 6|-|road_not_found|0",
            "합성도 옛구 가나로 12번길 7|9999910100 12|road_address|1",
            "합성도 옛구 남외1길 8 (가나동)|9999910100 13|road_address|1",
            "가상특별자치시 사아로 9|9800010100 9|road_address|1",
            "합성도 가나로 1|-|unparsed",
            // A lot of the register's that no edition holds any more: the official one, when an edition holds it.
            "합성도 옛구 가나로 7|9999920100 23|road_address_official|1|14",
            "합성도 옛구 가나로 8|9999910100 15|road_address|1",
            "합성도 옛구 가나로 31|9999910100 41|road_address_official|1",
            "합성도 옛구 가나로 32|9999920100 43|road_address_official|1",
            "합성도 옛구 가나로 33|-|road_not_found|0",
            "합성도 옛구 가나로 34|-|road_not_found|0",
        ]
    );
    Ok(())
}

/// A register that still holds a superseded code, over an edition of the code in force: the lot is the
/// edition's, whichever of the two sources names it, and an official lot no edition holds is marked.
#[test]
fn a_lot_under_a_superseded_code_is_the_served_edition_s_lot() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    let reference = super::reference_sql()?;
    connection.execute_batch(&format!(
        "CREATE TABLE place_code_changes AS SELECT * FROM (VALUES
           ('pair', '9999910100', '9999920100', 'eupmyeondong', '2099-01-01', 'steward:someone'))
           t(kind, old_code, new_code, level, effective_date, source);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999910100', '합성도 옛구 가나동', '폐지'),
           ('9999920100', '합성도 첫구 가나동', '존재')) t(region_cd, full_name, status);
         {reference}
         CREATE TABLE place_rows AS SELECT * FROM (VALUES (0, NULL, '합성도 옛구 가나로 1')) t(_row, pnu, address);"
    ))?;
    offers(&stage)?;
    connection.execute_batch(&format!(
        "CREATE TABLE parcels AS SELECT * FROM (VALUES ('9999920100100010000', 'e1', NULL::TIMESTAMPTZ)) \
           t(pnu, source_snapshot_id, valid_to_utc);
         CREATE TABLE titles AS SELECT * FROM (VALUES
           ('k1', '9999910100100010000', '합성도 첫구 가나로 1', TIMESTAMPTZ '2026-01-01 00:00:00+00', TIMESTAMPTZ '2026-01-01 00:00:00+00'))
           t(mgm_bldrgst_pk, pnu, road_address_raw, valid_from_utc, ingested_at_utc);
         CREATE TABLE official {OFFICIAL_COLUMNS};
         INSERT INTO official VALUES
           ('9999910100100010000', 'b1', '가나로', false, 1, 0, 's1', TIMESTAMPTZ '2026-01-01 00:00:00+00', NULL),
           ('9999920100100020000', 'b2', '가나로', false, 2, 0, 's1', TIMESTAMPTZ '2026-01-01 00:00:00+00', NULL),
           ('9999920100100010000', 'b3', '가나로', true, 1, 0, 's1', TIMESTAMPTZ '2026-01-01 00:00:00+00', NULL),
           ('9999920100100010000', 'b4', '다라로', false, 1, 0, 's1', TIMESTAMPTZ '2026-01-01 00:00:00+00', NULL),
           ('9999910100100010000', 'b5', '가나로', false, 3, 0, 's1', TIMESTAMPTZ '2026-01-01 00:00:00+00', NULL),
           ('9999910100100010000', 'b5', '가나로', false, 3, 0, 's2', TIMESTAMPTZ '2026-02-01 00:00:00+00', 'removed');"
    ))?;
    let contract =
        lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(TITLE_TABLE.as_str())
            .context("the titles have a contract")?;
    read_served_from(&stage, "parcels", "titles", "official", "e1", contract)?;
    let found: Vec<String> = connection
        .prepare(
            "SELECT 'title ' || pnu FROM place_titles \
             UNION ALL SELECT concat_ws(' ', road_main_no, pnu, served, CASE WHEN ended THEN 'ended' END) FROM place_official ORDER BY 1 DESC",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        found,
        [
            "title 9999920100100010000",
            "3 9999920100100010000 true ended",
            "2 9999920100100020000 false",
            "1 9999920100100010000 true",
        ]
    );
    Ok(())
}
