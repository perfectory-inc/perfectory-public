//! Each source's names: a complex and the words said for it, every 법정동 level with its centre (a 리 takes its
//! 읍면동's, a 시도 and a 시군구 that of the 읍면동 nearest its middle) and its former names, where the map goes for a
//! complex without a boundary, one row a company at a place, or as its register writes it where no place holds its
//! number, a road once in its 시군구, the 초성, and content that is the same whatever the build stamps.

use duckdb::Connection;

use super::{empty_inputs, fill, folder, STAMP};
use crate::{input_source::Source, place_door::test_places, whole_table_stage::content_for_test};

const FOLDER: &str = "national/search-names";

/// A square in EPSG:4326 around a point in the reserved synthetic coordinates
/// (tools/semgrep/rules/public-repository-safety.yml), so its centre is that point.
fn square(lon: f64, lat: f64) -> String {
    format!(
        "ST_AsWKB(ST_GeomFromText('POLYGON(({a} {b}, {c} {b}, {c} {d}, {a} {d}, {a} {b}))')) AS geometry_wkb, \
         4326 AS geometry_srid, 1 AS version_seq",
        a = lon - 0.0001,
        b = lat - 0.0001,
        c = lon + 0.0001,
        d = lat + 0.0001
    )
}

/// Made-up rows of every input, on a connection with the spatial extension, as the release loads it by path. `dongs`
/// and `moves` are more rows of the two code tables.
fn loaded(dongs: &str, moves: &str) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
    empty_inputs(&connection, folder(FOLDER)?)?;
    connection.execute_batch(&test_places(&[(
        "P-1",
        "99999101",
        &["9999910100100010000", "9999910200100010000"],
    )]))?;
    let rows = [
        (
            "gold.industrial_complex_profile",
            "SELECT *, '99' AS sido_code, '99999' AS sigungu_code, 1 AS version_seq \
             FROM (VALUES ('c1', '가상국가산업단지', 127.1232, 36.1232), ('c2', '나상농공단지', NULL, NULL), \
               ('c3', '', NULL, NULL)) t(complex_id, name, lon, lat)"
                .to_owned(),
        ),
        (
            "gold.administrative_boundary",
            format!(
                "SELECT 'u1' AS administrative_unit_id, 'legal_dong' AS scope_kind, \
                 '9999910100' AS canonical_code, {}",
                square(127.1238, 36.1238)
            ),
        ),
        (
            "silver.legal_dong_code",
            format!(
                "SELECT *, DATE '2099-01-01' AS snapshot_date, 'r' AS source_record_id, \
                   TIMESTAMP '2099-01-01' AS ingested_at_utc \
                 FROM (VALUES ('9900000000', '가상도', '존재', '가상도'), \
                   ('9999900000', '가상도 하나시', '존재', '하나시'), \
                   ('9999910100', '가상도 하나시 둘동', '존재', '둘동'), \
                   ('9999910121', '가상도 하나시 둘동 셋리', '존재', NULL), \
                   ('9999910200', '가상도 하나시 옛동', '폐지', '옛동'){dongs}) \
                 t(region_cd, full_name, status, lowest_name)"
            ),
        ),
        (
            "silver.legal_dong_code_current",
            format!(
                "SELECT *, 'current' AS status, 0 AS hops FROM (VALUES ('9999910200', '9999910100'), \
                   ('9999910100', '9999910100'), ('9999900000', '9999900000'){moves}) t(code, current_code)"
            ),
        ),
        (
            "silver.registered_factory",
            "SELECT *, 's' AS source_snapshot_id, 'r' AS source_record_id, \
               row_number() OVER () AS source_line_number, TIMESTAMP '2099-01-01' AS ingested_at_utc \
             FROM (VALUES ('가상공업', '가상국가산업단지', '나사', '가상도 하나시 둘동 1', '9999910100100010000'), \
               ('가상공업 ', NULL, '너트', '가상도 하나시 옛동 1', '9999910200100010000'), \
               ('LG', NULL, NULL, '가상도 하나시 둘동 1', '9999910100100010000'), \
               (' ', NULL, NULL, '가상도 하나시 둘동 1', '9999910100100010000'), \
               ('바사공업', NULL, '나사', '가상도 하나시 둘동 97', '9999910100100970000'), \
               ('다라공업', '가상국가산업단지', '나사', '가상도 하나시 둘동 99', NULL), \
               ('다라공업', '가상국가산업단지', '너트', '가상도 하나시 둘동 99', NULL), \
               ('마바공업', '나상농공단지', NULL, NULL, NULL), ('사아', NULL, NULL, NULL, NULL), \
               (NULL, NULL, NULL, '가상도 하나시 둘동 98', NULL)) \
               t(company_name, complex_name, products, factory_address_raw, pnu)"
                .to_owned(),
        ),
        (
            "silver.juso_road_address",
            "SELECT pnu, road_name, '99999' AS sigungu_code, 'b' || number AS road_address_management_no, \
               number AS building_main_no, 0 AS building_sub_no, false AS underground, \
               's' AS source_snapshot_id, TIMESTAMP '2099-01-01' AS ingested_at_utc \
             FROM (VALUES ('9999910100100010000', '가나대로', 12), ('9999910100100020000', '가나대로', 13), \
               ('9999910100100020000', '', 14)) t(pnu, road_name, number)"
                .to_owned(),
        ),
    ];
    for (table, rows) in rows {
        fill(&connection, table, &rows)?;
    }
    Ok(connection)
}

fn build(connection: &Connection, snapshots: &str, stamp: &str) -> anyhow::Result<u64> {
    folder(FOLDER)?.build_from(connection, &Source::Local, snapshots, stamp)
}

/// `columns` of the rows `filter` keeps, as one text a row in the order of their ids.
fn rows(connection: &Connection, columns: &str, filter: &str) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare(&format!(
            "SELECT concat_ws(' | ', {columns}) FROM built WHERE {filter} ORDER BY name_id"
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

#[test]
fn every_source_gives_its_names() -> anyhow::Result<()> {
    let connection = loaded("", "")?;
    assert_eq!(build(&connection, "1/2/3/4/5/6/7/8/9", STAMP)?, 13);
    assert_eq!(
        rows(
            &connection,
            "name_id, display_name, aliases_json, chosung, coalesce(place_id, complex_id, legal_dong_code, '-'), \
             lon, lat, register_json",
            "TRUE"
        )?,
        [
            "complex:c1 | 가상국가산업단지 | [\"가상공단\",\"가상산단\"] | ㄱㅅㄱㄱㅅㅇㄷㅈ | c1 | 127.1232 | 36.1232",
            // A 농공단지 is said by its own name.
            "complex:c2 | 나상농공단지 | [] | ㄴㅅㄴㄱㄷㅈ | c2",
            // No place was found for these: what the register says and nothing else.
            "factory::다라공업:가상도 하나시 둘동 99:가상국가산업단지 | 다라공업 · 가상도 하나시 둘동 99 | [] | ㄷㄹㄱㅇ | - | \
             {\"address\":\"가상도 하나시 둘동 99\",\"complex_name\":\"가상국가산업단지\",\"products\":\"나사, 너트\"}",
            "factory::마바공업::나상농공단지 | 마바공업 · 나상농공단지 | [] | ㅁㅂㄱㅇ | - | \
             {\"address\":null,\"complex_name\":\"나상농공단지\",\"products\":null}",
            // Its number is no place's.
            "factory::바사공업:가상도 하나시 둘동 97: | 바사공업 · 가상도 하나시 둘동 97 | [] | ㅂㅅㄱㅇ | - | \
             {\"address\":\"가상도 하나시 둘동 97\",\"complex_name\":null,\"products\":\"나사\"}",
            "factory::사아:: | 사아 | [] | ㅅㅇ | - | {\"address\":null,\"complex_name\":null,\"products\":null}",
            "factory:P-1:LG | LG | [] |  | P-1",
            // One company, also where the register wrote the number the place had before.
            "factory:P-1:가상공업 | 가상공업 · 가상국가산업단지 | [] | ㄱㅅㄱㅇ | P-1",
            "region:9900000000 | 가상도 | [] | ㄱㅅㄷ | 9900000000 | 127.1238 | 36.1238",
            "region:9999900000 | 가상도 하나시 | [] | ㅎㄴㅅ | 9999900000 | 127.1238 | 36.1238",
            // Found by the name of a code that moved into it, not by its own.
            "region:9999910100 | 가상도 하나시 둘동 | [\"옛동\"] | ㄷㄷ | 9999910100 | 127.1238 | 36.1238",
            // Named by the last word of its full name, at its 읍면동's centre.
            "region:9999910121 | 가상도 하나시 둘동 셋리 | [] | ㅅㄹ | 9999910121 | 127.1238 | 36.1238",
            // One name however many buildings stand on it.
            "road:99999:가나대로 | 가상도 하나시 가나대로 | [] | ㄱㄴㄷㄹ | - | 127.1238 | 36.1238",
        ]
    );
    Ok(())
}

#[test]
fn a_later_build_of_the_same_rows_changes_no_content() -> anyhow::Result<()> {
    let dataset = folder(FOLDER)?;
    let connection = loaded("", "")?;
    build(&connection, "1/2/3/4/5/6/7/8/9", STAMP)?;
    let first = content_for_test(&connection, dataset.contract)?;
    build(&connection, "9/8/7/6/5/4/3/2/1", "2099-02-03T04:05:06Z")?;
    assert_eq!(content_for_test(&connection, dataset.contract)?, first);
    Ok(())
}

/// No boundary of a 시도 or a 시군구 is collected, so they had no point (2026-12-25). A city of 구 has none of its dongs
/// under its own code.
#[test]
fn a_region_above_the_dongs_is_at_the_dong_nearest_its_middle() -> anyhow::Result<()> {
    let connection = loaded(
        ", ('9999100000', '가상도 두리시', '존재', '두리시'), \
           ('9999300000', '가상도 두리시 큰구', '존재', '큰구'), \
           ('9999310100', '가상도 두리시 큰구 넷동', '존재', '넷동'), \
           ('9999310200', '가상도 두리시 큰구 다섯동', '존재', '다섯동'), \
           ('9999310300', '가상도 두리시 큰구 여섯동', '존재', '여섯동'), \
           ('9999700000', '가상도 빈시', '존재', '빈시')",
        "",
    )?;
    let shapes = [
        ("9999910100", 127.1238, 36.1238),
        ("9999310100", 127.1230, 36.1230),
        ("9999310200", 127.1232, 36.1230),
        ("9999310300", 127.1238, 36.1230),
    ]
    .map(|(code, lon, lat)| {
        format!(
            "SELECT 'u{code}' AS administrative_unit_id, 'legal_dong' AS scope_kind, \
             '{code}' AS canonical_code, {}",
            square(lon, lat)
        )
    });
    fill(
        &connection,
        "gold.administrative_boundary",
        &shapes.join(" UNION ALL "),
    )?;
    build(&connection, "1/2/3/4/5/6/7/8/9", STAMP)?;
    assert_eq!(
        rows(
            &connection,
            "display_name, lon, lat",
            "kind = 'region' AND legal_dong_code LIKE '%00000'"
        )?,
        [
            "가상도 | 127.1232 | 36.123",
            "가상도 두리시 | 127.1232 | 36.123",
            "가상도 두리시 큰구 | 127.1232 | 36.123",
            "가상도 빈시",
            "가상도 하나시 | 127.1238 | 36.1238",
        ]
    );
    Ok(())
}

/// An abolished 시군구 whose dongs went to two others left no code of its own to follow, so neither was found by its
/// name (2026-12-24). A dong that left a 시군구 still in force gives that name to none.
#[test]
fn a_district_is_found_by_the_district_its_dongs_came_from() -> anyhow::Result<()> {
    let connection = loaded(
        ", ('9999800000', '가상도 두리구', '존재', '두리구'), \
           ('9999810100', '가상도 두리구 넷동', '존재', '넷동'), \
           ('9999700000', '가상도 옛구', '폐지', '옛구'), \
           ('9999710100', '가상도 옛구 넷동', '폐지', '넷동'), \
           ('9999710200', '가상도 옛구 둘동', '폐지', '둘동'), \
           ('9999810300', '가상도 두리구 다섯동', '폐지', '다섯동')",
        ", ('9999700000', NULL), ('9999710100', '9999810100'), ('9999710200', '9999910100'), \
           ('9999810300', '9999910100')",
    )?;
    build(&connection, "1/2/3/4/5/6/7/8/9", STAMP)?;
    assert_eq!(
        rows(
            &connection,
            "legal_dong_code, aliases_json",
            "kind = 'region' AND legal_dong_code LIKE '%00000'"
        )?,
        [
            "9900000000 | []",
            "9999800000 | [\"옛구\"]",
            "9999900000 | [\"옛구\"]",
        ]
    );
    Ok(())
}

/// 99 complexes have no boundary of their own, so choosing one in the search moved no map (2026-12-28).
#[test]
fn a_complex_without_a_boundary_is_at_its_parts_or_at_its_address() -> anyhow::Result<()> {
    let connection = loaded(
        ", ('9999910300', '가상도 하나시 넷동', '폐지', '넷동'), \
           ('9999910400', '가상도 하나시 넷1동', '존재', '넷1동'), \
           ('9999910500', '가상도 하나시 넷2동', '존재', '넷2동'), \
           ('9999910600', '가상도 하나시 큰구 다섯동', '존재', '다섯동')",
        "",
    )?;
    fill(
        &connection,
        "gold.industrial_complex_profile",
        "SELECT *, complex_id AS name, 1 AS version_seq \
         FROM (VALUES ('near', '999911', NULL, 127.1231, 36.123), ('wide', '999912', NULL, 127.1233, 36.123), \
           ('big', '999940', NULL, 127.1236, 36.123), ('edge', '999941', NULL, 127.12386, 36.123), \
           ('part', '99994A', '가상도 하나시 다섯동 일원', NULL, NULL), \
           ('whole', '999910', '가상도 하나시 둘동 일원', NULL, NULL), \
           ('zone', '99991A', '가상도 하나시 둘동, 셋동 일원', NULL, NULL), \
           ('told', '999920', '가상도 하나시 넷동 산1 일원', NULL, NULL), \
           ('dark', '999930', '가상도 하나시 일원', NULL, NULL)) \
           t(complex_id, official_complex_code, address_text, lon, lat)",
    )?;
    // Each a square in EPSG:4326 around the point it is named with.
    let square = "4326 AS geometry_srid, 1 AS version_seq, \
         ST_AsWKB(ST_Buffer(ST_Point(lon, 36.123), size, 1)) AS geometry_wkb";
    fill(
        &connection,
        "gold.industrial_complex_boundary",
        &format!(
            "SELECT complex_id, {square} FROM (VALUES ('near', 127.1231, 0.00001), ('wide', 127.1233, 0.00005), \
               ('big', 127.1236, 0.0004), ('edge', 127.12386, 0.00001)) t(complex_id, lon, size)"
        ),
    )?;
    fill(
        &connection,
        "gold.administrative_boundary",
        &format!(
            "SELECT canonical_code, canonical_code AS administrative_unit_id, 'legal_dong' AS scope_kind, {square} \
             FROM (VALUES ('9999910100', 127.12312, 0.00003), ('9999910400', 127.1235, 0.00003), \
               ('9999910500', 127.1237, 0.00003), ('9999910600', 127.1238, 0.0001)) \
               t(canonical_code, lon, size)"
        ),
    )?;
    build(&connection, "1/2/3/4/5/6/7/8/9", STAMP)?;
    // A whole is at its largest part. A zone is where an outline covers most of the 읍면동 its address names first, not
    // in the middle of that outline (`part`), and at the nearest one when none covers any.
    assert_eq!(
        rows(&connection, "complex_id, round(lon, 4)", "kind = 'complex'")?,
        [
            "big | 127.1236",
            "dark",
            "edge | 127.1239",
            "near | 127.1231",
            "part | 127.1238",
            "told | 127.1235",
            "whole | 127.1233",
            "wide | 127.1233",
            "zone | 127.1231"
        ]
    );
    Ok(())
}
