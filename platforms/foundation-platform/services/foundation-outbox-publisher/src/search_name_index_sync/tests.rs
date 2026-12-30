use foundation_outbox::object_storage::{DEAL_YEARS, FACTORY_POINTS, NEARBY_COPY};
use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;

use super::*;

#[test]
fn a_document_id_is_letters_and_digits_and_the_same_for_one_name() {
    let id = document_id("factory:9999910100100010000:가상공업");
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(id, document_id("factory:9999910100100010000:가상공업"));
    assert_ne!(id, document_id("factory:9999910100100010000:나상정밀"));
}

/// The bridge's parcel lines (place id, code, valid from, valid to), as the rule reads them.
fn bridge(
    connection: &Connection,
    lines: &[(&str, &str, &str, Option<&str>)],
) -> anyhow::Result<()> {
    let rows: Vec<String> = lines
        .iter()
        .map(|(id, code, from, to)| {
            format!(
                "('parcel', '99', '{id}', '{code}', '{from}', {}, 'synthetic-release', TIMESTAMP '2099-01-01', 1)",
                to.map_or_else(|| "NULL".to_owned(), |to| format!("'{to}'"))
            )
        })
        .collect();
    connection.execute_batch(&format!(
        "CREATE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, \
           code VARCHAR, valid_from VARCHAR, valid_to VARCHAR, release_id VARCHAR, \
           published_at_utc TIMESTAMP, version_seq BIGINT); \
         INSERT INTO gold_place_id_bridge VALUES {};",
        rows.join(", ")
    ))?;
    Ok(())
}

#[test]
fn the_copys_place_of_a_code_is_the_one_rule_and_carries_no_split() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    bridge(
        &connection,
        &[
            // today's code
            ("p1", "9999910101100010000", "2020-01-01", None),
            // a code change: the same land, the same place under both codes
            (
                "p2",
                "9999920101100020000",
                "2020-01-01",
                Some("2024-01-01"),
            ),
            ("p2", "9999910101100020000", "2024-01-01", None),
            // an interim id the official link replaced: the official place holds the code now
            (
                "i3",
                "9999910101100030000",
                "2024-01-01",
                Some("2025-01-01"),
            ),
            ("p3", "9999910101100030000", "2025-01-01", None),
            // a split: the old code keeps its closed place, never the parcels it became
            (
                "p4",
                "9999910101100040000",
                "2020-01-01",
                Some("2025-06-01"),
            ),
            ("p5", "9999910101100041000", "2025-06-01", None),
            ("p6", "9999910101100042000", "2025-06-01", None),
        ],
    )?;
    // Parts of 7 digits, so p2's two codes fall in two parts.
    write_place_of_code(&connection, "place_of_code", 7)?;
    let place = |pnu: &str| -> anyhow::Result<Option<(String, Option<String>)>> {
        let mut statement = connection
            .prepare("SELECT place_id, place_code_until FROM place_of_code WHERE pnu = ?")?;
        let mut rows = statement.query_map([pnu], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.next().transpose()?)
    };
    let named = |id: &str, until: Option<&str>| Some((id.to_owned(), until.map(str::to_owned)));
    assert_eq!(place("9999910101100010000")?, named("p1", None));
    assert_eq!(
        place("9999920101100020000")?,
        named("p2", Some("2024-01-01"))
    );
    assert_eq!(place("9999910101100020000")?, named("p2", None));
    assert_eq!(place("9999910101100030000")?, named("p3", None));
    assert_eq!(
        place("9999910101100040000")?,
        named("p4", Some("2025-06-01"))
    );
    assert_eq!(place("9999910101100041000")?, named("p5", None));
    assert_eq!(place("9999910101100099000")?, None);
    let codes: i64 =
        connection.query_row("SELECT count(*) FROM place_of_code", [], |row| row.get(0))?;
    assert_eq!(codes, 7, "one row per code");
    let unit_length = foundation_publisher_core::by_pnu_gateway_contract::section_pack_policy()?
        .unit_prefix_length;
    let unit: String = connection.query_row(
        "SELECT place_unit FROM place_of_code WHERE pnu = '9999910101100020000'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(
        unit,
        "9999920101100020000"[..unit_length],
        "a place's unit is its birth code's, read from another part"
    );
    Ok(())
}

/// 2026-12-22: the first nationwide run took every scope for a 시도 and stopped at the 읍면동 places' `national`.
#[test]
fn the_registry_is_ranked_in_every_scope_it_holds() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE copy_registry (unit VARCHAR, scope VARCHAR, place_id VARCHAR, status VARCHAR, \
           current_code VARCHAR, redirect_to VARCHAR, release_id VARCHAR, published_at_utc TIMESTAMP, \
           row_digest VARCHAR, version_seq BIGINT, row_state VARCHAR, now_at VARCHAR); \
         INSERT INTO copy_registry SELECT *, NULL FROM (VALUES \
           ('parcel', '99', 'p1', 'current', '9999910101100010000', NULL, 'r1', TIMESTAMP '2099-01-01', 'a', 1, NULL), \
           ('parcel', '99', 'p1', 'current', '9999910101100020000', NULL, 'r2', TIMESTAMP '2099-01-02', 'b', 2, NULL), \
           ('parcel', '99', 'p2', 'redirected', NULL, 'p1', 'r2', TIMESTAMP '2099-01-02', 'c', 2, NULL), \
           ('admin', 'national', 'd1', 'current', '9999910100', NULL, 'r1', TIMESTAMP '2099-01-01', 'd', 1, NULL));",
    )?;
    rank_registry(&connection, &index_contract()?.parcels)?;
    let rows = |sql: &str| -> anyhow::Result<Vec<String>> {
        Ok(connection
            .prepare(sql)?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?)
    };
    assert_eq!(
        rows("SELECT pnu || ' ' || place_id || ' ' || scope FROM copy_parcel_codes")?,
        ["9999910101100020000 p1 99"],
        "the newest code of a current parcel alone, and no 읍면동 place"
    );
    assert_eq!(
        rows("SELECT place_id || ' ' || scope || ' ' || status FROM copy_place_current ORDER BY place_id")?,
        ["d1 national current", "p1 99 current", "p2 99 redirected"]
    );
    Ok(())
}

#[test]
fn a_parcel_is_copied_with_the_newest_point_of_its_place_or_none() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    // `p4` was born in 시도 98 and its marker still stands under a number it had before; a place that stands no longer
    // had the number of `p3`.
    connection.execute_batch(
        "CREATE TABLE copy_parcel_codes (pnu VARCHAR, place_id VARCHAR, scope VARCHAR); \
         INSERT INTO copy_parcel_codes VALUES ('9999910101100020000', 'p2', '99'), \
           ('9999910101100010000', 'p1', '99'), ('9999920101100030000', 'p3', '99'), \
           ('9999930101100010000', 'p4', '98'); \
         CREATE TABLE markers AS SELECT * FROM (VALUES \
           ('9999910101100010000', 'p1', '9999910101', 127.1231, 36.1231, 1, NULL), \
           ('9999910101100010000', 'p1', '9999910101', 127.12345678, 36.1235, 2, NULL), \
           ('9999940101100010000', 'p4', '9899910101', 127.1236, 36.1236, 1, NULL), \
           ('9999920101100030000', 'gone', '9999920101', 127.1239, 36.1239, 1, NULL), \
           ('9999910101100020000', 'p2', '9999910101', 127.1233, 36.1233, 1, NULL), \
           ('9999910101100020000', 'p2', '9999910101', NULL, NULL, 2, 'removed')) \
           t(pnu, place_id, place_unit, marker_lon, marker_lat, version_seq, row_state);",
    )?;
    write_parcels(
        &connection,
        "parcels",
        &index_contract()?.parcels.markers,
        "markers",
        &["999991", "999992", "999993"].map(str::to_owned),
    )?;
    let copied = connection
        .prepare("SELECT concat_ws(' ', place_id, lat, lon) FROM parcels ORDER BY rowid")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        copied,
        ["p1 36.1235 127.123457", "p2", "p3", "p4 36.1236 127.1236"],
        "in code order: the newest point of the place, whatever number it stands under, and none for a parcel whose \
         place has none or lost it"
    );
    Ok(())
}

#[test]
fn a_copy_that_lost_the_points_of_one_sido_is_refused() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    // 시도 98 has every point but one of its thousand; 99 lost one in ten.
    connection.execute_batch(
        "CREATE TABLE parcels AS SELECT sido || lpad(n::VARCHAR, 17, '0') AS pnu, \
           CASE WHEN n % (CASE sido WHEN '98' THEN 1000 ELSE 10 END) > 0 THEN 36.123 END AS lat \
         FROM range(1000) lots(n), (VALUES ('98'), ('99')) held(sido);",
    )?;
    let refused = parcels_have_points(&connection, "parcels")
        .expect_err("a 시도 whose points are gone")
        .to_string();
    assert!(
        refused.contains("100 parcels of 시도 99") && !refused.contains("시도 98"),
        "{refused}"
    );
    connection.execute_batch("DELETE FROM parcels WHERE starts_with(pnu, '99');")?;
    parcels_have_points(&connection, "parcels")
}

#[test]
fn a_lot_the_ledger_alone_held_is_not_held_to_a_point() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE parcels AS SELECT '99' || lpad(n::VARCHAR, 17, '0') AS pnu, 'p' || n AS place_id, \
           CASE WHEN n % 10 > 0 THEN 36.123 END AS lat FROM range(1000) lots(n); \
         CREATE TABLE gold_place_id_bridge AS SELECT place_id, CASE WHEN lat IS NULL THEN 'ledger_only' END AS method \
         FROM parcels;",
    )?;
    let drawn = drawn_parcels("parcels", &index_contract()?.places);
    assert!(parcels_have_points(&connection, "parcels").is_err());
    parcels_have_points(&connection, &drawn)?;
    // One the map drew is.
    connection.execute_batch("UPDATE gold_place_id_bridge SET method = NULL;")?;
    assert!(parcels_have_points(&connection, &drawn).is_err());
    Ok(())
}

/// A marker is found by its place: a row that names none, as before its table is built again, is no point.
#[test]
fn a_copy_of_markers_that_name_no_place_is_refused_for_each_such_sido() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE copy_parcel_codes AS SELECT sido || '99910101100010000' AS pnu, 'p' || sido AS place_id, \
           sido AS scope FROM (VALUES ('98'), ('99')) held(sido); \
         CREATE TABLE markers AS SELECT pnu, NULL::VARCHAR AS place_id, NULL::VARCHAR AS place_unit, \
           127.1231 AS marker_lon, 36.1231 AS marker_lat, 1 AS version_seq, NULL::VARCHAR AS row_state \
         FROM copy_parcel_codes;",
    )?;
    let markers = index_contract()?.parcels.markers;
    let sidos = ["98", "99"].map(str::to_owned);
    let refused = || -> anyhow::Result<String> {
        connection.execute_batch("DROP TABLE IF EXISTS parcels;")?;
        write_parcels(&connection, "parcels", &markers, "markers", &sidos)?;
        let refused = parcels_have_points(&connection, "parcels");
        Ok(refused.expect_err("parcels without a point").to_string())
    };
    let whole = refused()?;
    assert!(
        whole.contains("1 parcels of 시도 98") && whole.contains("1 parcels of 시도 99"),
        "{whole}"
    );
    connection.execute_batch(
        "UPDATE markers SET place_id = 'p98', place_unit = '9899910101' WHERE starts_with(pnu, '98');",
    )?;
    let half = refused()?;
    assert!(
        half.contains("1 parcels of 시도 99") && !half.contains("시도 98"),
        "{half}"
    );
    Ok(())
}

/// Little-endian WKB of one polygon of `rings`.
fn polygon(rings: &[&[(f64, f64)]]) -> anyhow::Result<Vec<u8>> {
    let mut wkb = vec![1, 3, 0, 0, 0];
    wkb.extend(u32::try_from(rings.len())?.to_le_bytes());
    for ring in rings {
        wkb.extend(u32::try_from(ring.len())?.to_le_bytes());
        for (lon, lat) in *ring {
            wkb.extend(lon.to_le_bytes());
            wkb.extend(lat.to_le_bytes());
        }
    }
    Ok(wkb)
}

#[test]
fn a_boundary_is_copied_as_its_rising_edges_from_south_to_north() -> anyhow::Result<()> {
    let outer = [
        (127.1230, 36.1230),
        (127.1239, 36.1230),
        (127.1239, 36.1239),
        (127.1230, 36.1239),
        (127.1230, 36.1230),
    ];
    let hole = [
        (127.1234, 36.1234),
        (127.1236, 36.1234),
        (127.123_512_345_678, 36.1236),
        (127.1234, 36.1234),
    ];
    let connection = Connection::open_in_memory()?;
    complexes::write_edges(
        &connection,
        "edges",
        &[("c1".to_owned(), polygon(&[&outer, &hole])?)],
    )?;
    let copied = connection
        .prepare("SELECT concat_ws(' ', complex_id, x1, y1, x2, y2) FROM edges ORDER BY ALL")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        copied,
        [
            "c1 127.123 36.123 127.123 36.1239",
            "c1 127.1234 36.1234 127.1235123 36.1236",
            "c1 127.1236 36.1234 127.1235123 36.1236",
            "c1 127.1239 36.123 127.1239 36.1239",
        ],
        "a level edge is never crossed, and a hole's edges count as the outside's do"
    );
    Ok(())
}

/// The 법정동 of each complex by its boundary (`*`), its address, or its factories, as `complex code code ...`.
#[test]
fn a_complex_is_in_the_dongs_its_boundary_or_its_address_or_its_factories_say() -> anyhow::Result<()>
{
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE complexes AS SELECT * FROM (VALUES \
           ('a_list', '가단지', '가상도 가상시 하나, 두울, 세동 일원'), \
           ('b_two', '나단지', '가상도 가상군 갑읍 별리 및 을면 달리, 별리'), \
           ('c_whole', '다단지', '가상도 가상군 갑읍 일원'), \
           ('d_renamed', '라단지', '가상도 가상군 정면 해리 산1번지'), \
           ('e_streets', '마단지', '가상도 가상시 네동 일원'), \
           ('f_twice', '바단지', '가상도 가상군 별리 일원'), \
           ('g_registered', '사단지[구:옛단지]', '가상도 가상시 일원'), \
           ('h_city', '아단지', '가상도 가상시, 가상군 일원'), \
           ('i_slip', '자단지', '가상도 가싱군 을면 달리 일원'), \
           ('j_renamed_that_day', '차단지', '가상도 가상군 무면 물리, 기면 불리 일원'), \
           ('k_numbered', '카단지', '가상도 가상시 다섯동 일원'), \
           ('l_road', '타단지', '가상도 가상시 가상대학로7, 가상대학교'), \
           ('m_two_dongs_road', '파단지', '가상도 가상시 두동로 일원'), \
           ('n_whole', '하단지', '가상도 가상시 일원'), ('n_whole_1', '하(1지구)', '가상도 가상시 세동 일원'), \
           ('n_whole_2', '하(2지구)', '가상도 가상시 일부지역'), \
           ('o_two_towns', '거단지', '가상도 가상시 및 가상군 갑읍 일원'), \
           ('p_exact', '너단지', '가상도 가상군 갑읍 별리 일원'), ('p_exact_1', '너(1지구)', '가상도 가상군 갑읍, 을면 일원'), \
           ('q_drawn', '더단지', '가상도 가상시 하나동, 가상군 일원'), \
           ('r_by_parts', '러단지', '가상도 가상시 하나동 일원'), ('r_by_parts_1', '러(1지구)', '가상도 가상시 하나동 일원'), \
           ('r_by_parts_2', '러(2지구)', '가상도 가상군 갑읍 별리 일원')) \
           t(complex_id, name, address_text); \
         ALTER TABLE complexes ADD COLUMN sigungu_code VARCHAR; \
         ALTER TABLE complexes ADD COLUMN official_complex_code VARCHAR; \
         ALTER TABLE complexes ADD COLUMN parent_official_complex_code VARCHAR; \
         UPDATE complexes SET official_complex_code = complex_id, \
           parent_official_complex_code = nullif(regexp_extract(complex_id, '^(.*)_[0-9]$', 1), ''); \
         CREATE TABLE dongs AS SELECT * FROM (VALUES \
           ('9900000000', '가상도', '존재'), ('9911000000', '가상도 가상시', '존재'), \
           ('9911010100', '가상도 가상시 하나동', '존재'), ('9911010200', '가상도 가상시 두울동', '존재'), \
           ('9911010300', '가상도 가상시 세동', '존재'), ('9911010400', '가상도 가상시 네동1가', '존재'), \
           ('9911010500', '가상도 가상시 네동2가', '존재'), ('9912000000', '가상도 가상군', '존재'), \
           ('9912025000', '가상도 가상군 갑읍', '존재'), ('9912025021', '가상도 가상군 갑읍 별리', '존재'), \
           ('9912031000', '가상도 가상군 을면', '존재'), ('9912031021', '가상도 가상군 을면 달리', '존재'), \
           ('9912031022', '가상도 가상군 을면 별리', '존재'), ('9912025600', '가상도 가상군 정읍', '존재'), \
           ('9912025621', '가상도 가상군 정읍 해리', '존재'), ('9912032021', '가상도 가상군 정면 해리', '폐지'), \
           ('9811010100', '옆도 옆시 하나동', '존재')) t(region_cd, full_name, status); \
         ALTER TABLE dongs ADD COLUMN created_date VARCHAR; ALTER TABLE dongs ADD COLUMN abolished_date VARCHAR; \
         INSERT INTO dongs VALUES \
           ('9912033000', '가상도 가상군 무면', '폐지', NULL, '20030501'), \
           ('9912033021', '가상도 가상군 무면 물리', '폐지', NULL, '20030501'), \
           ('9912025900', '가상도 가상군 무읍', '존재', '20030501', NULL), \
           ('9912025921', '가상도 가상군 무읍 물리', '존재', '20030501', NULL), \
           ('9912034021', '가상도 가상군 기면 불리', '폐지', NULL, '20150102'), \
           ('9912010100', '가상도 가상군 불동', '존재', '20150102', NULL), \
           ('9912010200', '가상도 가상군 물동', '존재', '20150102', NULL), \
           ('9911010600', '가상도 가상시 다섯1동', '존재', NULL, NULL), \
           ('9911010700', '가상도 가상시 다섯이동', '존재', NULL, NULL); \
         CREATE TABLE roads AS SELECT * FROM (VALUES ('가상대학로', 7, '9911010200'), ('가상대학로', 8, '9911010300'), \
           ('두동로', 1, '9911010100'), ('두동로', 2, '9911010200'), ('가상대학로', 7, '9811010100')) \
           t(road_name, main_no, code); \
         CREATE TABLE inside AS SELECT * FROM (VALUES ('q_drawn', '9911010200', 97, 100), ('q_drawn', '9911010300', 1, 100), \
           ('q_drawn', '9911010400', 1, 4), ('q_drawn', '9911010500', 3, 100), ('r_by_parts_1', '9911010300', 5, 100)) \
           t(complex_id, code, parcels, dong_parcels); \
         CREATE TABLE codes AS SELECT '9912032021' AS code, '9912025621' AS current_code; \
         CREATE TABLE factories AS \
           SELECT '가상 사단지' AS complex_name, '9911010300' AS legal_dong_code FROM range(11) \
           UNION ALL SELECT '가상사단지', '9911010100' UNION ALL SELECT '가상 아단지 2', '9911010100' \
           UNION ALL SELECT '가단지', '9912025021';",
    )?;
    let of = |name: &str| format!("SELECT * FROM {name}");
    let [inside, complexes, dongs, codes, factories, roads] = [
        "inside",
        "complexes",
        "dongs",
        "codes",
        "factories",
        "roads",
    ]
    .map(of);
    complexes::write_regions(
        &connection,
        "regions",
        [&inside, &complexes, &dongs, &codes, &factories, &roads],
    )?;
    let regions = connection
        .prepare(
            "SELECT complex_id || ' ' || string_agg(code || if(drawn, '*', ''), ' ' ORDER BY rowid) || if(bool_or(partial), ' ...', '') FROM regions \
             GROUP BY complex_id ORDER BY complex_id",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        regions,
        [
            // The ending they share.
            "a_list 9911010100 9911010200 9911010300",
            "b_two 9912025021 9912031021 9912031022",
            "c_whole 9912025000",
            "d_renamed 9912025621",
            "e_streets 9911010400 9911010500",
            // Its factories but the one elsewhere; what `h_city` stands in and which 별리 is `f_twice`'s, nobody says.
            "g_registered 9911010300",
            // 가싱군 is no town, and one 을면 has a 달리.
            "i_slip 9912031021",
            "j_renamed_that_day 9912025921 9912010100",
            "k_numbered 9911010600 9911010700",
            "l_road 9911010200",
            // Nobody says where its other part is, nor where in 가상시 the next complex is.
            "n_whole 9911010300 ...",
            "n_whole_1 9911010300",
            "o_two_towns 9912025000 ...",
            // Its own words say which 리 of 갑읍; its part adds the 을면 it leaves out.
            "p_exact 9912025021 9912031000",
            "p_exact_1 9912025000 9912031000",
            // Its boundary only brushes 세동, takes a quarter of 네동1가, and its address is not read.
            "q_drawn 9911010200* 9911010500* 9911010400*",
            // Of its parts one has a boundary: the other's words are read, not its own.
            "r_by_parts 9911010300* 9912025021",
            "r_by_parts_1 9911010300*",
            "r_by_parts_2 9912025021",
        ]
    );
    Ok(())
}

/// The copy's record from before it held the points names no snapshot of them, so the lane writes the copy again.
#[test]
fn a_copy_from_before_the_points_is_written_again() -> anyhow::Result<()> {
    let held: CopyAbout = serde_json::from_str(
        r#"{"parcels": 3, "heads": {"registry": 1, "bridge": 2, "codes": 3, "addresses": 4}}"#,
    )?;
    let now = CopyHeads {
        markers: 5,
        complexes: 6,
        ..held.heads
    };
    assert!(now.moved_from(held.heads));
    // The 법정동 names are taken whole again every day.
    assert!(!CopyHeads { dongs: 7, ..now }.moved_from(now));
    // The same snapshots by another rule are another copy.
    assert!(CopyHeads { rule: 1, ..now }.moved_from(now));
    Ok(())
}

#[test]
fn every_building_number_is_copied_with_its_served_parcel_in_every_part() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE serving_road_addresses (pnu VARCHAR, sigungu_code VARCHAR, road_name VARCHAR, \
           building_main_no INTEGER, building_sub_no INTEGER, underground BOOLEAN); \
         INSERT INTO serving_road_addresses VALUES \
           ('9999910101100010000', '99999', '가상로', 7, 0, false), \
           ('9999910101100010000', '99999', '가상로', 7, 0, false), \
           ('9999910101100010000', '99999', '나상로', 8, 0, false), \
           ('9999920101100020000', '99999', '가상로', 3, 1, false), \
           ('9999920101100090000', '99999', '가상로', 9, 0, false), \
           (NULL, '99999', '가상로', 5, 0, false); \
         CREATE TABLE served (pnu VARCHAR, place_id VARCHAR); \
         INSERT INTO served VALUES ('9999910101100010000', 'p1'), ('9999920101100020000', 'p2');",
    )?;
    let parts = code_parts(&connection, "served", "pnu", 7)?;
    assert_eq!(parts, ["9999910", "9999920"]);
    write_roads(&connection, "roads", "served", &parts)?;
    let copied = connection
        .prepare(
            "SELECT road_name || ' ' || main_no || '-' || sub_no || ' ' || place_id FROM roads ORDER BY rowid",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        copied,
        ["가상로 3-1 p2", "가상로 7-0 p1", "나상로 8-0 p1"],
        "once each, on a served parcel alone, by the road's name over every part"
    );
    Ok(())
}

/// A file may lose what the gate lets its table lose and no more, whichever of its counts it is; a count the last file
/// did not record stops nothing, and is shown as compared with nothing.
#[test]
fn the_files_keep_the_rows_the_last_ones_had() -> anyhow::Result<()> {
    let of = |names, parcels, places: (usize, Option<usize>)| {
        beside_the_last(&[
            ("names", "gold.search_name", names, Some(1000)),
            ("parcels", "gold.place_id_registry", parcels, Some(1000)),
            ("places", "gold.place_id_registry", places.0, places.1),
        ])
    };
    assert!(of(990, 990, (990, Some(1000))).is_ok());
    for (lost, held) in [
        ("names", of(989, 1000, (1000, Some(1000)))),
        ("parcels", of(1000, 989, (1000, Some(1000)))),
        ("places", of(1000, 1000, (989, Some(1000)))),
    ] {
        let refused = held.err().context(lost)?.to_string();
        assert!(refused.contains(&format!("989 {lost}")), "{refused}");
    }
    let shown = of(1000, 1000, (1, None))?;
    assert_eq!(
        (&shown["places"]["before"], &shown["places"]["after"]),
        (&json!(null), &json!(1))
    );
    let before: CopyAbout = serde_json::from_str(
        r#"{"parcels": 3, "heads": {"registry": 1, "bridge": 2, "codes": 3, "addresses": 4}}"#,
    )?;
    assert_eq!(before.places, None);
    Ok(())
}

#[test]
fn a_part_is_any_first_digits_a_code_has() {
    assert_eq!(in_part("code", "99"), "starts_with(code, '99')");
    assert_eq!(in_part("code", "a'b"), "starts_with(code, 'a''b')");
}

#[test]
fn a_snapshots_record_from_before_the_said_words_still_reads() -> anyhow::Result<()> {
    let before = r#"{"version_seq": 1, "snapshot_id": 2, "names": 3}"#;
    let mut about: NamesAbout = serde_json::from_str(before)?;
    assert!(about.said.is_empty());
    about.said = SaidNames::from([("가남".to_owned(), vec!["가라남도".to_owned()])]);
    let read: NamesAbout = serde_json::from_str(&serde_json::to_string(&about)?)?;
    assert_eq!(read.said, about.said);
    Ok(())
}

#[test]
fn a_scope_is_sorted_two_digit_sido() -> anyhow::Result<()> {
    assert_eq!(scope_from(Some(" 99, 98,99 "))?, ["98", "99"]);
    assert!(scope_from(None)?.is_empty());
    assert!(scope_from(Some("9a")).is_err());
    Ok(())
}

#[test]
fn the_contract_reads() -> anyhow::Result<()> {
    let contract: IndexContract = serde_json::from_str(INDEX_CONTRACT)?;
    assert_eq!(contract.table, "gold.search_name");
    assert_eq!(contract.roads.addresses, "silver.juso_road_address");
    assert_ne!(contract.index, contract.next_index);
    Ok(())
}

#[test]
fn a_sync_reads_upserts_and_removals_by_the_contract() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE search_versions (name_id VARCHAR, kind VARCHAR, name VARCHAR, \
           display_name VARCHAR, aliases_json VARCHAR, chosung VARCHAR, sido VARCHAR, \
           sigungu VARCHAR, legal_dong_code VARCHAR, place_id VARCHAR, complex_id VARCHAR, \
           lon DOUBLE, lat DOUBLE, version_seq BIGINT, row_state VARCHAR); \
         INSERT INTO search_versions VALUES \
           ('region:9999910100', 'region', '둘동', '가상도 둘동', '[]', 'ㄷㄷ', '99', '99999', \
            '9999910100', NULL, NULL, 127.1235, 36.1235, 1, NULL), \
           ('region:9999910200', 'region', '옛동', '가상도 옛동', '[]', 'ㅇㄷ', '99', '99999', \
            '9999910200', NULL, NULL, NULL, NULL, 1, NULL), \
           ('region:9999910200', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, \
            NULL, NULL, 2, 'removed'), \
           ('region:9800000000', 'region', '옆도', '옆도', '[]', 'ㅇㄷ', '98', NULL, \
            '9800000000', NULL, NULL, NULL, NULL, 2, NULL), \
           ('region:9900000000', 'region', '가상특별자치도', '가상특별자치도', '[\"가상도\"]', 'ㄱㅅ', '97', NULL, \
            '9900000000', NULL, NULL, NULL, NULL, 2, NULL), \
           ('region:9999900000', 'region', '새시', '가상특별자치도 새시', '[\"헌군\"]', 'ㅅㅅ', '97', '99999', \
            '9999900000', NULL, NULL, NULL, NULL, 2, NULL); \
         ALTER TABLE search_versions ADD COLUMN register_json VARCHAR; \
         INSERT INTO search_versions (name_id, kind, name, display_name, aliases_json, chosung, version_seq, register_json) \
           VALUES ('factory::다라공업::', 'factory', '다라공업', '다라공업', '[]', 'ㄷㄹㄱㅇ', 2, '{\"products\":\"나사\"}');",
    )?;
    let said = said_regions(&connection, &index_contract()?)?;
    let of = |word: &str| said.get(word).map(|names| names.join(" "));
    assert_eq!(of("가상도").as_deref(), Some("가상특별자치도"));
    assert_eq!(of("가상").as_deref(), Some("가상특별자치도"));
    assert_eq!(of("헌군").as_deref(), Some("새시"));
    assert_eq!(of("새"), None, "a 시군구 has no short name");
    let in_scope = scope_filter(&["99".to_owned()]);
    let touched = format!(
        "{in_scope} AND name_id IN (SELECT name_id FROM search_versions WHERE version_seq > 1)"
    );
    let current = current_rows(&connection, "gold.search_name", &touched)?;
    assert!(current.is_empty(), "the one touched name of 99 was removed");
    let gone = removed_keys(&connection, &touched, &BTreeSet::new())?;
    assert_eq!(gone, [document_id("region:9999910200")]);
    let whole = current_rows(&connection, "gold.search_name", &in_scope)?;
    assert_eq!(whole.len(), 1);
    assert!(whole[0].geo.is_some());
    let unplaced = current_rows(&connection, "gold.search_name", "kind = 'factory'")?;
    assert_eq!(
        unplaced[0].register,
        Some(serde_json::json!({ "products": "나사" }))
    );
    Ok(())
}

/// Every table of the file at `path` with its columns and their types.
fn shape(path: &Path) -> anyhow::Result<String> {
    Ok(Connection::open(path)?.query_row(
        "SELECT string_agg(said, chr(10) ORDER BY said) FROM ( \
           SELECT table_name || ': ' || string_agg(column_name || ' ' || data_type, ', ' ORDER BY column_index) AS said \
           FROM duckdb_columns() WHERE NOT internal GROUP BY table_name)",
        [],
        |row| row.get(0),
    )?)
}

#[test]
fn a_serving_file_of_other_tables_takes_another_name() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = Connection::open_in_memory()?;
    connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
    create_contract_table(
        &connection,
        table_contract(&contract.table)?,
        "search_versions",
    )?;
    let source = |table: &str| -> anyhow::Result<String> {
        let name = format!("empty_{}", table.replace('.', "_"));
        connection.execute_batch(&format!("DROP TABLE IF EXISTS {name};"))?;
        create_contract_table(&connection, table_contract(table)?, &name)?;
        Ok(name)
    };
    let dir = tempfile::tempdir()?;
    let at = |name: &str| dir.path().join(name);

    write_parcel_copy(&connection, &contract, &source, &[], &at("parcels"))?;
    let land = &contract.deals_by_year;
    crate::deals_sync::tests::empty_inputs(&connection, &contract)?;
    connection.execute_batch(&format!(
        "INSERT INTO silver_real_transaction (dataset_slug, deal_ym, row_key, source_record_id, source_line_number, \
                                              source_snapshot_id, ingested_at_utc) \
         VALUES ('{}', '209901', 'a', 'r', 1, '1', '2099-01-01');",
        land.kinds["land"]
    ))?;
    crate::deals_sync::tests::write_years(&connection, land, dir.path())?;
    crate::deals_sync::tests::write_mapped(&connection, &contract, dir.path())?;
    crate::deals_sync::tests::write_no_placed(&connection, &contract, &at("placed"))?;
    let refused = crate::nearby_facilities_sync::FacilityFile {
        connection: &connection,
        copy: &contract.nearby,
        source: &source,
        markers: &contract.parcels.markers,
        codes: &contract.regions.codes,
        moved: &contract.regions.current_status,
    }
    .write(&at("nearby"));
    assert!(refused.is_err(), "written whole, then refused for its rows");
    let inputs = crate::factory_points_sync::tests::empty_inputs(&connection, &contract)?;
    let refused = crate::factory_points_sync::write_file(
        &connection,
        &contract,
        &|table| Ok(inputs[table].clone()),
        std::collections::BTreeMap::new(),
        &at("factory-points"),
    );
    assert!(refused.is_err(), "written whole, then refused for its rows");

    for (kind, file, name, tables) in [
        (
            PARCEL_COPY,
            "parcels",
            "parcels",
            "complex_edges: complex_id VARCHAR, x1 DOUBLE, y1 DOUBLE, x2 DOUBLE, y2 DOUBLE\n\
             complex_regions: complex_id VARCHAR, code VARCHAR, partial BOOLEAN, drawn BOOLEAN\n\
             other_codes: code VARCHAR, held VARCHAR\n\
             parcel_codes: pnu VARCHAR, place_id VARCHAR, lat DOUBLE, lon DOUBLE\n\
             place_current: unit VARCHAR, scope VARCHAR, place_id VARCHAR, status VARCHAR, current_code VARCHAR, \
             redirect_to VARCHAR, now_at VARCHAR, version_seq BIGINT\n\
             place_of_code: pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR, place_code_until VARCHAR\n\
             place_versions: unit VARCHAR, scope VARCHAR, place_id VARCHAR, version_seq BIGINT, status VARCHAR, \
             current_code VARCHAR, redirect_to VARCHAR, release_id VARCHAR, published_at VARCHAR, removed BOOLEAN\n\
             region_moves: code VARCHAR, current_code VARCHAR, status VARCHAR\n\
             regions: code VARCHAR, name VARCHAR, full_name VARCHAR, lat DOUBLE, lon DOUBLE\n\
             road_addresses: sigungu VARCHAR, road_name VARCHAR, main_no INTEGER, sub_no INTEGER, \
             underground BOOLEAN, pnu VARCHAR, place_id VARCHAR",
        ),
        (
            DEAL_YEARS,
            "land-2099",
            "deals-by-year",
            "land: legal_dong_code VARCHAR, deal_date DATE, deal_amount_10k_krw BIGINT, land_area_m2 DOUBLE, \
             building_area_m2 DOUBLE, building_type VARCHAR, building_use VARCHAR, land_use VARCHAR, jimok VARCHAR, \
             build_year INTEGER, floor VARCHAR, jibun_raw VARCHAR, share_dealing_type VARCHAR, zone INTEGER, \
             price_basis VARCHAR, sold VARCHAR, price_10k_krw_per_m2 DOUBLE",
        ),
        (
            DEAL_YEARS,
            "mapped-land-2099.duckdb",
            "deals-by-year",
            "mapped: kind VARCHAR, pnu VARCHAR, place_id VARCHAR, legal_dong_code VARCHAR, deal_date DATE, \
             deal_amount_10k_krw BIGINT, lat DOUBLE, lon DOUBLE, x INTEGER, y INTEGER, price_basis VARCHAR, \
             sold VARCHAR, price_10k_krw_per_m2 DOUBLE",
        ),
        (
            DEAL_YEARS,
            "placed",
            "deals-by-year",
            "placed: kind VARCHAR, deal_date DATE, deal_amount_10k_krw BIGINT, land_area_m2 DOUBLE, \
             building_area_m2 DOUBLE, building_type VARCHAR, building_use VARCHAR, land_use VARCHAR, jimok VARCHAR, \
             build_year INTEGER, floor VARCHAR, jibun_raw VARCHAR, share_dealing_type VARCHAR, legal_dong_code VARCHAR, \
             candidates INTEGER, spots STRUCT(candidate BIGINT, lots BIGINT, lat DOUBLE, lon DOUBLE, official BOOLEAN)[], zone INTEGER, price_basis VARCHAR, \
             sold VARCHAR, price_10k_krw_per_m2 DOUBLE",
        ),
        (
            NEARBY_COPY,
            "nearby",
            "nearby-points",
            "nearby_facilities: kind VARCHAR, row_key VARCHAR, name VARCHAR, detail VARCHAR, lat DOUBLE, lon DOUBLE\n\
             nearby_highway_access_points: sigungu VARCHAR, route_name VARCHAR, facility_name VARCHAR\n\
             nearby_stores: lat DOUBLE, lon DOUBLE, stores BIGINT",
        ),
        (
            FACTORY_POINTS,
            "factory-points",
            "factory-points",
            "factory_points: industry VARCHAR, pnu VARCHAR, lat DOUBLE, lon DOUBLE, size TINYINT, in_complex BOOLEAN, \
             factories INTEGER\n\
             factory_regions: code VARCHAR, unknown_industry INTEGER, unplaced INTEGER",
        ),
    ] {
        assert_eq!(
            (kind.name.as_ref(), shape(&at(file))?.as_str()),
            (name, tables),
            "the tables of a serving file changed: a data API that reads the new ones does not start on the file that \
             stands, so give the kind a new name (foundation_outbox `serving_file.rs`) and write both here, or let the \
             data API read a file without them (`places::holds_column`) and write the tables here"
        );
    }
    Ok(())
}
