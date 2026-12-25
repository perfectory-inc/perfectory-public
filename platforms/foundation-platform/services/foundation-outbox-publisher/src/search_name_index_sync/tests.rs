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
                "('parcel', '99', '{id}', '{code}', '{from}', {}, 'synthetic-release', TIMESTAMP '2099-01-01')",
                to.map_or_else(|| "NULL".to_owned(), |to| format!("'{to}'"))
            )
        })
        .collect();
    connection.execute_batch(&format!(
        "CREATE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, \
           code VARCHAR, valid_from VARCHAR, valid_to VARCHAR, release_id VARCHAR, \
           published_at_utc TIMESTAMP); \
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
           row_digest VARCHAR, version_seq BIGINT, row_state VARCHAR); \
         INSERT INTO copy_registry VALUES \
           ('parcel', '99', 'p1', 'current', '9999910101100010000', NULL, 'r1', TIMESTAMP '2099-01-01', 'a', 1, NULL), \
           ('parcel', '99', 'p1', 'current', '9999910101100020000', NULL, 'r2', TIMESTAMP '2099-01-02', 'b', 2, NULL), \
           ('parcel', '99', 'p2', 'redirected', NULL, 'p1', 'r2', TIMESTAMP '2099-01-02', 'c', 2, NULL), \
           ('admin', 'national', 'd1', 'current', '9999910100', NULL, 'r1', TIMESTAMP '2099-01-01', 'd', 1, NULL);",
    )?;
    rank_registry(&connection, &index_contract()?.parcels)?;
    let rows = |sql: &str| -> anyhow::Result<Vec<String>> {
        Ok(connection
            .prepare(sql)?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?)
    };
    assert_eq!(
        rows("SELECT pnu || ' ' || place_id FROM copy_parcel_codes")?,
        ["9999910101100020000 p1"],
        "the newest code of a current parcel alone, and no 읍면동 place"
    );
    assert_eq!(
        rows("SELECT place_id || ' ' || scope || ' ' || status FROM copy_place_current ORDER BY place_id")?,
        ["d1 national current", "p1 99 current", "p2 99 redirected"]
    );
    Ok(())
}

#[test]
fn a_parcel_is_copied_with_its_newest_point_or_none() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE copy_parcel_codes (pnu VARCHAR, place_id VARCHAR); \
         INSERT INTO copy_parcel_codes VALUES ('9999910101100020000', 'p2'), \
           ('9999910101100010000', 'p1'), ('9999920101100030000', 'p3'); \
         CREATE TABLE markers (pnu VARCHAR, marker_lon DOUBLE, marker_lat DOUBLE, marker_rule VARCHAR, \
           row_digest VARCHAR, source_snapshot_id VARCHAR, published_at_utc TIMESTAMP, version_seq BIGINT, \
           row_state VARCHAR); \
         INSERT INTO markers VALUES \
           ('9999910101100010000', 127.1231, 36.1231, 'r', 'a', 's', TIMESTAMP '2099-01-01', 1, NULL), \
           ('9999910101100010000', 127.12345678, 36.1235, 'r', 'b', 's', TIMESTAMP '2099-01-02', 2, NULL), \
           ('9999910101100020000', 127.1233, 36.1233, 'r', 'c', 's', TIMESTAMP '2099-01-01', 1, NULL), \
           ('9999910101100020000', NULL, NULL, 'r', 'c', 's', TIMESTAMP '2099-01-02', 2, 'removed');",
    )?;
    write_parcels(
        &connection,
        "parcels",
        &index_contract()?.parcels.markers,
        "markers",
        &["99".to_owned()],
    )?;
    let copied = connection
        .prepare("SELECT concat_ws(' ', place_id, lat, lon) FROM parcels ORDER BY rowid")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        copied,
        ["p1 36.1235 127.123457", "p2", "p3"],
        "in code order: the newest point, none for a parcel without one or whose point was removed"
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

#[test]
fn a_complex_stands_in_the_dongs_of_its_parcels_but_a_sliver() -> anyhow::Result<()> {
    let square = |west: f64, east: f64| {
        polygon(&[&[
            (west, 36.1230),
            (east, 36.1230),
            (east, 36.1239),
            (west, 36.1239),
            (west, 36.1230),
        ]])
    };
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "INSTALL spatial; LOAD spatial; \
         CREATE TEMP TABLE complex_shapes (complex_id VARCHAR, wkb BLOB); \
         CREATE TABLE parcels AS \
           SELECT '99999101011' || lpad(CAST(i AS VARCHAR), 8, '0') AS pnu, 127.1231 AS lon, 36.1235 AS lat \
             FROM range(11) r(i) \
           UNION ALL SELECT '9999910102100000001', 127.1232, 36.1235 \
           UNION ALL SELECT '9999910102100000002', 127.1238, 36.1235 \
           UNION ALL SELECT '9999910102100000003', NULL, NULL;",
    )?;
    connection.execute(
        "INSERT INTO complex_shapes VALUES ('c1', ?), ('c2', ?)",
        foundation_publisher_silver::duckdb::params![
            square(127.1230, 127.1235)?,
            square(127.1235, 127.1239)?
        ],
    )?;
    complexes::write_regions(&connection, "regions", "parcels")?;
    let regions = connection
        .prepare("SELECT concat_ws(' ', complex_id, code, parcels) FROM regions")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        regions,
        ["c1 9999910101 11", "c2 9999910102 1"],
        "one parcel beside eleven is the neighbour's; alone it is the complex's"
    );
    Ok(())
}

#[test]
fn a_deal_is_copied_by_its_newest_word_under_the_dong_in_force() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = Connection::open_in_memory()?;
    let columns = table_contract(&contract.deals.source)?
        .columns
        .iter()
        .map(|column| match column.name {
            "deal_date" => "deal_date DATE".to_owned(),
            "deal_amount_10k_krw" => "deal_amount_10k_krw BIGINT".to_owned(),
            "cancelled" => "cancelled BOOLEAN".to_owned(),
            name => format!("{name} VARCHAR"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE TABLE deals ({columns}); \
         INSERT INTO deals (dataset_slug, deal_ym, row_key, legal_dong_code, deal_date, deal_amount_10k_krw, \
                            cancelled, source_snapshot_id, ingested_at_utc, row_state) VALUES \
           ('{slug}', '209901', 'a', '9999910101', '2099-01-02', 100, false, '1', '2099-01-01', NULL), \
           ('{slug}', '209901', 'b', '9999920100', '2099-01-03', 200, false, '1', '2099-01-01', NULL), \
           ('{slug}', '209901', 'c', '9999910101', '2099-01-04', 300, false, '1', '2099-01-01', NULL), \
           ('{slug}', '209901', 'c', '9999910101', '2099-01-04', 300, true, '2', '2099-01-02', NULL), \
           ('{slug}', '209901', 'd', '9999910101', '2099-01-05', 400, false, '1', '2099-01-01', NULL), \
           ('{slug}', '209901', 'd', '9999910101', '2099-01-05', 400, false, '2', '2099-01-02', 'removed'), \
           ('another', '209901', 'e', '9999910101', '2099-01-06', 500, false, '1', '2099-01-01', NULL); \
         CREATE TABLE moves AS SELECT * FROM (VALUES \
           ('9999920100', '9999910101', 'current'), ('9999910101', NULL, 'split')) AS t(code, current_code, status);",
        slug = contract.deals.dataset_slug,
    ))?;
    deals::write(
        &connection,
        &contract.deals,
        "deals",
        "moves",
        "current",
        "copied",
    )?;
    let copied = connection
        .prepare("SELECT concat_ws(' ', code, deal_amount_10k_krw) FROM copied")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        copied,
        ["9999910101 200", "9999910101 100"],
        "a cancelled, a removed and another data set's deal are not copied"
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
        deals: 7,
        ..held.heads
    };
    assert_ne!(held.heads, now);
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
            '9999900000', NULL, NULL, NULL, NULL, 2, NULL);",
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
    Ok(())
}
