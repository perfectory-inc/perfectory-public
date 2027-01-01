use foundation_publisher_silver::place_named;

use super::*;

#[test]
fn a_document_id_is_letters_and_digits_and_the_same_for_one_name() {
    let id = document_id("factory:9999910100100010000:가상공업");
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(id, document_id("factory:9999910100100010000:가상공업"));
    assert_ne!(id, document_id("factory:9999910100100010000:나상정밀"));
}

#[test]
fn parcels_that_lost_the_points_of_one_sido_are_refused() -> anyhow::Result<()> {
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

/// The 법정동 of each complex by its boundary (`*`), its parts' or its address, as `complex code code ...`.
#[test]
fn a_complex_is_in_the_dongs_its_boundary_its_parts_or_its_address_say() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    place_named::load(
        &connection,
        "(SELECT *, '존재' AS status, NULL::VARCHAR AS created_date, NULL::VARCHAR AS abolished_date FROM (VALUES \
           ('9900000000', '가상도'), ('9911000000', '가상도 가상시'), ('9911010100', '가상도 가상시 하나동'), \
           ('9911010200', '가상도 가상시 두울동'), ('9911010300', '가상도 가상시 세동'), ('9911010400', '가상도 가상시 네동'), \
           ('9912000000', '가상도 가상군'), ('9912025000', '가상도 가상군 갑읍'), ('9912025021', '가상도 가상군 갑읍 별리'), \
           ('9912031000', '가상도 가상군 을면'), ('9912031021', '가상도 가상군 을면 달리')) t(region_cd, full_name))",
        "(SELECT '9912032021' AS code, NULL::VARCHAR AS level, '9912025021' AS current_code, 'current' AS status, \
           1 AS hops, NULL::VARCHAR AS last_hop_effective)",
    )?;
    connection.execute_batch(
        "CREATE TABLE complexes AS SELECT complex_id, address_text, complex_id AS official_complex_code, \
             nullif(regexp_extract(complex_id, '^(.*)_[0-9]$', 1), '') AS parent_official_complex_code FROM (VALUES \
           ('a_lists', '가상도 가상시 두울, 하나동 일원'), \
           ('b_whole', '가상도 가상군 갑읍 일원'), \
           ('c_lot', '가상도 가상군 갑읍 별리 산1번지'), \
           ('d_city', '가상도 가상시, 가상군 일원'), \
           ('e_whole', '가상도 가상시 일원'), ('e_whole_1', '가상도 가상시 세동 일원'), ('e_whole_2', '가상도 가상시 일부지역'), \
           ('f_two_towns', '가상도 가상시 및 가상군 갑읍 일원'), \
           ('g_exact', '가상도 가상군 갑읍 별리 일원'), ('g_exact_1', '가상도 가상군 갑읍, 을면 일원'), \
           ('h_drawn', '가상도 가상시 하나동, 가상군 일원'), \
           ('i_by_parts', '가상도 가상시 하나동 일원'), ('i_by_parts_1', '가상도 가상시 하나동 일원'), \
           ('i_by_parts_2', '가상도 가상군 갑읍 별리 일원')) t(complex_id, address_text); \
         CREATE TABLE inside AS SELECT * FROM (VALUES ('h_drawn', '9911010200', 97, 100), ('h_drawn', '9911010300', 1, 100), \
           ('h_drawn', '9911010400', 1, 4), ('h_drawn', '9911010100', 3, 100), ('i_by_parts_1', '9911010300', 5, 100)) \
           t(complex_id, code, parcels, dong_parcels);",
    )?;
    complexes::write_regions(
        &connection,
        "regions",
        "SELECT * FROM inside",
        "SELECT * FROM complexes",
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
            "a_lists 9911010200 9911010100",
            "b_whole 9912025000",
            "c_lot 9912025021",
            // Nobody says where in them `d_city` stands.
            // Nor where the other part of `e_whole` is, nor where in 가상시 the complex after it is.
            "e_whole 9911010300 ...",
            "e_whole_1 9911010300",
            "f_two_towns 9912025000 ...",
            // Its own words say which 리 of 갑읍; its part adds the 을면 it leaves out.
            "g_exact 9912025021 9912031000",
            "g_exact_1 9912025000 9912031000",
            // Its boundary only brushes 세동, takes a quarter of 네동, and its address is not read.
            "h_drawn 9911010200* 9911010100* 9911010400*",
            // Of its parts one has a boundary: the other's words are read, not its own.
            "i_by_parts 9911010300* 9912025021",
            "i_by_parts_1 9911010300*",
            "i_by_parts_2 9912025021",
        ]
    );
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
    Ok(())
}

#[test]
fn a_part_is_any_first_digits_a_code_has() {
    assert_eq!(in_part("code", "99"), "starts_with(code, '99')");
    assert_eq!(in_part("code", "a'b"), "starts_with(code, 'a''b')");
}

#[test]
fn a_scope_is_sorted_two_digit_sido() -> anyhow::Result<()> {
    assert_eq!(scope_from("SIDO", Some(" 99, 98,99 "))?, ["98", "99"]);
    assert!(scope_from("SIDO", None)?.is_empty());
    assert!(scope_from("SIDO", Some("9a")).is_err());
    Ok(())
}

#[test]
fn the_contract_reads() -> anyhow::Result<()> {
    let contract = index_contract()?;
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
