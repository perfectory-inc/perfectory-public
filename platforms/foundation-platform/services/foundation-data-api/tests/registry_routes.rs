//! The place, lookup, region and queryables routes over a registry copy as the init leaves it
//! (synthetic codes only).

use std::{
    error::Error,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use foundation_data_api::{router, AppState, DataApiSettings};
use tower::ServiceExt as _;

type Outcome = Result<(), Box<dyn Error>>;

/// A copy with two dongs and three parcels of the synthetic 시도 99: p1 current, p2 renumbered from
/// an earlier code, p3 an interim id redirected to p1 (the rule names p1 for its code), p4 split
/// away (its code keeps its closed place); region 9999920000 renumbered into 9999910000.
fn service() -> Result<(Router, tempfile::TempDir), Box<dyn Error>> {
    service_with("")
}

/// [`service`], the copy changed by `more` before it is opened.
fn service_with(more: &str) -> Result<(Router, tempfile::TempDir), Box<dyn Error>> {
    let (state, dir) = state_with(more)?;
    Ok((router(state), dir))
}

fn state_with(more: &str) -> Result<(AppState, tempfile::TempDir), Box<dyn Error>> {
    state_over(more, None)
}

/// [`state_with`], the parcels' documents read from `documents_url`.
fn state_over(
    more: &str,
    documents_url: Option<String>,
) -> Result<(AppState, tempfile::TempDir), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("search.key"), "synthetic")?;
    std::fs::write(dir.path().join("said-names.json"), r#"{"names": {}}"#)?;
    write_copy(&dir.path().join("parcels.duckdb"), more)?;
    Ok((AppState::open(&settings_of(&dir, documents_url))?, dir))
}

fn settings_of(dir: &tempfile::TempDir, documents_url: Option<String>) -> DataApiSettings {
    DataApiSettings {
        listen: "127.0.0.1:0".to_owned(),
        search_url: "http://127.0.0.1:9".to_owned(),
        serving_dir: dir.path().to_string_lossy().into_owned(),
        copy_store: None,
        copy_region: None,
        copy_prefix: None,
        sido: Vec::new(),
        documents_url,
        release: Some("r1".to_owned()),
    }
}

/// The record a copy comes with, beside it: `sha256` is what the service knows its bytes by.
fn write_record(copy: &std::path::Path, sha256: &str) -> Outcome {
    let record = serde_json::json!({"key": sha256, "sha256": sha256, "bytes": 1, "previous": null});
    std::fs::write(copy.with_extension("json"), record.to_string())?;
    Ok(())
}

fn write_copy(path: &std::path::Path, more: &str) -> Outcome {
    let copy = duckdb::Connection::open(path)?;
    copy.execute_batch(
        "CREATE TABLE parcel_codes AS SELECT * FROM (VALUES \
           ('9999910101100010000', 'p1', NULL::DOUBLE, NULL::DOUBLE), \
           ('9999910101100020000', 'p2', 36.1235::DOUBLE, 127.1235::DOUBLE)) AS t(pnu, place_id, lat, lon); \
         CREATE TABLE place_current AS SELECT * FROM (VALUES \
           ('parcel', '99', 'p1', 'current', '9999910101100010000', NULL, 3), \
           ('parcel', '99', 'p2', 'current', '9999910101100020000', NULL, 2), \
           ('parcel', '99', 'p3', 'redirected', NULL, 'p1', 4)) \
           AS t(unit, scope, place_id, status, current_code, redirect_to, version_seq); \
         CREATE TABLE place_versions AS SELECT * FROM (VALUES \
           ('parcel', '99', 'p1', 3, 'current', '9999910101100010000', NULL, 'r1', '2026-12-01T00:00:00Z', false), \
           ('parcel', '99', 'p2', 1, 'current', '9999910101100090000', NULL, 'r1', '2026-12-01T00:00:00Z', false), \
           ('parcel', '99', 'p2', 2, 'current', '9999910101100020000', NULL, 'r2', '2026-12-02T00:00:00Z', false), \
           ('parcel', '99', 'p3', 1, 'current', '9999910101100030000', NULL, 'r1', '2026-12-01T00:00:00Z', false), \
           ('parcel', '99', 'p3', 4, 'redirected', NULL, 'p1', 'r2', '2026-12-02T00:00:00Z', false)) \
           AS t(unit, scope, place_id, version_seq, status, current_code, redirect_to, release_id, published_at, removed); \
         CREATE TABLE place_of_code AS SELECT * FROM (VALUES \
           ('9999910101100010000', 'p1', '99999', NULL), \
           ('9999910101100020000', 'p2', '99999', NULL), \
           ('9999910101100030000', 'p1', '99999', NULL), \
           ('9999910101100050000', 'p4', '99999', '2025-06-01'), \
           ('9999910101100090000', 'p2', '99999', '2024-01-01')) \
           AS t(pnu, place_id, place_unit, place_code_until); \
         CREATE TABLE other_codes AS SELECT * FROM (VALUES \
           ('9999920000', '9999910000'), ('9999950101', '9999910101'), ('9999960101', '9999910101')) \
           AS t(code, held); \
         CREATE TABLE region_moves AS SELECT * FROM (VALUES \
           ('9999920000', '9999910000', 'current'), ('9999930000', NULL, 'split'), \
           ('9999940001', '9999910001', 'current'), ('9999940002', '9999910001', 'current')) \
           AS t(code, current_code, status); \
         CREATE TABLE regions AS SELECT * FROM (VALUES \
           ('9900000000', '가상도', '가상도', 36.1235, 127.1235), \
           ('9999900000', '가상시', '가상도 가상시', 36.1235, 127.1235), \
           ('9999910000', '가동', '가상도 가상시 가동', NULL, NULL), \
           ('9999910001', '가리', '가상도 가상시 가동 가리', NULL, NULL)) \
           AS t(code, name, full_name, lat, lon);",
    )?;
    copy.execute_batch(
        "CREATE TABLE road_addresses AS SELECT * FROM (VALUES \
           ('99999', '가상로', 1, 0, false, '9999910101100010000', 'p1')) \
           AS t(sigungu, road_name, main_no, sub_no, underground, pnu, place_id); \
         CREATE TABLE complex_edges AS SELECT * FROM (VALUES \
           ('c1', 127.1234::DOUBLE, 36.1234::DOUBLE, 127.1234::DOUBLE, 36.1236::DOUBLE), \
           ('c1', 127.1236::DOUBLE, 36.1234::DOUBLE, 127.1236::DOUBLE, 36.1236::DOUBLE), \
           ('c2', 127.1236::DOUBLE, 36.1234::DOUBLE, 127.1236::DOUBLE, 36.1236::DOUBLE), \
           ('c2', 127.1238::DOUBLE, 36.1234::DOUBLE, 127.1238::DOUBLE, 36.1236::DOUBLE)) \
           AS t(complex_id, x1, y1, x2, y2);",
    )?;
    copy.execute_batch(more)?;
    Ok(())
}

async fn get(
    app: &Router,
    uri: &str,
) -> Result<(StatusCode, Option<String>, serde_json::Value), Box<dyn Error>> {
    let response = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty())?)
        .await?;
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().map(str::to_owned))
        .transpose()?;
    let body = to_bytes(response.into_body(), 1 << 20).await?;
    let json = if body.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&body)?
    };
    Ok((status, location, json))
}

#[tokio::test]
async fn a_place_answers_with_its_code_history_and_its_document() -> Outcome {
    let (app, _dir) = service()?;
    let (status, _, place) = get(&app, "/v1/places/p2").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(place["current_code"], "9999910101100020000");
    let codes: Vec<&str> = place["history"]
        .as_array()
        .ok_or("no history")?
        .iter()
        .filter_map(|version| version["code"].as_str())
        .collect();
    assert_eq!(codes, ["9999910101100090000", "9999910101100020000"]);
    assert!(place["document"]
        .as_str()
        .ok_or("no document")?
        .ends_with("/9999910101100020000"));
    assert_eq!(
        (&place["lat"], &place["lon"]),
        (&serde_json::json!(36.1235), &serde_json::json!(127.1235))
    );
    let (_, _, pointless) = get(&app, "/v1/places/p1").await?;
    assert!(pointless["lat"].is_null() && pointless["lon"].is_null());
    let (status, _, redirected) = get(&app, "/v1/places/p3").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(redirected["redirect_to"], "p1");
    assert!(redirected["document"].is_null());
    assert!(redirected["lat"].is_null());
    assert_eq!(get(&app, "/v1/places/none").await?.0, StatusCode::NOT_FOUND);
    Ok(())
}

/// The spot of a parcel that ended has a parcel today, and one that stands is on its own; a copy written before the
/// column answers for those that stand.
#[tokio::test]
async fn every_parcel_place_names_the_one_standing_on_its_spot() -> Outcome {
    for (more, ended) in [
        (
            "INSERT INTO place_current VALUES ('parcel', '99', 'p4', 'historic', NULL, NULL, 5), \
               ('parcel', '99', 'p5', 'redirected', NULL, 'p4', 5);",
            serde_json::Value::Null,
        ),
        (
            "ALTER TABLE place_current ADD COLUMN now_at VARCHAR; \
             INSERT INTO place_current VALUES ('parcel', '99', 'p4', 'historic', NULL, NULL, 5, 'p2'), \
               ('parcel', '99', 'p5', 'redirected', NULL, 'p4', 5, NULL);",
            "p2".into(),
        ),
    ] {
        let (state, _dir) = state_over(more, None)?;
        let app = router(state);
        for (place, there) in [
            ("p1", "p1".into()),
            ("p3", "p1".into()),
            ("p4", ended.clone()),
            ("p5", ended.clone()),
        ] {
            let (_, _, answer) = get(&app, &format!("/v1/places/{place}")).await?;
            assert_eq!(answer["now_at"], there, "{place}: {answer}");
        }
    }
    Ok(())
}

/// `p2` stands inside c1; c2 lies beside it. `more` changes the copy.
async fn complex_of_p2(more: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let (app, _dir) = service_with(more)?;
    let (status, _, place) = get(&app, "/v1/places/p2").await?;
    assert_eq!(status, StatusCode::OK);
    Ok(place["enclosing_complex_id"].clone())
}

#[tokio::test]
async fn a_place_names_the_one_complex_its_point_lies_in() -> Outcome {
    let none = serde_json::Value::Null;
    assert_eq!(complex_of_p2("").await?, "c1");
    let on_the_shared_line = "UPDATE parcel_codes SET lon = 127.1236 WHERE place_id = 'p2';";
    assert_eq!(complex_of_p2(on_the_shared_line).await?, "c2");
    let in_neither = "UPDATE parcel_codes SET lon = 127.1239 WHERE place_id = 'p2';";
    assert_eq!(complex_of_p2(in_neither).await?, none);
    let in_two = "INSERT INTO complex_edges SELECT 'c3', x1, y1, x2, y2 FROM complex_edges WHERE complex_id = 'c1';";
    assert_eq!(complex_of_p2(in_two).await?, none);
    let without_a_point = "UPDATE parcel_codes SET lat = NULL, lon = NULL;";
    assert_eq!(complex_of_p2(without_a_point).await?, none);
    // The service is deployed before the copy is written with the edges.
    assert_eq!(complex_of_p2("DROP TABLE complex_edges;").await?, none);
    Ok(())
}

#[tokio::test]
async fn the_factories_are_points_in_the_order_of_their_industries() -> Outcome {
    let (state, dir) = state_with("")?;
    let missing = get(&router(state), "/v1/factories/points").await?.0;
    assert_eq!(missing, StatusCode::SERVICE_UNAVAILABLE);
    duckdb::Connection::open(dir.path().join("factory-points.duckdb"))?.execute_batch(
        "CREATE TABLE factory_points AS SELECT industry, pnu, 36.1235::DOUBLE AS lat, 127.1235::DOUBLE AS lon, \
             size::TINYINT AS size, in_complex, factories::INTEGER AS factories FROM (VALUES \
             ('29293', '9999910101100010000', 2, true, 3), (NULL, '9999910101100020000', 0, false, 1), \
             ('10111', '9999910101100020000', 1, false, 1), ('10111', '9999910101100010000', 1, false, 2)) \
             AS t(industry, pnu, size, in_complex, factories); \
         CREATE TABLE factory_regions AS SELECT code, unknown_industry::INTEGER AS unknown_industry, \
             unplaced::INTEGER AS unplaced FROM (VALUES \
             ('9999910000', 1, 2), ('9999910001', 3, 4), ('9999900000', 5, 6), (NULL, 7, 8)) \
             AS t(code, unknown_industry, unplaced);",
    )?;
    let app = router(AppState::open(&settings_of(&dir, None))?);
    let (status, _, points) = get(&app, "/v1/factories/points").await?;
    assert_eq!(status, StatusCode::OK);
    let names: Vec<_> = points["industries"]
        .as_array()
        .ok_or("no industries")?
        .iter()
        .map(|industry| industry["code"].clone())
        .collect();
    assert_eq!(names, ["10111", "29293"]);
    assert_eq!(points["industry"], serde_json::json!([-1, 0, 0, 1]));
    assert_eq!(points["count"], serde_json::json!([1, 2, 1, 3]));
    assert_eq!(points["size"], serde_json::json!([0, 1, 1, 2]));
    assert_eq!(
        points["in_complex"],
        serde_json::json!([false, false, false, true])
    );

    let counts = |answer: &serde_json::Value| -> Vec<String> {
        answer["regions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|region| {
                format!(
                    "{} {} {}",
                    region["code"],
                    region["unknown_industry_factory_count"],
                    region["unplaced_factory_count"]
                )
            })
            .collect()
    };
    let (_, _, sigungus) = get(&app, "/v1/industries/regions?level=sigungu").await?;
    assert_eq!(counts(&sigungus), ["\"99999\" 9 12"]);
    assert_eq!(sigungus["no_region_factory_count"], 8);
    let (_, _, dongs) = get(&app, "/v1/industries/regions?level=dong&under=99999").await?;
    assert_eq!(counts(&dongs), ["\"99999100\" 4 6"]);
    // The 시군구 is all their address says.
    assert_eq!(dongs["no_region_factory_count"], 6);
    for refused in [
        "level=dong",
        "level=sigungu&under=99999",
        "level=ri",
        "level=dong&under=9999",
    ] {
        let uri = format!("/v1/industries/regions?{refused}");
        assert_eq!(
            get(&app, &uri).await?.0,
            StatusCode::BAD_REQUEST,
            "{refused}"
        );
    }
    let (_, _, industries) = get(&app, "/v1/industries").await?;
    assert_eq!(industries["popular"][0]["term"], "도금");
    assert_eq!(industries["divisions"][0]["code"], "01");
    assert_eq!(industries["divisions"][0]["industries"][0]["code"], "01110");
    Ok(())
}

/// Leaves the deals of `parts` (a name, the rows of its table) in the service's directory `dir`, as the init does.
fn write_deals(dir: &std::path::Path, parts: &[(&str, &str)]) -> Outcome {
    let dir = dir.join("deals-by-year");
    std::fs::create_dir_all(&dir)?;
    let mut record = serde_json::Map::new();
    for (part, rows) in parts {
        let table = part.split_once('-').map_or(*part, |(table, _)| table);
        let connection = duckdb::Connection::open(dir.join(format!("{part}.part")))?;
        let sql = match table {
            "placed" => placed_sql(rows),
            "mapped" => mapped_sql(rows),
            _ => year_sql(table, rows),
        };
        connection.execute_batch(&sql)?;
        let file = serde_json::json!({"key": part, "sha256": part, "bytes": 1, "previous": null});
        record.insert((*part).to_owned(), file);
    }
    std::fs::write(
        dir.join("parts.json"),
        serde_json::json!({ "parts": record }).to_string(),
    )?;
    Ok(())
}

/// The columns the deals' lane works out of a deal, as SQL: the place of its zoning's group is `zone`.
fn told(zone: usize) -> String {
    let price = include_str!("../../../config/deal-price.sql");
    format!(
        "{zone} AS zone, {}",
        price.replace("@land@", "kind = 'land'")
    )
}

/// The deals of one kind's file.
fn year_sql(table: &str, rows: &str) -> String {
    format!(
        "CREATE TABLE {table} AS SELECT code AS legal_dong_code, CAST(day AS DATE) AS deal_date, \
                price::BIGINT AS deal_amount_10k_krw, area::DOUBLE AS land_area_m2, floor_area::DOUBLE AS building_area_m2, \
                CASE WHEN area IS NULL THEN '집합' WHEN floor_area IS NOT NULL THEN '일반' END AS building_type, NULL::VARCHAR AS building_use, \
                '계획관리지역' AS land_use, \
                NULL::VARCHAR AS jimok, NULL::INTEGER AS build_year, NULL::VARCHAR AS floor, jibun::VARCHAR AS jibun_raw, \
                NULL::VARCHAR AS share_dealing_type, {} \
             FROM (VALUES {rows}) AS t(code, day, price, area, floor_area, jibun), (SELECT '{table}' AS kind);",
        told(1)
    )
}

/// The deals on their parcels, in the square (13977, 6426) of the map or the one east of it.
fn mapped_sql(rows: &str) -> String {
    format!(
        "CREATE TABLE mapped AS SELECT kind, pnu, 'p-' || right(pnu, 5) AS place_id, code AS legal_dong_code, CAST(day AS DATE) AS deal_date, \
                price::BIGINT AS deal_amount_10k_krw, area::DOUBLE AS land_area_m2, floor_area::DOUBLE AS building_area_m2, \
                type::VARCHAR AS building_type, share::VARCHAR AS share_dealing_type, 36.1235::DOUBLE AS lat, 127.1235::DOUBLE AS lon, \
                13977 + east AS x, 6426 AS y, {} \
             FROM (VALUES {rows}) AS t(kind, pnu, code, day, price, area, floor_area, type, share, east);",
        told(7)
    )
}

/// The deals on parcels inside a complex: a kind, a price, how many places it may have been, and the parcels of those in a
/// complex as (the place, its parcels, the longitude, whether the government's record says 산업단지). A factory's is in the
/// next 동.
fn placed_sql(rows: &str) -> String {
    format!(
        "CREATE TABLE placed AS SELECT kind, \
            CASE kind WHEN 'factory' THEN '9999910101' ELSE '9999910001' END AS legal_dong_code, DATE '2099-01-01' + price::INTEGER AS deal_date, \
            price::BIGINT AS deal_amount_10k_krw, 1::DOUBLE AS land_area_m2, NULL::DOUBLE AS building_area_m2, \
            NULL::VARCHAR AS building_type, NULL::VARCHAR AS building_use, NULL::VARCHAR AS land_use, \
            NULL::VARCHAR AS jimok, NULL::INTEGER AS build_year, NULL::VARCHAR AS floor, '9*' AS jibun_raw, \
            NULL::VARCHAR AS share_dealing_type, candidates::INTEGER AS candidates, \
            list_transform(spots, lambda s: {{'candidate': s[1]::INTEGER, 'lots': s[2]::INTEGER, 'lat': 36.1235::DOUBLE, \
                                             'lon': s[3]::DOUBLE, 'official': s[4] = 1}}) AS spots, {} \
         FROM (VALUES {rows}) AS t(kind, price, candidates, spots);",
        told(7)
    )
}

#[tokio::test]
async fn the_dongs_a_complex_stands_in_say_how_they_are_known() -> Outcome {
    let (_, dir) = state_with(
        "CREATE TABLE complex_regions AS SELECT * FROM (VALUES \
           ('c1', '9999910001', false, true), ('c2', '9999910000', false, false), ('c3', '9999940000', true, false)) \
           AS t(complex_id, code, partial, drawn);",
    )?;
    write_deals(
        dir.path(),
        &[
            ("commercial-2099", "('9999910001', '2099-01-01', 7, NULL, 1, '9*')"),
            ("land-2099", "('9999910001', '2099-01-01', 9, 1, NULL, '9*')"),
            (
                "factory-2099",
                "('9999910000', '2099-02-01', 3, 1, 1, '9*'), ('9999910001', '2099-03-01', 5, 1, 1, '9*'), \
                 ('9999950000', '2099-05-01', 8, 1, 1, '9*')",
            ),
        ],
    )?;
    let app = router(AppState::open(&settings_of(&dir, None))?);
    let ask = async |asked: &str| -> Result<serde_json::Value, Box<dyn Error>> {
        let (status, _, answer) = get(&app, &format!("/v1/deals?kind=factory&{asked}")).await?;
        assert_eq!(status, StatusCode::OK, "{asked}");
        Ok(answer)
    };
    let both = ask("complex_ids=c1,c2").await?;
    assert_eq!(
        both["regions"],
        serde_json::json!([
            {"legal_dong_code": "9999910001", "name": "가리", "full_name": "가상도 가상시 가동 가리",
             "chosen_by": "boundary"},
            {"legal_dong_code": "9999910000", "name": "가동", "full_name": "가상도 가상시 가동",
             "chosen_by": "official_source"}
        ])
    );
    let one = ask("complex_ids=c1").await?;
    let whole = ask("complex_ids=c2").await?;
    assert_eq!(one["years"][0]["deal_count"], 1);
    assert_eq!(whole["years"][0]["deal_count"], 2);
    assert_eq!(whole["years"], both["years"], "a 읍 is all its 리");
    // Its 법정동 is known and no deal was reported there, which is not a 법정동 nobody knows.
    let no_deal = ask("complex_ids=c3").await?;
    assert_eq!(no_deal["regions"].as_array().map(Vec::len), Some(1));
    assert_eq!(no_deal["years"], serde_json::json!([]));
    // The copy says so, or one of those asked for has no 법정동.
    let some = ask("complex_ids=c1,none").await?;
    assert_eq!(some["regions"], one["regions"]);
    assert_eq!(
        [&one, &both, &no_deal, &some].map(|answer| &answer["regions_partial"]),
        [false, false, true, true]
    );
    for nowhere in ["complex_ids=none", "legal_dong_code=9999960000"] {
        let answer = ask(nowhere).await?;
        assert_eq!(answer["regions_partial"], false, "{nowhere}");
        for part in ["regions", "years", "deals"] {
            assert_eq!(answer[part], serde_json::json!([]), "{nowhere}");
        }
    }
    Ok(())
}

/// c1 lies about 127.1235 and c2 about 127.1237, side by side.
#[tokio::test]
async fn a_deal_is_inside_a_complex_when_every_parcel_it_may_be_on_is() -> Outcome {
    let (_, dir) = state_with(
        "CREATE TABLE complex_regions AS SELECT * FROM (VALUES ('c1', '9999910001', false, true)) \
           AS t(complex_id, code, partial, drawn);",
    )?;
    let year = (
        "land-2099",
        "('9999910001', '2099-01-01', 2, 1, NULL, '9*')",
    );
    let years = |parts: &[(&str, &str)]| {
        let kinds = [
            (
                "commercial-2099",
                "('9999910001', '2099-01-01', 7, NULL, 1, '9*')",
            ),
            (
                "factory-2099",
                "('9999910001', '2099-01-01', 8, 1, 1, '9*'), ('9999910101', '2099-01-01', 90, 1, 1, '9*')",
            ),
            year,
        ];
        write_deals(dir.path(), &[&kinds[..], parts].concat())
    };
    years(&[])?;
    let before = router(AppState::open(&settings_of(&dir, None))?);
    let (status, _, not_yet) = get(&before, "/v1/deals?kind=land&complex_ids=c1").await?;
    assert_eq!(status, StatusCode::OK, "before the part is written");
    assert_eq!(not_yet["inside"], serde_json::Value::Null);

    std::fs::remove_dir_all(dir.path().join("deals-by-year"))?;
    years(&[(
        "placed",
        "('land', 10, 1, [[1, 1, 127.1235, 1]]), \
         ('land', 20, 2, [[1, 1, 127.1235, 1], [2, 1, 127.12351, 1]]), \
         ('land', 30, 2, [[1, 1, 127.1235, 1], [2, 1, 127.1237, 1]]), \
         ('land', 40, 1, [[1, 1, 127.12352, 0]]), \
         ('land', 50, 1, [[1, 2, 127.1235, 1]]), \
         ('land', 60, 3, [[1, 1, 127.1235, 1], [2, 1, 127.12351, 1]]), \
         ('land', 70, 1, [[1, 1, 127.1237, 1]]), \
         ('land', 80, NULL, [[1, 1, 127.1235, 1]]), \
         ('factory', 90, 1, [[1, 1, 127.1235, 1]])",
    )])?;
    let app = router(AppState::open(&settings_of(&dir, None))?);
    for (asked, prices, boundary_only, unknown, undrawn) in [
        // Of 30 one parcel is in the next complex, of 50 the other parcel and of 60 the third place are in none, and
        // where 80 may be is not known.
        ("land&complex_ids=c1", vec![20, 10], 1, 4, vec![]),
        (
            "land&complex_ids=c1,c2,c9",
            vec![70, 30, 20, 10],
            1,
            3,
            vec!["c9"],
        ),
        ("factory&complex_ids=c1", vec![90], 0, 0, vec![]),
    ] {
        let (_, _, answer) = get(&app, &format!("/v1/deals?kind={asked}")).await?;
        let inside = &answer["inside"];
        let listed: Vec<i64> = inside["deals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|deal| deal["deal_amount_10k_krw"].as_i64())
            .collect();
        assert_eq!(listed, prices, "{asked}");
        assert_eq!(
            [
                &inside["deal_count"],
                &inside["years"][0]["deal_count"],
                &inside["boundary_only_count"],
                &inside["unknown_place_count"],
            ],
            [prices.len(), prices.len(), boundary_only, unknown],
            "{asked}"
        );
        assert_eq!(
            inside["undrawn_complex_ids"],
            serde_json::json!(undrawn),
            "{asked}"
        );
        let regions: Vec<_> = answer["regions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|region| [&region["legal_dong_code"], &region["chosen_by"]])
            .collect();
        assert_eq!(
            serde_json::json!(regions),
            serde_json::json!([["9999910001", "boundary"], ["9999910101", "inside_deals"]]),
            "the 동 of a deal inside is counted whatever the kind: {asked}"
        );
    }
    let (_, _, answer) = get(&app, "/v1/deals?kind=factory&complex_ids=c1").await?;
    assert_eq!(answer["years"][0]["deal_count"], 2);
    let (_, _, answer) = get(&app, "/v1/deals?kind=land&complex_ids=c1&zone=other").await?;
    assert_eq!(answer["inside"]["deal_count"], 2, "none names a zoning");
    let (_, _, answer) = get(&app, "/v1/deals?kind=land&complex_ids=c1&zone=industrial").await?;
    assert_eq!(answer["inside"]["deal_count"], 0);
    assert_eq!(answer["inside"]["unknown_place_count"], 0);
    for no_boundary in ["complex_ids=c9", "legal_dong_code=9999910001"] {
        let (_, _, answer) = get(&app, &format!("/v1/deals?kind=land&{no_boundary}")).await?;
        assert_eq!(answer["inside"], serde_json::Value::Null, "{no_boundary}");
    }
    Ok(())
}

/// A unit is priced over its own area, anything else over its land, the deals and the year alike.
fn priced_by_what_was_sold(kind: &str, answer: &serde_json::Value) {
    let (sold, basis) = if kind == "commercial" {
        ("unit", "building")
    } else {
        ("whole", "land")
    };
    let (deal, year) = (&answer["deals"][0], &answer["years"][0]);
    assert_eq!(
        (&deal["sold"], &deal["price_basis"]),
        (&sold.into(), &basis.into())
    );
    assert_eq!(
        deal["price_10k_krw_per_m2"].as_f64(),
        deal["deal_amount_10k_krw"].as_f64(),
        "{kind}"
    );
    assert_eq!(
        year[format!("{sold}_price")]["deal_count"],
        year["deal_count"],
        "{kind}"
    );
    let by_building = &year["whole_price_by_building"];
    assert_eq!(
        (&by_building["basis"], &by_building["deal_count"]),
        (&"building".into(), &i64::from(kind == "factory").into()),
        "neither a unit nor land is a building sold whole: {kind}"
    );
}

#[tokio::test]
async fn deals_of_a_kind_are_every_one_of_the_dong_or_the_complex() -> Outcome {
    let (_, dir) = state_with(
        "CREATE TABLE complex_regions AS SELECT * FROM (VALUES ('c1', '9999910001', false, true)) \
           AS t(complex_id, code, partial, drawn);",
    )?;
    let before = router(AppState::open(&settings_of(&dir, None))?);
    let (status, ..) = get(&before, "/v1/deals?kind=land&complex_ids=c1").await?;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "no files yet is not no deals"
    );

    write_deals(
        dir.path(),
        &[
            ("commercial-2099", "('9999910001', '2099-01-01', 7, NULL, 1, '9*')"),
            ("factory-2099", "('9999910001', '2099-01-01', 8, 1, 1, '9*')"),
            (
                "land-2098",
                "('9999910000', '2098-01-01', 1, 1, NULL, '1'), ('9999950000', '2098-01-01', 9, 1, NULL, '1')",
            ),
            (
                "land-2099",
                "('9999910001', '2099-01-01', 2, 1, NULL, '9*'), ('9999910001', '2099-01-02', 3, 1, NULL, NULL), \
                 ('9999920000', '2099-01-03', 4, 1, NULL, '1')",
            ),
        ],
    )?;
    let app = router(AppState::open(&settings_of(&dir, None))?);
    let prices = |answer: &serde_json::Value| -> Vec<i64> {
        let deals = answer["deals"].as_array();
        deals
            .into_iter()
            .flatten()
            .filter_map(|deal| deal["deal_amount_10k_krw"].as_i64())
            .collect()
    };
    let counts = |answer: &serde_json::Value| -> Vec<(i64, i64)> {
        let years = answer["years"].as_array();
        years
            .into_iter()
            .flatten()
            .filter_map(|year| Some((year["year"].as_i64()?, year["deal_count"].as_i64()?)))
            .collect()
    };
    let (_, _, town) = get(&app, "/v1/deals?kind=land&legal_dong_code=9999910000").await?;
    assert_eq!(town["kind"], "land");
    assert_eq!(town["regions"][0]["chosen_by"], "request");
    assert_eq!(
        counts(&town),
        [(2098, 1), (2099, 3)],
        "a 읍 is all its 리, the masked and the unknown lot count, and so does a code that became it"
    );
    assert_eq!(prices(&town), [4, 3, 2, 1]);
    assert_eq!(town["deals"][0]["legal_dong_code"], "9999910000");
    let (_, _, by_former_code) =
        get(&app, "/v1/deals?kind=land&legal_dong_code=9999920000").await?;
    assert_eq!(
        by_former_code, town,
        "asked for by the code it had, a 법정동 answers the same"
    );
    let (_, _, year) = get(
        &app,
        "/v1/deals?kind=land&legal_dong_code=9999910000&year=2098",
    )
    .await?;
    assert_eq!((prices(&year), counts(&year)), (vec![1], counts(&town)));
    let zoned = "/v1/deals?kind=land&legal_dong_code=9999910000&zone=industrial";
    let (_, _, zoned) = get(&app, zoned).await?;
    assert_eq!((prices(&zoned), counts(&zoned)), (vec![], vec![]));
    assert_eq!(
        zoned["zones"], town["zones"],
        "every zoning, to choose from"
    );
    assert_eq!(zoned["zone"], "industrial");
    assert!(town["zone"].is_null());
    // 계획관리지역, as the parcel's document words it.
    let of_parcel = "/v1/deals?kind=land&legal_dong_code=9999910000\
                     &land_use=%EA%B3%84%ED%9A%8D%EA%B4%80%EB%A6%AC%EC%A7%80%EC%97%AD";
    let (_, _, of_parcel) = get(&app, of_parcel).await?;
    assert_eq!(of_parcel["zone"], "planned_management");
    assert_eq!(prices(&of_parcel), prices(&town));
    for (kind, of_complex) in [
        ("land", vec![3, 2]),
        ("commercial", vec![7]),
        ("factory", vec![8]),
    ] {
        let uri = format!("/v1/deals?kind={kind}&complex_ids=c1");
        let (_, _, answer) = get(&app, &uri).await?;
        assert_eq!(prices(&answer), of_complex, "{kind}");
        priced_by_what_was_sold(kind, &answer);
        assert_eq!(answer["regions"][0]["chosen_by"], "boundary");
    }
    Ok(())
}

/// The service with six factory deals, three of them on two parcels of one square and one in the next. The newest contract
/// is a year and a day after the oldest.
fn mapped_service() -> Result<(Router, tempfile::TempDir), Box<dyn Error>> {
    let (_, dir) = state_with("")?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let newest = now.as_secs() / (24 * 60 * 60) - 5;
    let day = |ago: u64| format!("DATE '1970-01-01' + {}", newest - ago);
    let (new, old, gone) = (day(0), day(300), day(366));
    write_deals(
        dir.path(),
        &[
            (
                "commercial-1",
                &(1..=5)
                    .map(|price| format!("('9999910001', {new}, {price}0, NULL::DOUBLE, 1, '9*')"))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            (
                "factory-1",
                &format!(
                    "('9999910001', {new}, 100, 1, 10, '1'), ('9999910000', {old}, 200, 1, 10, '1'), \
                     ('9999920000', {old}, 300, 1, 10, '2'), ('9999910001', {old}, 400, 1, 10, '9*'), \
                     ('9999910001', {old}, 500, 1, 10, '9*'), ('9999910001', {gone}, 9000, 1, 10, '1')"
                ),
            ),
            ("land-1", "('9999910001', '2099-01-01', 1, 1, NULL, '9*')"),
            (
                "mapped-factory-1",
                &format!(
                    "('factory', '9999910001100010000', '9999910001', {new}, 100, NULL, 10, '집합', NULL, 0), \
                     ('factory', '9999910000100020000', '9999920000', {old}, 300, 9, 10, '일반', NULL, 0), \
                     ('factory', '9999910001100010000', '9999910001', {gone}, 9000, 1, 10, '일반', '지분', 0), \
                     ('factory', '9999910000100010000', '9999910000', {old}, 200, 1, NULL, NULL, NULL, 1)"
                ),
            ),
        ],
    )?;
    Ok((router(AppState::open(&settings_of(&dir, None))?), dir))
}

#[tokio::test]
async fn the_map_has_every_regions_last_year_from_afar() -> Outcome {
    let (app, _dir) = mapped_service()?;
    let (status, _, towns) = get(&app, "/v1/deals/regions?kind=factory&level=legal_dong").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        towns["regions"],
        serde_json::json!([{
            "code": "99999100", "name": "가동", "lat": null, "lon": null, "deal_count": 5,
            "whole_price": {"basis": "land", "deal_count": 5, "median_10k_krw_per_m2": 300.0}, "zone": null,
            "whole_price_by_building": {"basis": "building", "deal_count": 5, "median_10k_krw_per_m2": 30.0},
            "unit_price": {"basis": "building", "deal_count": 0, "median_10k_krw_per_m2": null}, "placed_deal_count": 3
        }]),
        "its 리 and the code that became it count, the masked lots too; not the deal of over a year before the newest"
    );
    let (_, _, shops) = get(&app, "/v1/deals/regions?kind=commercial&level=legal_dong").await?;
    let shops = &shops["regions"][0];
    assert_eq!(
        (
            &shops["whole_price"]["deal_count"],
            &shops["whole_price_by_building"]["deal_count"],
            &shops["unit_price"]
        ),
        (
            &0.into(),
            &0.into(),
            &serde_json::json!({"basis": "building", "deal_count": 5, "median_10k_krw_per_m2": 30.0})
        ),
        "a unit's price is not one of the land, nor of a building sold whole"
    );
    let (_, _, cities) = get(&app, "/v1/deals/regions?kind=factory&level=sigungu").await?;
    let city = &cities["regions"][0];
    assert_eq!(
        (&city["code"], &city["deal_count"], &city["lat"]),
        (&"99999".into(), &5.into(), &36.1235.into())
    );
    assert_eq!(cities["to"], towns["to"]);
    let (_, _, none_of_a_year) = get(&app, "/v1/deals/regions?kind=land&level=sigungu").await?;
    assert!(none_of_a_year["to"].is_null());
    for wrong in ["kind=factory", "kind=factory&level=ri", "level=sigungu"] {
        let uri = format!("/v1/deals/regions?{wrong}");
        assert_eq!(get(&app, &uri).await?.0, StatusCode::BAD_REQUEST, "{uri}");
    }
    Ok(())
}

#[tokio::test]
async fn a_square_of_the_map_lists_its_deals_by_parcel() -> Outcome {
    let (app, dir) = mapped_service()?;
    let (status, _, cell) = get(&app, "/v1/deals/cells/14/13977/6426").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        cell["parcels"],
        serde_json::json!({
            "pnu": ["9999910000100020000", "9999910001100010000"], "place_id": ["p-20000", "p-10000"],
            "lat": [36.1235, 36.1235], "lon": [127.1235, 127.1235], "deal_count": [1, 2]
        })
    );
    let deals = &cell["deals"];
    assert_eq!(deals["amount_10k_krw"], serde_json::json!([300, 100, 9000]));
    assert_eq!(
        deals["price_10k_krw_per_m2"],
        serde_json::json!([33.33, 10.0, 9000.0])
    );
    assert_eq!(
        deals["price_basis"],
        serde_json::json!(["land", "building", "land"]),
        "a unit has no land of its own"
    );
    assert_eq!(deals["sold"], serde_json::json!(["whole", "unit", "share"]));
    assert_eq!(
        deals["kind"],
        serde_json::json!(["factory", "factory", "factory"])
    );
    assert_eq!(cell["left_out_deal_count"], 0);
    let (_, _, beside) = get(&app, "/v1/deals/cells/14/13978/6426").await?;
    assert_eq!(beside["parcels"]["deal_count"], serde_json::json!([1]));
    assert_eq!(beside["deals"]["sold"], serde_json::json!(["unknown"]));
    assert_eq!(
        (
            &beside["deals"]["price_10k_krw_per_m2"],
            &beside["deals"]["price_basis"]
        ),
        (&serde_json::json!([null]), &serde_json::json!([null])),
        "what was sold is not guessed"
    );
    let (status, _, empty) = get(&app, "/v1/deals/cells/14/1/1").await?;
    assert_eq!(
        (status, &empty["parcels"]["pnu"]),
        (StatusCode::OK, &serde_json::json!([]))
    );
    let (status, ..) = get(&app, "/v1/deals/cells/14/x/1").await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        get(&app, "/v1/deals/cells/13/1/1").await?.0,
        StatusCode::NOT_FOUND
    );

    // The service is deployed before the lane writes the first of these files: that is not a map without deals.
    std::fs::remove_dir_all(dir.path().join("deals-by-year"))?;
    write_deals(
        dir.path(),
        &["commercial-1", "factory-1", "land-1"]
            .map(|part| (part, "('9999910001', '2099-01-01', 1, 1, 1, '1')")),
    )?;
    let before = router(AppState::open(&settings_of(&dir, None))?);
    let (status, ..) = get(&before, "/v1/deals/cells/14/13977/6426").await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn a_question_of_deals_that_is_not_one_is_refused() -> Outcome {
    let (_, dir) = state_with("")?;
    let app = router(AppState::open(&settings_of(&dir, None))?);
    let too_many = format!("kind=land&complex_ids={}", vec!["c"; 101].join(","));
    for wrong in [
        "legal_dong_code=9999910000",
        "kind=apartment&legal_dong_code=9999910000",
        "kind=land",
        "kind=land&complex_ids=",
        "kind=land&complex_ids=c1,,c2",
        &too_many,
        "kind=land&complex_ids=c1&legal_dong_code=9999910001",
        "kind=land&legal_dong_code=99999",
        "kind=land&legal_dong_code=999991000x",
        "kind=land&legal_dong_code=9999910000&year=x",
        "kind=land&legal_dong_code=9999910000&zone=x",
        "kind=land&legal_dong_code=9999910000&zone=industrial&land_use=%EA%B3%B5%EC%97%85",
    ] {
        let uri = format!("/v1/deals?{wrong}");
        assert_eq!(get(&app, &uri).await?.0, StatusCode::BAD_REQUEST, "{uri}");
    }
    Ok(())
}

/// The point `metres` from where `p2` stands, (36.1235, 127.1235), at `bearing` degrees from north: latitude, longitude.
fn from_p2(bearing: f64, metres: f64) -> (f64, f64) {
    use geo::Destination as _;
    let at = geo::Geodesic.destination(geo::Point::new(127.1235, 36.1235), bearing, metres);
    (at.y(), at.x())
}

/// The facilities' file: `p2` stands at (36.1235, 127.1235), under 시군구 99999, with `stores` around it, how many at
/// each point.
fn write_facilities(dir: &tempfile::TempDir, stores: &[((f64, f64), i64)]) -> Outcome {
    let stores = stores
        .iter()
        .map(|((lat, lon), held)| format!("({lat}::DOUBLE, {lon}::DOUBLE, {held})"))
        .collect::<Vec<_>>()
        .join(", ");
    duckdb::Connection::open(dir.path().join("nearby.duckdb"))?.execute_batch(&format!(
        "CREATE TABLE nearby_facilities AS SELECT * FROM (VALUES \
           ('airport', 'b', '나공항', NULL, 37.1235::DOUBLE, 127.1235::DOUBLE), \
           ('airport', 'a', '가공항', NULL, 37.1235, 127.1235), \
           ('school', 'east', '동쪽', '초등학교', 36.1235, 127.1239), \
           ('school', 'north', '북쪽', '중학교', 36.12385, 127.1235), \
           ('university', 'u', NULL, '대학교', 36.1235, 127.1235)) AS t(kind, row_key, name, detail, lat, lon); \
         CREATE TABLE nearby_stores AS SELECT * FROM (VALUES {stores}) AS t(lat, lon, stores); \
         CREATE TABLE nearby_highway_access_points AS \
           SELECT '99999' AS sigungu, '가상선' AS route_name, printf('%02d IC', n) AS facility_name FROM range(1, 24) AS t(n) \
           UNION ALL SELECT '99998', '다른선', '다른 IC';"
    ))?;
    Ok(())
}

#[tokio::test]
async fn what_is_near_a_parcel_is_measured_when_asked() -> Outcome {
    // The parcel was under another 시군구's code before: its access points are those of the code in force.
    let (_, dir) = state_with(
        "UPDATE place_versions SET current_code = '99998' || substr(current_code, 6) \
         WHERE place_id = 'p2' AND version_seq = 1;",
    )?;
    // A metre inside a reach counts and a metre outside does not, whichever way it lies; at 3 km, two metres.
    write_facilities(
        &dir,
        &[
            (from_p2(0.0, 0.0), 1),
            (from_p2(0.0, 499.0), 2),
            (from_p2(45.0, 499.0), 4),
            (from_p2(270.0, 499.0), 8),
            (from_p2(0.0, 501.0), 100),
            (from_p2(45.0, 501.0), 100),
            (from_p2(270.0, 501.0), 100),
            (from_p2(45.0, 999.0), 1000),
            (from_p2(270.0, 1001.0), 10_000),
            (from_p2(0.0, 2998.0), 20_000),
            (from_p2(45.0, 2998.0), 30_000),
            (from_p2(45.0, 3002.0), 100_000),
            (from_p2(270.0, 3002.0), 100_000),
        ],
    )?;
    let app = router(AppState::open(&settings_of(&dir, None))?);
    let (status, _, near) = get(&app, "/v1/places/p2/nearby").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(near["located"], true);
    // 0.0004 of a degree east is 36 m here and 0.00035 north 39: the nearer in metres, not in degrees. Two airports
    // at one point: the smaller key.
    assert_eq!(
        near["nearest"],
        serde_json::json!([
            {"kind": "airport", "name": "가공항", "detail": null, "distance_m": 110_971},
            {"kind": "school", "name": "동쪽", "detail": "초등학교", "distance_m": 36},
            {"kind": "university", "name": null, "detail": "대학교", "distance_m": 0}
        ])
    );
    assert_eq!(
        near["stores"],
        serde_json::json!([
            {"reach_m": 500, "count": 15},
            {"reach_m": 1000, "count": 1315},
            {"reach_m": 3000, "count": 61_315}
        ])
    );
    for (asked, count) in [(498, 1), (750, 315), (3000, 61_315)] {
        let uri = format!("/v1/places/p2/nearby?store_reach_m={asked}");
        let (status, _, one) = get(&app, &uri).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            one["stores"],
            serde_json::json!([{"reach_m": asked, "count": count}])
        );
        assert_eq!(one["nearest"], near["nearest"]);
    }
    for refused in ["0", "3001", "-1", "%2B500", "0500", "12.5", "near", ""] {
        let uri = format!("/v1/places/p2/nearby?store_reach_m={refused}");
        let (status, _, why) = get(&app, &uri).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert!(why.to_string().contains("from 1 to 3000"), "{why}");
    }
    let access = &near["highway_access_points"];
    assert_eq!(access["total"], 23);
    assert_eq!(access["records"].as_array().map(Vec::len), Some(20));
    assert_eq!(
        access["records"][0],
        serde_json::json!({"route_name": "가상선", "facility_name": "01 IC"})
    );
    Ok(())
}

#[tokio::test]
async fn a_point_three_metres_away_counts_nearly_the_same_stores() -> Outcome {
    // A store on every metre from 480.5 m to 519.5 m, along each of 72 directions: 20 of 40 are in reach.
    let stores: Vec<_> = (0..72)
        .flat_map(|way| (0..40).map(move |step| (way, step)))
        .map(|(way, step)| (from_p2(f64::from(way) * 5.0, 480.5 + f64::from(step)), 1))
        .collect();
    let mut counted = Vec::new();
    for metres in [0.0, 3.0] {
        let (lat, lon) = from_p2(90.0, metres);
        let (_, dir) = state_with(&format!(
            "UPDATE parcel_codes SET lat = {lat}, lon = {lon} WHERE place_id = 'p2';"
        ))?;
        write_facilities(&dir, &stores)?;
        let app = router(AppState::open(&settings_of(&dir, None))?);
        let (_, _, near) = get(&app, "/v1/places/p2/nearby").await?;
        counted.push(near["stores"][0]["count"].as_i64().ok_or("no count")?);
    }
    assert_eq!(counted[0], 72 * 20);
    assert!((counted[1] - counted[0]).abs() <= 14, "{counted:?}");
    Ok(())
}

#[tokio::test]
async fn a_parcel_whose_point_is_not_known_does_not_say_nothing_is_near() -> Outcome {
    let (_, dir) = state_with("")?;
    write_facilities(&dir, &[(from_p2(0.0, 0.0), 1)])?;
    let app = router(AppState::open(&settings_of(&dir, None))?);
    let (status, _, unknown) = get(&app, "/v1/places/p1/nearby").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unknown["located"], false);
    assert_eq!(unknown["nearest"], serde_json::json!([]));
    assert_eq!(unknown["stores"], serde_json::json!([]));
    assert_eq!(unknown["highway_access_points"]["total"], 23);
    for absent in ["none", "p3"] {
        let uri = format!("/v1/places/{absent}/nearby");
        assert_eq!(get(&app, &uri).await?.0, StatusCode::NOT_FOUND);
    }
    // Before the lane has run once.
    let (before, _dir) = service()?;
    let asked = get(&before, "/v1/places/p2/nearby").await?;
    assert_eq!(asked.0, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

/// The service is deployed before the copy is written with the points.
#[tokio::test]
async fn a_place_of_a_copy_without_points_answers_without_one() -> Outcome {
    let (app, _dir) = service_with(
        "ALTER TABLE parcel_codes DROP COLUMN lat; ALTER TABLE parcel_codes DROP COLUMN lon;",
    )?;
    let (status, _, place) = get(&app, "/v1/places/p2").await?;
    assert_eq!(status, StatusCode::OK);
    assert!(place["lat"].is_null() && place["lon"].is_null());
    Ok(())
}

#[tokio::test]
async fn a_pnu_leads_to_the_place_the_one_rule_names() -> Outcome {
    let (app, _dir) = service()?;
    let now = get(&app, "/v1/places:lookup?pnu=9999910101100010000").await?;
    assert_eq!(
        (now.0, now.1.as_deref()),
        (StatusCode::SEE_OTHER, Some("/v1/places/p1"))
    );
    let earlier = get(&app, "/v1/places:lookup?pnu=9999910101100090000").await?;
    assert_eq!(
        (earlier.0, earlier.1.as_deref()),
        (StatusCode::SEE_OTHER, Some("/v1/places/p2"))
    );
    let replaced = get(&app, "/v1/places:lookup?pnu=9999910101100030000").await?;
    assert_eq!(
        (replaced.0, replaced.1.as_deref()),
        (StatusCode::SEE_OTHER, Some("/v1/places/p1"))
    );
    let split = get(&app, "/v1/places:lookup?pnu=9999910101100050000").await?;
    assert_eq!(
        (split.0, split.1.as_deref()),
        (StatusCode::SEE_OTHER, Some("/v1/places/p4"))
    );
    let none = get(&app, "/v1/places:lookup?pnu=9999910101100040000").await?;
    assert_eq!(none.0, StatusCode::NOT_FOUND);
    assert_eq!(none.2["error"], foundation_data_api::NO_PLACE_ID);
    assert_eq!(
        get(&app, "/v1/places:lookup?pnu=12").await?.0,
        StatusCode::BAD_REQUEST
    );
    Ok(())
}

/// The registry knows the 동 of 9999950101 by 9999910201 too, where 0002 was p1's lot and 0009 p2's.
const KNOWN_BY_TWO_CODES: &str = "INSERT INTO other_codes VALUES ('9999950101', '9999910201'); \
     INSERT INTO place_of_code VALUES ('9999910201100020000', 'p1', '99999', NULL), \
       ('9999910201100090000', 'p2', '99999', NULL);";

/// A number under a code its 동 had before the registry's first edition, or took after its last, is the lot's of the same
/// other nine digits: the place that has the number today or had it. A lot the registry does not have is no place's, and
/// neither is one two places have under the codes it knows the 동 by.
#[tokio::test]
async fn a_pnu_under_another_code_of_its_dong_leads_to_the_same_lot_s_place() -> Outcome {
    let (app, _dir) = service()?;
    for (pnu, place) in [
        ("9999950101100020000", "/v1/places/p2"),
        ("9999960101100090000", "/v1/places/p2"),
    ] {
        let (status, location, _) = get(&app, &format!("/v1/places:lookup?pnu={pnu}")).await?;
        assert_eq!(
            (status, location.as_deref()),
            (StatusCode::SEE_OTHER, Some(place)),
            "{pnu}"
        );
    }
    for pnu in ["9999950101100040000", "9999970101100020000"] {
        let (status, _, answer) = get(&app, &format!("/v1/places:lookup?pnu={pnu}")).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{pnu}");
        assert_eq!(answer["error"], foundation_data_api::NO_PLACE_ID, "{pnu}");
    }
    let (twice, _dir) = service_with(KNOWN_BY_TWO_CODES)?;
    let (status, _, _) = get(&twice, "/v1/places:lookup?pnu=9999950101100020000").await?;
    assert_eq!(status, StatusCode::NOT_FOUND, "p2's and p1's");
    let (_, one, _) = get(&twice, "/v1/places:lookup?pnu=9999950101100090000").await?;
    assert_eq!(one.as_deref(), Some("/v1/places/p2"));
    // The service is deployed before the copy is written with the table.
    let (before, _dir) = service_with("DROP TABLE other_codes;")?;
    let (status, _, _) = get(&before, "/v1/places:lookup?pnu=9999950101100020000").await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn a_sido_the_copy_does_not_hold_is_not_known_rather_than_absent() -> Outcome {
    let asked = "/v1/places:lookup?pnu=9999910101100010000";
    // 99 is in force and the copy holds no code of it: it cannot say no place has the PNU.
    let (partial, _dir) = service_with("DELETE FROM place_of_code;")?;
    let unknown = get(&partial, asked).await?;
    assert_eq!(unknown.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unknown.2["error"], foundation_data_api::SIDO_NOT_COVERED);
    // Every 시도 in force is held and 99 is none of them: no place has it.
    let (whole, _dir) = service_with("DELETE FROM place_of_code; DELETE FROM regions;")?;
    let absent = get(&whole, asked).await?;
    assert_eq!(absent.0, StatusCode::NOT_FOUND);
    assert_eq!(absent.2["error"], foundation_data_api::NO_PLACE_ID);
    Ok(())
}

#[tokio::test]
async fn a_503_says_when_to_ask_again() -> Outcome {
    let (app, _dir) = service_with("DELETE FROM place_of_code;")?;
    let ask = Request::get("/v1/places:lookup?pnu=9999910101100010000").body(Body::empty())?;
    let response = app.oneshot(ask).await?;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.headers().contains_key(header::RETRY_AFTER));
    Ok(())
}

/// 2026-12-22 (coordinator): no request fails or sees half a copy while a newer one takes the old one's place.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_newer_copy_takes_over_while_requests_run() -> Outcome {
    let (state, dir) = state_with("")?;
    let app = router(state.clone());
    let running = Arc::new(AtomicBool::new(true));
    let mut asking = Vec::new();
    for _ in 0..8 {
        let (app, running) = (app.clone(), running.clone());
        asking.push(tokio::spawn(async move {
            let mut asked = 0_u32;
            let mut wrong = Vec::new();
            while running.load(Ordering::Relaxed) {
                for uri in [
                    "/v1/regions?parent=99",
                    "/v1/places:lookup?pnu=9999910101100010000",
                    "/v1/places/p2",
                ] {
                    match get(&app, uri).await.map(|answer| answer.0) {
                        Ok(StatusCode::OK | StatusCode::SEE_OTHER) => asked += 1,
                        other => wrong.push(format!("{uri}: {other:?}")),
                    }
                }
            }
            (asked, wrong)
        }));
    }
    for turn in 0..20 {
        let next = dir.path().join(format!("next-{turn}.duckdb"));
        write_copy(
            &next,
            &format!("UPDATE regions SET name = '판{turn}' WHERE code = '9999900000';"),
        )?;
        state.serve_copy(&next)?;
        let (_, _, sigungu) = get(&app, "/v1/regions?parent=99").await?;
        assert_eq!(sigungu["regions"][0]["name"], format!("판{turn}"));
    }
    running.store(false, Ordering::Relaxed);
    for asker in asking {
        let (asked, wrong) = asker.await?;
        assert!(asked > 0);
        assert_eq!(wrong, Vec::<String>::new());
    }
    // A copy that lacks a table is refused and the one in service answers on.
    let broken = dir.path().join("broken.duckdb");
    write_copy(&broken, "DROP TABLE place_of_code;")?;
    assert!(state.serve_copy(&broken).is_err());
    assert_eq!(get(&app, "/v1/regions").await?.0, StatusCode::OK);
    Ok(())
}

#[tokio::test]
async fn regions_list_children_and_follow_a_renumbered_parent() -> Outcome {
    let (app, _dir) = service()?;
    let (status, _, top) = get(&app, "/v1/regions").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(top["regions"][0]["code"], "99");
    let (_, _, sigungu) = get(&app, "/v1/regions?parent=99").await?;
    assert_eq!(sigungu["regions"][0]["code"], "99999");
    let (_, _, dongs) = get(&app, "/v1/regions?parent=99999").await?;
    assert_eq!(dongs["regions"][0]["code"], "99999100");
    assert_eq!(dongs["regions"].as_array().ok_or("no list")?.len(), 1);
    let (status, _, ri) = get(&app, "/v1/regions?parent=99999200").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ri["resolved_parent"], "99999100");
    assert_eq!(ri["regions"][0]["code"], "9999910001");
    assert_eq!(
        get(&app, "/v1/regions?parent=99999300").await?.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, "/v1/regions?parent=98").await?.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, "/v1/regions?parent=999").await?.0,
        StatusCode::BAD_REQUEST
    );
    Ok(())
}

#[tokio::test]
async fn a_code_answers_with_the_region_it_stands_for_today() -> Outcome {
    let (app, _dir) = service()?;
    let (status, _, answer) = get(
        &app,
        "/v1/regions:lookup?codes=9999920000,9999910001,9999930000,9899910000,9999910001",
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    let found = answer["found"].as_array().ok_or("no list")?;
    assert_eq!(found.len(), 4, "a code asked for twice is answered once");
    assert_eq!(found[0]["asked"], "9999920000");
    assert_eq!(found[0]["region"]["legal_dong_code"], "9999910000");
    assert_eq!(found[0]["region"]["full_name"], "가상도 가상시 가동");
    assert_eq!(found[0]["region"]["level"], "legal_dong");
    assert_eq!(
        found[0]["former_code"], "9999920000",
        "it was renumbered whole"
    );
    assert_eq!(
        found[0]["registered_codes"],
        serde_json::json!(["9999910000"]),
        "its parcels are registered under the code of today"
    );
    assert_eq!(found[1]["region"]["level"], "ri");
    assert_eq!(found[1]["registered_codes"], serde_json::json!([]));
    assert!(
        found[1]["former_code"].is_null(),
        "two became it: neither is the same land"
    );
    assert!(
        found[2]["region"].is_null(),
        "it split: no one region is it"
    );
    assert!(found[3]["region"].is_null(), "no region has the code");
    let many = vec!["9999910000"; 201].join(",");
    assert_eq!(
        get(&app, &format!("/v1/regions:lookup?codes={many}"))
            .await?
            .0,
        StatusCode::OK,
        "one code, however often"
    );
    let many: Vec<String> = (0..201).map(|n| format!("99999{n:05}")).collect();
    for refused in ["", "99999", "9999910000,", "99999100ab", &many.join(",")] {
        assert_eq!(
            get(&app, &format!("/v1/regions:lookup?codes={refused}"))
                .await?
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    Ok(())
}

/// 2026-12-22: 세종 has a 시군구 row alone, so the 시도 list left it out and its dongs could not be reached.
#[tokio::test]
async fn a_single_tier_city_is_a_sido_and_its_one_sigungu() -> Outcome {
    let (app, _dir) = service_with(
        "INSERT INTO regions VALUES ('9811000000', '나상시', '나상시', NULL, NULL), \
           ('9811010100', '나동', '나상시 나동', NULL, NULL), \
           ('9711000000', '다구', '다상도 다구', NULL, NULL);",
    )?;
    let codes = |answer: &serde_json::Value| -> Vec<String> {
        answer["regions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|region| region["code"].as_str().map(str::to_owned))
            .collect()
    };
    let (_, _, top) = get(&app, "/v1/regions").await?;
    assert_eq!(
        codes(&top),
        ["98", "99"],
        "97's 시군구 names a 시도 above it: a gap in the names, not a city"
    );
    assert_eq!(top["regions"][0]["level"], "sido");
    let (_, _, city) = get(&app, "/v1/regions?parent=98").await?;
    assert_eq!(codes(&city), ["98110"]);
    let (_, _, dongs) = get(&app, "/v1/regions?parent=98110").await?;
    assert_eq!(codes(&dongs), ["98110101"]);
    assert_eq!(
        get(&app, "/v1/regions?parent=97").await?.0,
        StatusCode::NOT_FOUND
    );
    Ok(())
}

#[tokio::test]
async fn the_queryables_are_a_json_schema() -> Outcome {
    let (app, _dir) = service()?;
    let response = app
        .oneshot(Request::get("/v1/queryables").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .map(axum::http::HeaderValue::as_bytes),
        Some(b"application/schema+json".as_slice())
    );
    Ok(())
}

/// A host of served documents: each path's body, `404` for any other, and `502` for one with no body.
async fn documents(served: Vec<(String, serde_json::Value)>) -> Result<String, Box<dyn Error>> {
    let served: std::collections::BTreeMap<_, _> = served.into_iter().collect();
    let app = Router::new().fallback(move |request: Request<Body>| {
        let found = served.get(request.uri().path()).cloned();
        async move {
            match found {
                Some(serde_json::Value::Null) => (StatusCode::BAD_GATEWAY, String::new()),
                Some(body) => (StatusCode::OK, body.to_string()),
                None => (StatusCode::NOT_FOUND, String::new()),
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(url)
}

/// The document of a parcel's 부속지번: each side's entries as (register, kind, other parcel).
fn sub_parcels(
    pnu: &str,
    on_other: &[(&str, &str, &str)],
    from_other: &[(&str, &str, &str)],
) -> (String, serde_json::Value) {
    let entries = |side: &[(&str, &str, &str)]| -> Vec<serde_json::Value> {
        side.iter()
            .map(|(key, kind, other)| {
                serde_json::json!({ "mgmt_key": key, "register_kind_name": kind, "other_pnu": other, "other_jibun": null })
            })
            .collect()
    };
    (
        format!("/v1/parcels/sub-parcels/by-pnu/{pnu}"),
        serde_json::json!({ "pnu": pnu, "sub_parcels": {
            "on_other_parcels": entries(on_other), "on_other_total": on_other.len(),
            "from_other_parcels": entries(from_other), "from_other_total": from_other.len(),
        }}),
    )
}

/// A parcel's own document: its area by the land ledger and the reasons of its 토지이동 history with code 30.
fn parcel(pnu: &str, area_m2: f64, merged: &[&str]) -> (String, serde_json::Value) {
    let history: Vec<_> = merged
        .iter()
        .map(|reason| serde_json::json!({ "reason_code": "30", "reason": reason }))
        .collect();
    (
        format!("/v1/parcels/by-pnu/{pnu}"),
        serde_json::json!({ "pnu": pnu, "characteristics": { "area_m2": area_m2 }, "transfer_history": history }),
    )
}

/// Parcel p1 (0001) is the 대지 of the 총괄표제부 K1, whose register names 0002 by its earlier number 0009, 0004
/// which p1 took in, and 0005 the registry says ended; another register, K2, of p1 stands on p2 as well.
fn site_documents() -> Vec<(String, serde_json::Value)> {
    let (p1, p2) = ("9999910101100010000", "9999910101100020000");
    let k1 = |other| ("K1", "총괄표제부", other);
    vec![
        sub_parcels(
            p1,
            &[
                k1("9999910101100090000"),
                k1("9999910101100040000"),
                k1("9999910101100050000"),
                ("K2", "일반건축물", p2),
            ],
            &[],
        ),
        sub_parcels(p2, &[], &[k1(p1)]),
        parcel(p1, 100.5, &["4번과 합병"]),
        parcel(p2, 50.25, &[]),
        (
            format!("/v1/parcels/register-masters/by-pnu/{p1}"),
            serde_json::json!({ "register_masters": { "records": [{ "plot_area_m2": "160.00" }] } }),
        ),
    ]
}

const ENDED: &str =
    "INSERT INTO place_current VALUES ('parcel', '99', 'p4', 'historic', NULL, NULL, 5);";

#[tokio::test]
async fn a_buildings_land_is_its_site_and_attached_parcels_from_either_end() -> Outcome {
    let (state, _dir) = state_over(ENDED, Some(documents(site_documents()).await?))?;
    let app = router(state);
    let (status, _, whole) = get(&app, "/v1/places/p1/building-sites").await?;
    assert_eq!(status, StatusCode::OK, "{whole}");
    assert_eq!(whole["area_m2"], 100.5);
    let site = &whole["sites"][0];
    assert_eq!(site["mgmt_key"], "K1");
    assert_eq!(site["land_area_m2"], 150.75);
    assert_eq!(site["register_plot_area_m2"], 160.0);
    let lots: Vec<_> = site["lots"]
        .as_array()
        .ok_or("no lots")?
        .iter()
        .map(|lot| {
            let told = |name: &str| lot[name].as_str().unwrap_or("-").to_owned();
            (
                told("pnu"),
                told("place_id"),
                told("role"),
                told("state"),
                told("gone_by"),
            )
        })
        .collect();
    let lot = |pnu: &str, place: &str, role: &str, state: &str, by: &str| {
        (
            pnu.to_owned(),
            place.to_owned(),
            role.to_owned(),
            state.to_owned(),
            by.to_owned(),
        )
    };
    assert_eq!(
        lots,
        [
            lot("9999910101100010000", "p1", "site", "live", "-"),
            lot("9999910101100020000", "p2", "attached", "live", "-"),
            lot("9999910101100040000", "-", "attached", "gone", "merger"),
            lot("9999910101100050000", "p4", "attached", "gone", "registry"),
        ]
    );
    assert_eq!(whole["sites"][1]["mgmt_key"], "K2");
    assert!(whole["sites"][1]["register_plot_area_m2"].is_null());

    // Asked from the attached parcel: the same register whole, and no other of its site's.
    let (_, _, attached) = get(&app, "/v1/places/p2/building-sites").await?;
    assert_eq!(attached["area_m2"], 50.25);
    assert_eq!(attached["sites"].as_array().map(Vec::len), Some(1));
    assert_eq!(attached["sites"][0], *site);
    Ok(())
}

/// A register written before the registry's first edition names a lot under the codes its 동 had then: the one parcel's
/// that has it under the codes the registry knows, and nobody's when two have.
#[tokio::test]
async fn an_attached_parcel_named_under_other_codes_of_its_dong_is_the_same_lot() -> Outcome {
    let (p1, p2) = ("9999910101100010000", "9999910101100020000");
    let k1 = |other| ("K1", "총괄표제부", other);
    let served = vec![
        sub_parcels(
            p1,
            &[k1("9999950101100020000"), k1("9999960101100020000")],
            &[],
        ),
        parcel(p1, 100.5, &[]),
        parcel(p2, 50.25, &[]),
    ];
    let (state, _dir) = state_over(KNOWN_BY_TWO_CODES, Some(documents(served.clone()).await?))?;
    let (status, _, body) = get(&router(state), "/v1/places/p1/building-sites").await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["sites"][0]["land_area_unknown_reason"], "lot_unknown");

    let (state, _dir) = state_over("", Some(documents(served).await?))?;
    let (status, _, body) = get(&router(state), "/v1/places/p1/building-sites").await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    let site = &body["sites"][0];
    let places: Vec<_> = site["lots"]
        .as_array()
        .ok_or("no lots")?
        .iter()
        .map(|lot| lot["place_id"].clone())
        .collect();
    assert_eq!(places, ["p1", "p2"], "{site}");
    assert_eq!(site["land_area_m2"], 150.75);
    Ok(())
}

#[tokio::test]
async fn a_buildings_land_is_never_told_short() -> Outcome {
    let p1 = "9999910101100010000";
    // The merger's sentence is gone from the history: nothing says what became of the parcel.
    let mut unknown = site_documents();
    unknown.retain(|(path, _)| *path != format!("/v1/parcels/by-pnu/{p1}"));
    unknown.push(parcel(p1, 100.5, &[]));
    let (state, _dir) = state_over(ENDED, Some(documents(unknown).await?))?;
    let (status, _, body) = get(&router(state), "/v1/places/p1/building-sites").await?;
    assert_eq!(status, StatusCode::OK);
    assert!(body["sites"][0]["land_area_m2"].is_null());
    assert_eq!(body["sites"][0]["land_area_unknown_reason"], "lot_unknown");

    // A list that was cut, asked from either end.
    let mut cut = site_documents();
    cut[0].1["sub_parcels"]["on_other_total"] = 101.into();
    let (state, _dir) = state_over(ENDED, Some(documents(cut).await?))?;
    let app = router(state);
    for place in ["p1", "p2"] {
        let (_, _, body) = get(&app, &format!("/v1/places/{place}/building-sites")).await?;
        assert_eq!(
            body["sites"][0]["land_area_unknown_reason"], "truncated",
            "{place}"
        );
    }

    // A document that does not answer is no answer, not an unknown parcel.
    let mut failing = site_documents();
    failing.push((
        "/v1/parcels/by-pnu/9999910101100040000".to_owned(),
        serde_json::Value::Null,
    ));
    let (state, _dir) = state_over(ENDED, Some(documents(failing).await?))?;
    let app = router(state);
    let asked = get(&app, "/v1/places/p1/building-sites").await?;
    assert_eq!(asked.0, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn a_parcel_with_no_attached_parcel_has_no_site_and_a_place_that_is_none_is_not_found(
) -> Outcome {
    let alone = vec![parcel("9999910101100020000", 7.0, &[])];
    let (state, _dir) = state_over("", Some(documents(alone).await?))?;
    let app = router(state);
    let (status, _, body) = get(&app, "/v1/places/p2/building-sites").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["area_m2"], 7.0);
    assert_eq!(body["sites"], serde_json::json!([]));
    for place in ["none", "p3"] {
        let (status, _, _) = get(&app, &format!("/v1/places/{place}/building-sites")).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{place}");
    }
    Ok(())
}

/// Asks `uri` with `held`, the tag of an answer already held: the status and the answer's tag.
async fn ask_again(
    app: &Router,
    uri: &str,
    held: &str,
) -> Result<(StatusCode, String), Box<dyn Error>> {
    let request = Request::get(uri).header(header::IF_NONE_MATCH, held);
    let answer = app.clone().oneshot(request.body(Body::empty())?).await?;
    let tag = answer.headers()[header::ETAG].to_str()?.to_owned();
    Ok((answer.status(), tag))
}

/// An answer is made of the registry's copy, the deals' and the facilities': a new one of any, or a first one, changes
/// it.
#[tokio::test]
async fn an_answer_held_is_unchanged_until_a_copy_is_a_new_one() -> Outcome {
    let uri = "/v1/regions";
    let (_, dir) = state_with("")?;
    let (parcels, nearby) = (
        dir.path().join("parcels.duckdb"),
        dir.path().join("nearby.duckdb"),
    );
    let app = || -> Result<Router, Box<dyn Error>> {
        Ok(router(AppState::open(&settings_of(&dir, None))?))
    };
    // No record says what the copy is: the answer is made each time and tagged by its body.
    let (status, by_body) = ask_again(&app()?, uri, "\"none\"").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        ask_again(&app()?, uri, &by_body).await?.0,
        StatusCode::NOT_MODIFIED
    );

    write_record(&parcels, "parcels-1")?;
    let (status, mut held) = ask_again(&app()?, uri, &by_body).await?;
    assert_eq!(status, StatusCode::OK);
    let deal = "('9999910001', '2099-01-01', 1, 1, NULL, '9*')";
    for (copy, sha256) in [
        (None, "land-2098"),
        (None, "land-2099"),
        (Some(&parcels), "parcels-2"),
        (Some(&nearby), "nearby-1"),
        (Some(&nearby), "nearby-2"),
    ] {
        if sha256 == "nearby-1" {
            duckdb::Connection::open(&nearby)?.execute_batch(
                "CREATE TABLE nearby_facilities (kind VARCHAR); \
                 CREATE TABLE nearby_stores (stores BIGINT); \
                 CREATE TABLE nearby_highway_access_points (sigungu VARCHAR);",
            )?;
        }
        if let Some(copy) = copy {
            write_record(copy, sha256)?;
        } else {
            let _ = std::fs::remove_dir_all(dir.path().join("deals-by-year"));
            let kinds = ["commercial-2099", "factory-2099", sha256];
            write_deals(dir.path(), &kinds.map(|part| (part, deal)))?;
        }
        let (status, tag) = ask_again(&app()?, uri, &held).await?;
        assert_eq!(status, StatusCode::OK, "{sha256} is a new copy");
        assert_ne!(tag, held);
        assert_eq!(
            ask_again(&app()?, uri, &tag).await?.0,
            StatusCode::NOT_MODIFIED
        );
        held = tag;
    }
    Ok(())
}

/// The same copies in another edition make another answer, for the edge gives the body it holds with the headers it came
/// with; an unchanged one names its edition too.
#[tokio::test]
async fn an_answer_names_its_edition_and_is_another_in_another() -> Outcome {
    let (_, dir) = state_with("")?;
    write_record(&dir.path().join("parcels.duckdb"), "parcels-1")?;
    // Tagged by its copies, and by its body.
    let mut held = [("/v1/regions", "\"none\""), ("/healthz", "\"none\"")]
        .map(|(uri, tag)| (uri, tag.to_owned()));
    for edition in ["209911-30", "209912-31"] {
        let left = serde_json::json!({"edition": edition, "files": {}});
        std::fs::write(dir.path().join("edition.json"), left.to_string())?;
        let app = router(AppState::open(&settings_of(&dir, None))?);
        for (uri, tag) in &mut held {
            for status in [StatusCode::OK, StatusCode::NOT_MODIFIED] {
                let request = Request::get(*uri).header(header::IF_NONE_MATCH, tag.as_str());
                let answer = app.clone().oneshot(request.body(Body::empty())?).await?;
                assert_eq!(answer.status(), status, "{uri} in {edition}");
                assert_eq!(answer.headers()["Foundation-Parcel-Edition"], edition);
                *tag = answer.headers()[header::ETAG].to_str()?.to_owned();
            }
        }
        // What a listing is placed by: an edition that has no such place says which one it is too.
        for (uri, status) in [
            ("/v1/places/none", StatusCode::NOT_FOUND),
            ("/v1/regions:lookup?codes=9999910001", StatusCode::OK),
        ] {
            let request = Request::get(uri).body(Body::empty())?;
            let answer = app.clone().oneshot(request).await?;
            assert_eq!(answer.status(), status, "{uri} in {edition}");
            assert_eq!(answer.headers()["Foundation-Parcel-Edition"], edition);
        }
    }
    Ok(())
}
