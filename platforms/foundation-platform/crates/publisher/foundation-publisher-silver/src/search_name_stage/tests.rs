//! The search names on synthetic inputs (codes under `99`, made-up names): a complex and the words
//! said for it, every 법정동 level with its centre (a 리 takes its 읍면동's), one row per company on a
//! parcel, each road of the register's road addresses once in its 시군구, the 초성, and a digest that
//! ignores the build's stamps.

use duckdb::Connection;

use super::*;

/// A connection with the spatial extension, as the release loads it by path.
fn connection() -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
    Ok(connection)
}

/// A computed centre against the drawn one, to a nanodegree (a centroid is not exact in floating point).
fn near(found: (Option<f64>, Option<f64>), want: (f64, f64)) -> bool {
    matches!(found, (Some(lon), Some(lat)) if (lon - want.0).abs() < 1e-9 && (lat - want.1).abs() < 1e-9)
}

fn load_local(connection: &Connection) -> anyhow::Result<()> {
    // Squares in EPSG:4326 around points in the reserved synthetic coordinates
    // (tools/semgrep/rules/public-repository-safety.yml), so a centre is the square's middle.
    let square = |lon: f64, lat: f64| {
        format!(
            "ST_AsWKB(ST_GeomFromText('POLYGON(({a} {b}, {c} {b}, {c} {d}, {a} {d}, {a} {b}))'))",
            a = lon - 0.0001,
            b = lat - 0.0001,
            c = lon + 0.0001,
            d = lat + 0.0001
        )
    };
    connection.execute_batch(&format!(
        "CREATE TABLE search_complexes (complex_id VARCHAR, name VARCHAR, sido_code VARCHAR,            sigungu_code VARCHAR);          INSERT INTO search_complexes VALUES ('c1', '가상국가산업단지', '99', '99999'),            ('c2', '나상농공단지', '99', '99999'), ('c3', '', '99', '99999');          CREATE TABLE search_complex_shapes (complex_id VARCHAR, geometry_wkb BLOB, geometry_srid INTEGER);          INSERT INTO search_complex_shapes VALUES ('c1', {}, 4326);          CREATE TABLE search_region_shapes (scope_kind VARCHAR, canonical_code VARCHAR,            geometry_wkb BLOB, geometry_srid INTEGER);          INSERT INTO search_region_shapes VALUES ('legal_dong', '9999910100', {}, 4326);          CREATE TABLE search_dongs (region_cd VARCHAR, full_name VARCHAR, status VARCHAR,            lowest_name VARCHAR);          INSERT INTO search_dongs VALUES ('9900000000', '가상도', '존재', '가상도'),            ('9999900000', '가상도 하나시', '존재', '하나시'),            ('9999910100', '가상도 하나시 둘동', '존재', '둘동'),            ('9999910121', '가상도 하나시 둘동 셋리', '존재', NULL),            ('9999910200', '가상도 하나시 옛동', '폐지', '옛동');          CREATE TABLE search_factories (pnu VARCHAR, factories_json VARCHAR, place_id VARCHAR);          INSERT INTO search_factories VALUES ('9999910100100010000',            '{{\"records\": [{{\"company_name\": \"가상공업\", \"complex_name\": \"가상국가산업단지\", \"products\": \"x\"}},              {{\"company_name\": \"가상공업 \", \"complex_name\": null, \"products\": \"y\"}},              {{\"company_name\": \"나상정밀\", \"complex_name\": null, \"products\": null}}]}}', 'P-1');          CREATE TABLE search_roads (pnu VARCHAR, sigungu_code VARCHAR, road_name VARCHAR,            building_main_no INTEGER, building_sub_no INTEGER, underground BOOLEAN);          INSERT INTO search_roads VALUES ('9999910100100010000', '99999', '가나대로', 12, 0, false),            ('9999910100100020000', '99999', '가나대로', 12, 3, false),            ('9999910100100030000', '99999', '가나대로', 12, 0, true),            (NULL, '99999', '가나대로', 13, 0, false);          CREATE TABLE search_dong_moves (code VARCHAR, current_code VARCHAR);          INSERT INTO search_dong_moves VALUES ('9999910200', '9999910100'), ('9999910100', '9999910100'),            ('9999900000', '9999900000');",
        square(127.1232, 36.1232),
        square(127.1238, 36.1238),
    ))?;
    Ok(())
}

/// Every input is read by its own contract's columns and row rule, and the build runs on what that leaves.
///
/// What failing this prevents: an input whose row rule the read did not know (the code-current model, whose every row
/// is current) passed the tests that make the read tables by hand, and stopped the production build.
#[test]
fn every_input_is_read_by_its_contract() -> anyhow::Result<()> {
    let connection = connection()?;
    for (at, (table, into, columns)) in READS.into_iter().enumerate() {
        let input = format!("input_{at}");
        crate::duckdb_parquet_stage::create_contract_table(&connection, contract(table)?, &input)?;
        read(&connection, table, &input, into, columns)?;
    }
    assert_eq!(build(&connection, "1/2", "2099-01-01T00:00:00Z")?, 0);
    Ok(())
}

type Row = (
    String,
    String,
    String,
    Option<String>,
    Option<f64>,
    Option<f64>,
);

fn rows(connection: &Connection) -> anyhow::Result<Vec<Row>> {
    let mut statement = connection.prepare(
        "SELECT name_id, name, aliases_json, place_id, round(lon, 4), round(lat, 4)          FROM built ORDER BY name_id",
    )?;
    let found = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(found)
}

#[test]
fn every_source_gives_its_names() -> anyhow::Result<()> {
    let connection = connection()?;
    load_local(&connection)?;
    assert_eq!(
        build(&connection, "1/2/3/4/5/6", "2099-01-02T03:04:05Z")?,
        9
    );
    let found = rows(&connection)?;
    let ids: Vec<&str> = found.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(
        ids,
        [
            "complex:c1",
            "complex:c2",
            "factory:9999910100100010000:가상공업",
            "factory:9999910100100010000:나상정밀",
            "region:9900000000",
            "region:9999900000",
            "region:9999910100",
            "region:9999910121",
            "road:99999:가나대로",
        ],
        "a complex with no name, a 법정동 no longer in force and a repeated company are left out, \
         and a road is one name however many buildings stand on it"
    );
    let former: Vec<(&str, &str)> = found
        .iter()
        .filter(|row| row.0.starts_with("region:"))
        .map(|row| (row.0.as_str(), row.2.as_str()))
        .collect();
    assert_eq!(
        former,
        [
            ("region:9900000000", "[]"),
            ("region:9999900000", "[]"),
            ("region:9999910100", "[\"옛동\"]"),
            ("region:9999910121", "[]"),
        ],
        "a 법정동 is found by the name of a code that moved into it, not by its own"
    );
    let road: (String, String) = connection.query_row(
        "SELECT name, display_name FROM built WHERE kind = 'road'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(
        road,
        ("가나대로".to_owned(), "가상도 하나시 가나대로".to_owned())
    );
    let mut statement = connection.prepare(
        "SELECT concat_ws(' ', sigungu, road_name, main_no, sub_no, underground, pnu) \
         FROM search_road_addresses('search_roads') ORDER BY pnu",
    )?;
    let numbers = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        numbers,
        [
            "99999 가나대로 12 0 false 9999910100100010000",
            "99999 가나대로 12 3 false 9999910100100020000",
            "99999 가나대로 12 0 true 9999910100100030000",
        ],
        "each building number names its parcel, 지하 kept apart; a building without a parcel is none"
    );
    let c1 = &found[0];
    assert_eq!(c1.2, r#"["가상공단","가상산단"]"#);
    assert!(
        near((c1.4, c1.5), (127.1232, 36.1232)),
        "{:?}",
        (c1.4, c1.5)
    );
    assert_eq!(found[1].2, "[]", "a 농공단지 is said by its own name");
    assert_eq!(found[2].3.as_deref(), Some("P-1"));
    let ri = &found[7];
    assert_eq!(
        ri.1, "셋리",
        "a 리 with no lowest name is named by the last word"
    );
    assert!(
        near((ri.4, ri.5), (127.1238, 36.1238)),
        "a 리 takes its 읍면동's centre: {:?}",
        (ri.4, ri.5)
    );
    let chosung: String = connection.query_row(
        "SELECT chosung FROM built WHERE name_id = 'complex:c1'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(chosung, "ㄱㅅㄱㄱㅅㅇㄷㅈ");
    Ok(())
}

#[test]
fn the_digest_ignores_the_stamps() -> anyhow::Result<()> {
    let connection = connection()?;
    load_local(&connection)?;
    build(&connection, "1/2/3/4/5/6", "2099-01-02T03:04:05Z")?;
    connection.execute_batch("CREATE TABLE first AS SELECT name_id, row_digest FROM built")?;
    build(&connection, "7/8/9/10/11/12", "2099-02-03T04:05:06Z")?;
    let moved: i64 = connection.query_row(
        "SELECT count(*) FROM built b JOIN first f USING (name_id) WHERE b.row_digest <> f.row_digest",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(moved, 0);
    Ok(())
}

#[test]
fn two_rows_of_one_name_are_refused() -> anyhow::Result<()> {
    let connection = connection()?;
    load_local(&connection)?;
    connection.execute_batch(
        "INSERT INTO search_dongs VALUES ('9900000000', '가상도', '존재', '가상도');",
    )?;
    let refused = build(&connection, "1/2/3/4/5", "2099-01-02T03:04:05Z");
    assert!(refused.is_err_and(|error| error.to_string().contains("name_id another row holds")));
    Ok(())
}

/// An abolished 시군구 whose dongs went to two others left no code of its own to follow, so neither was found by its
/// name (2026-12-24). A dong that left a 시군구 still in force gives that name to none.
#[test]
fn a_district_is_found_by_the_district_its_dongs_came_from() -> anyhow::Result<()> {
    let connection = connection()?;
    load_local(&connection)?;
    connection.execute_batch(
        "INSERT INTO search_dongs VALUES ('9999800000', '가상도 두리구', '존재', '두리구'), \
           ('9999810100', '가상도 두리구 넷동', '존재', '넷동'), \
           ('9999700000', '가상도 옛구', '폐지', '옛구'), \
           ('9999710100', '가상도 옛구 넷동', '폐지', '넷동'), \
           ('9999710200', '가상도 옛구 둘동', '폐지', '둘동'), \
           ('9999810300', '가상도 두리구 다섯동', '폐지', '다섯동'); \
         INSERT INTO search_dong_moves VALUES ('9999700000', NULL), ('9999710100', '9999810100'), \
           ('9999710200', '9999910100'), ('9999810300', '9999910100');",
    )?;
    build(&connection, "1/2/3/4/5/6", "2099-01-02T03:04:05Z")?;
    let former: Vec<(String, String)> = rows(&connection)?
        .into_iter()
        .filter(|row| row.0.starts_with("region:") && row.0.ends_with("00000"))
        .map(|row| (row.0, row.2))
        .collect();
    assert_eq!(
        former,
        [
            ("region:9900000000", "[]"),
            ("region:9999800000", "[\"옛구\"]"),
            ("region:9999900000", "[\"옛구\"]"),
        ]
        .map(|(id, names)| (id.to_owned(), names.to_owned()))
    );
    Ok(())
}
