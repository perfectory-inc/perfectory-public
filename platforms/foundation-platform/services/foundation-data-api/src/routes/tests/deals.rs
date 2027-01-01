//! The deals, over their files by year as the init leaves them and an edition's regions and boundaries.

use std::path::Path;

use anyhow::Result;
use axum::http::{header, StatusCode};
use axum::Router;
use serde_json::{json, Map, Value};

use super::{get, opening_beside, tag};
use crate::deal_years::Deals;
use crate::serving::shelf::{dataset, edge, Dataset};
use crate::serving::{COMPLEX_EDGE, COMPLEX_REGION, REGION, REGION_MOVE};
use crate::IndexContract;

/// The 법정동 `code` the complex `id` is in: whether it is in another too, and whether its boundary says so.
fn within(id: &str, code: &str, [partial, drawn]: [bool; 2]) -> Value {
    json!({ "key": id, "code": code, "partial": partial, "drawn": drawn })
}

/// An edition of one 동 with its 리, 9999920000 renumbered into it, and two complexes side by side.
fn edition(known: &[Value]) -> Result<Vec<Dataset>> {
    let region = |code: &str, name: &str, full_name: &str, at: Option<[f64; 2]>| {
        let [lat, lon] = at.map_or([None; 2], |at| at.map(Some));
        json!({ "key": code, "name": name, "full_name": full_name, "lat": lat, "lon": lon })
    };
    let at = Some([36.1235, 127.1235]);
    let moved = |code: &str, now: &str| json!({ "key": code, "now": now, "full_name": "" });
    let side = |id: &str, lon: f64| edge(id, "", [lon, 36.1234, lon, 36.1236]);
    let mut datasets = vec![
        dataset(
            REGION,
            &[
                region("9900000000", "가상도", "가상도", at),
                region("9999900000", "가상시", "가상도 가상시", at),
                region("9999910000", "가동", "가상도 가상시 가동", None),
                region("9999910001", "가리", "가상도 가상시 가동 가리", None),
            ],
        )?,
        dataset(
            REGION_MOVE,
            &[
                moved("9999920000", "9999910000"),
                moved("9999930000", ""),
                moved("9999940001", "9999910001"),
            ],
        )?,
        dataset(
            COMPLEX_EDGE,
            &[
                side("c1", 127.1234),
                side("c1", 127.1236),
                side("c2", 127.1236),
                side("c2", 127.1238),
            ],
        )?,
    ];
    if !known.is_empty() {
        datasets.push(dataset(COMPLEX_REGION, known)?);
    }
    Ok(datasets)
}

/// The routes over the deals in `dir` and [`edition`].
async fn service(dir: &Path, known: &[Value]) -> Result<Router> {
    let deals = Deals::open(&IndexContract::read()?, dir, Some("r1"))?;
    let (_shelf, keeper, app) = opening_beside(edition(known)?, deals.routes()).await?;
    keeper.look().await;
    Ok(app)
}

/// Leaves the deals of `parts` (a name, the rows of its table) in the service's directory `dir`, as the init does.
fn write_deals(dir: &std::path::Path, parts: &[(&str, &str)]) -> Result<()> {
    let dir = dir.join("deals-by-year");
    std::fs::create_dir_all(&dir)?;
    let mut record = Map::new();
    for (part, rows) in parts {
        let table = part.split_once('-').map_or(*part, |(table, _)| table);
        let connection = duckdb::Connection::open(dir.join(format!("{part}.part")))?;
        let sql = match table {
            "placed" => placed_sql(rows),
            "mapped" => mapped_sql(rows),
            _ => year_sql(table, rows),
        };
        connection.execute_batch(&sql)?;
        let file = json!({"key": part, "sha256": part, "bytes": 1, "previous": null});
        record.insert((*part).to_owned(), file);
    }
    std::fs::write(
        dir.join("parts.json"),
        json!({ "parts": record }).to_string(),
    )?;
    Ok(())
}

/// The columns the deals' lane works out of a deal, as SQL: the place of its zoning's group is `zone`.
fn told(zone: usize) -> String {
    let price = include_str!("../../../../../config/deal-price.sql");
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
async fn the_dongs_a_complex_stands_in_say_how_they_are_known() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let known = [
        within("c1", "9999910001", [false, true]),
        within("c2", "9999910000", [false, false]),
        within("c3", "9999940000", [true, false]),
        within("c4", "9999910001", [false, false]),
    ];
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
    let app = service(dir.path(), &known).await?;
    let ask = async |asked: &str| -> Result<Value> {
        let (status, _, answer) =
            get(&app, &format!("/v1/deals?kind=factory&{asked}"), None).await?;
        assert_eq!(status, StatusCode::OK, "{asked}");
        Ok(answer)
    };
    let both = ask("complex_ids=c1,c2").await?;
    assert_eq!(
        both["regions"],
        json!([
            {"legal_dong_code": "9999910001", "name": "가리", "full_name": "가상도 가상시 가동 가리",
             "chosen_by": "boundary"},
            {"legal_dong_code": "9999910000", "name": "가동", "full_name": "가상도 가상시 가동",
             "chosen_by": "official_source"}
        ])
    );
    let one = ask("complex_ids=c1").await?;
    let shared = ask("complex_ids=c1,c4").await?;
    assert_eq!(
        shared["regions"], one["regions"],
        "the boundary of one of them is enough"
    );
    let whole = ask("complex_ids=c2").await?;
    assert_eq!(one["years"][0]["deal_count"], 1);
    assert_eq!(whole["years"][0]["deal_count"], 2);
    assert_eq!(whole["years"], both["years"], "a 읍 is all its 리");
    // Its 법정동 is known and no deal was reported there, which is not a 법정동 nobody knows.
    let no_deal = ask("complex_ids=c3").await?;
    assert_eq!(no_deal["regions"].as_array().map(Vec::len), Some(1));
    assert_eq!(no_deal["years"], json!([]));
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
            assert_eq!(answer[part], json!([]), "{nowhere}");
        }
    }
    Ok(())
}

/// c1 lies about 127.1235 and c2 about 127.1237, side by side.
#[tokio::test]
async fn a_deal_is_inside_a_complex_when_every_parcel_it_may_be_on_is() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let known = [within("c1", "9999910001", [false, true])];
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
    let before = service(dir.path(), &known).await?;
    let (status, _, not_yet) = get(&before, "/v1/deals?kind=land&complex_ids=c1", None).await?;
    assert_eq!(status, StatusCode::OK, "before the part is written");
    assert_eq!(not_yet["inside"], Value::Null);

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
    let app = service(dir.path(), &known).await?;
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
        let (_, _, answer) = get(&app, &format!("/v1/deals?kind={asked}"), None).await?;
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
        assert_eq!(inside["undrawn_complex_ids"], json!(undrawn), "{asked}");
        let regions: Vec<_> = answer["regions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|region| [&region["legal_dong_code"], &region["chosen_by"]])
            .collect();
        assert_eq!(
            json!(regions),
            json!([["9999910001", "boundary"], ["9999910101", "inside_deals"]]),
            "the 동 of a deal inside is counted whatever the kind: {asked}"
        );
    }
    let (_, _, answer) = get(&app, "/v1/deals?kind=factory&complex_ids=c1", None).await?;
    assert_eq!(answer["years"][0]["deal_count"], 2);
    let (_, _, answer) = get(&app, "/v1/deals?kind=land&complex_ids=c1&zone=other", None).await?;
    assert_eq!(answer["inside"]["deal_count"], 2, "none names a zoning");
    let (_, _, answer) = get(
        &app,
        "/v1/deals?kind=land&complex_ids=c1&zone=industrial",
        None,
    )
    .await?;
    assert_eq!(answer["inside"]["deal_count"], 0);
    assert_eq!(answer["inside"]["unknown_place_count"], 0);
    for no_boundary in ["complex_ids=c9", "legal_dong_code=9999910001"] {
        let (_, _, answer) = get(&app, &format!("/v1/deals?kind=land&{no_boundary}"), None).await?;
        assert_eq!(answer["inside"], Value::Null, "{no_boundary}");
    }
    Ok(())
}

/// A unit is priced over its own area, anything else over its land, the deals and the year alike.
fn priced_by_what_was_sold(kind: &str, answer: &Value) {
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
async fn deals_of_a_kind_are_every_one_of_the_dong_or_the_complex() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let known = [within("c1", "9999910001", [false, true])];
    let before = service(dir.path(), &known).await?;
    let (status, ..) = get(&before, "/v1/deals?kind=land&complex_ids=c1", None).await?;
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
    let app = service(dir.path(), &known).await?;
    let prices = |answer: &Value| -> Vec<i64> {
        let deals = answer["deals"].as_array();
        deals
            .into_iter()
            .flatten()
            .filter_map(|deal| deal["deal_amount_10k_krw"].as_i64())
            .collect()
    };
    let counts = |answer: &Value| -> Vec<(i64, i64)> {
        let years = answer["years"].as_array();
        years
            .into_iter()
            .flatten()
            .filter_map(|year| Some((year["year"].as_i64()?, year["deal_count"].as_i64()?)))
            .collect()
    };
    let (_, _, town) = get(&app, "/v1/deals?kind=land&legal_dong_code=9999910000", None).await?;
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
        get(&app, "/v1/deals?kind=land&legal_dong_code=9999920000", None).await?;
    assert_eq!(
        by_former_code, town,
        "asked for by the code it had, a 법정동 answers the same"
    );
    let (_, _, year) = get(
        &app,
        "/v1/deals?kind=land&legal_dong_code=9999910000&year=2098",
        None,
    )
    .await?;
    assert_eq!((prices(&year), counts(&year)), (vec![1], counts(&town)));
    let zoned = "/v1/deals?kind=land&legal_dong_code=9999910000&zone=industrial";
    let (_, _, zoned) = get(&app, zoned, None).await?;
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
    let (_, _, of_parcel) = get(&app, of_parcel, None).await?;
    assert_eq!(of_parcel["zone"], "planned_management");
    assert_eq!(prices(&of_parcel), prices(&town));
    for (kind, of_complex) in [
        ("land", vec![3, 2]),
        ("commercial", vec![7]),
        ("factory", vec![8]),
    ] {
        let uri = format!("/v1/deals?kind={kind}&complex_ids=c1");
        let (_, _, answer) = get(&app, &uri, None).await?;
        assert_eq!(prices(&answer), of_complex, "{kind}");
        priced_by_what_was_sold(kind, &answer);
        assert_eq!(answer["regions"][0]["chosen_by"], "boundary");
    }
    Ok(())
}

/// The service with six factory deals, three of them on two parcels of one square and one in the next. The newest contract
/// is a year and a day after the oldest.
async fn mapped_service() -> Result<(Router, tempfile::TempDir)> {
    let dir = tempfile::tempdir()?;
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
    Ok((service(dir.path(), &[]).await?, dir))
}

#[tokio::test]
async fn the_map_has_every_regions_last_year_from_afar() -> Result<()> {
    let (app, _dir) = mapped_service().await?;
    let (status, _, towns) = get(
        &app,
        "/v1/deals/regions?kind=factory&level=legal_dong",
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        towns["regions"],
        json!([{
            "code": "99999100", "name": "가동", "lat": null, "lon": null, "deal_count": 5,
            "whole_price": {"basis": "land", "deal_count": 5, "median_10k_krw_per_m2": 300.0}, "zone": null,
            "whole_price_by_building": {"basis": "building", "deal_count": 5, "median_10k_krw_per_m2": 30.0},
            "unit_price": {"basis": "building", "deal_count": 0, "median_10k_krw_per_m2": null}, "placed_deal_count": 3
        }]),
        "its 리 and the code that became it count, the masked lots too; not the deal of over a year before the newest"
    );
    let (_, _, shops) = get(
        &app,
        "/v1/deals/regions?kind=commercial&level=legal_dong",
        None,
    )
    .await?;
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
            &json!({"basis": "building", "deal_count": 5, "median_10k_krw_per_m2": 30.0})
        ),
        "a unit's price is not one of the land, nor of a building sold whole"
    );
    let (_, _, cities) = get(&app, "/v1/deals/regions?kind=factory&level=sigungu", None).await?;
    let city = &cities["regions"][0];
    assert_eq!(
        (&city["code"], &city["deal_count"], &city["lat"]),
        (&"99999".into(), &5.into(), &36.1235.into())
    );
    assert_eq!(cities["to"], towns["to"]);
    let (_, _, none_of_a_year) =
        get(&app, "/v1/deals/regions?kind=land&level=sigungu", None).await?;
    assert!(none_of_a_year["to"].is_null());
    for wrong in ["kind=factory", "kind=factory&level=ri", "level=sigungu"] {
        let uri = format!("/v1/deals/regions?{wrong}");
        assert_eq!(
            get(&app, &uri, None).await?.0,
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_square_of_the_map_lists_its_deals_by_parcel() -> Result<()> {
    let (app, dir) = mapped_service().await?;
    let (status, _, cell) = get(&app, "/v1/deals/cells/14/13977/6426", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        cell["parcels"],
        json!({
            "pnu": ["9999910000100020000", "9999910001100010000"], "place_id": ["p-20000", "p-10000"],
            "lat": [36.1235, 36.1235], "lon": [127.1235, 127.1235], "deal_count": [1, 2]
        })
    );
    let deals = &cell["deals"];
    assert_eq!(deals["amount_10k_krw"], json!([300, 100, 9000]));
    assert_eq!(deals["price_10k_krw_per_m2"], json!([33.33, 10.0, 9000.0]));
    assert_eq!(
        deals["price_basis"],
        json!(["land", "building", "land"]),
        "a unit has no land of its own"
    );
    assert_eq!(deals["sold"], json!(["whole", "unit", "share"]));
    assert_eq!(deals["kind"], json!(["factory", "factory", "factory"]));
    assert_eq!(cell["left_out_deal_count"], 0);
    let (_, _, beside) = get(&app, "/v1/deals/cells/14/13978/6426", None).await?;
    assert_eq!(beside["parcels"]["deal_count"], json!([1]));
    assert_eq!(beside["deals"]["sold"], json!(["unknown"]));
    assert_eq!(
        (
            &beside["deals"]["price_10k_krw_per_m2"],
            &beside["deals"]["price_basis"]
        ),
        (&json!([null]), &json!([null])),
        "what was sold is not guessed"
    );
    let (status, _, empty) = get(&app, "/v1/deals/cells/14/1/1", None).await?;
    assert_eq!(
        (status, &empty["parcels"]["pnu"]),
        (StatusCode::OK, &json!([]))
    );
    let (status, ..) = get(&app, "/v1/deals/cells/14/x/1", None).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        get(&app, "/v1/deals/cells/13/1/1", None).await?.0,
        StatusCode::NOT_FOUND
    );

    // The service is deployed before the lane writes the first of these files: that is not a map without deals.
    std::fs::remove_dir_all(dir.path().join("deals-by-year"))?;
    write_deals(
        dir.path(),
        &["commercial-1", "factory-1", "land-1"]
            .map(|part| (part, "('9999910001', '2099-01-01', 1, 1, 1, '1')")),
    )?;
    let before = service(dir.path(), &[]).await?;
    let (status, ..) = get(&before, "/v1/deals/cells/14/13977/6426", None).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn a_question_of_deals_that_is_not_one_is_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let app = service(dir.path(), &[]).await?;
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
        assert_eq!(
            get(&app, &uri, None).await?.0,
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }
    Ok(())
}

/// An answer is made of the release, the edition and the deals' files: a new one of any changes it.
#[tokio::test]
async fn deals_held_are_unchanged_until_the_edition_or_the_deals_are_new_ones() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let uri = "/v1/deals?kind=land&legal_dong_code=9999910000";
    let deal = "('9999910001', '2099-01-01', 1, 1, NULL, '9*')";
    let left = |land: &str| {
        let _ = std::fs::remove_dir_all(dir.path().join("deals-by-year"));
        let parts = ["commercial-2099", "factory-2099", land];
        write_deals(dir.path(), &parts.map(|part| (part, deal)))
    };
    left("land-2098")?;
    let contract = IndexContract::read()?;
    let open = |release: &str| -> Result<Router> {
        Ok(Deals::open(&contract, dir.path(), Some(release))?.routes())
    };
    let (shelf, keeper, app) = opening_beside(edition(&[])?, open("r1")?).await?;
    keeper.look().await;
    let (status, headers, _) = get(&app, uri, None).await?;
    assert_eq!(status, StatusCode::OK);
    let first = tag(&headers)?.to_owned();
    let (status, headers, _) = get(&app, uri, Some(&first)).await?;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache");

    shelf.publish("second", edition(&[])?).await?;
    keeper.look().await;
    let (status, headers, _) = get(&app, uri, Some(&first)).await?;
    assert_eq!(status, StatusCode::OK, "another edition");
    assert_ne!(tag(&headers)?, first);

    left("land-2099")?;
    for (release, why) in [("r1", "other deals"), ("r2", "another release")] {
        let (_shelf, keeper, app) = opening_beside(edition(&[])?, open(release)?).await?;
        keeper.look().await;
        let (status, headers, _) = get(&app, uri, Some(&first)).await?;
        assert_eq!(status, StatusCode::OK, "{why}");
        assert_ne!(tag(&headers)?, first, "{why}");
    }
    Ok(())
}
