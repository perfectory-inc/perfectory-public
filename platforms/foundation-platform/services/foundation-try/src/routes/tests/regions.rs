use anyhow::Result;
use axum::http::StatusCode;
use axum::Router;
use serde_json::{json, Value};

use super::{get, service_on};
use crate::serving::shelf::dataset;
use crate::serving::{OTHER_CODE, REGION, REGION_MOVE};

/// A 시도 down to one 리; a code that became the 읍면동's whole, one that split, and two that became the 리's.
async fn service(more: &[(&str, &str, &str)]) -> Result<Router> {
    let mut regions = vec![
        json!({ "key": "9900000000", "name": "가상도", "full_name": "가상도", "lat": 36.1235, "lon": 127.1235 }),
        json!({ "key": "9999900000", "name": "가상시", "full_name": "가상도 가상시", "lat": 36.1235, "lon": 127.1235 }),
        json!({ "key": "9999910000", "name": "가동", "full_name": "가상도 가상시 가동", "lat": null, "lon": null }),
        json!({ "key": "9999910001", "name": "가리", "full_name": "가상도 가상시 가동 가리", "lat": null, "lon": null }),
    ];
    regions.extend(more.iter().map(|(code, name, full_name)| {
        json!({ "key": code, "name": name, "full_name": full_name, "lat": null, "lon": null })
    }));
    let datasets = vec![
        dataset(REGION, &regions)?,
        dataset(
            REGION_MOVE,
            &[
                json!({ "key": "9999920000", "now": "9999910000", "full_name": "" }),
                json!({ "key": "9999930000", "now": null, "full_name": "" }),
                json!({ "key": "9999940001", "now": "9999910001", "full_name": "" }),
                json!({ "key": "9999940002", "now": "9999910001", "full_name": "" }),
            ],
        )?,
        dataset(
            OTHER_CODE,
            &[
                json!({ "key": "9999920000", "code": "9999910000" }),
                json!({ "key": "9999950101", "code": "9999910101" }),
            ],
        )?,
    ];
    let (_shelf, _keeper, app) = service_on(datasets).await?;
    Ok(app)
}

fn codes(answer: &Value) -> Vec<&str> {
    let regions = answer["regions"].as_array().into_iter().flatten();
    regions
        .filter_map(|region| region["code"].as_str())
        .collect()
}

#[tokio::test]
async fn regions_list_children_and_follow_a_renumbered_parent() -> Result<()> {
    let app = service(&[]).await?;
    let (status, headers, top) = get(&app, "/v1/regions", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(codes(&top), ["99"]);
    let (_, _, sigungu) = get(&app, "/v1/regions?parent=99", None).await?;
    assert_eq!(
        sigungu,
        json!({ "parent": "99", "resolved_parent": null, "regions": [{
            "code": "99999", "legal_dong_code": "9999900000", "level": "sigungu",
            "name": "가상시", "full_name": "가상도 가상시", "lat": 36.1235, "lon": 127.1235,
        }] })
    );
    let (_, _, dongs) = get(&app, "/v1/regions?parent=99999", None).await?;
    assert_eq!(codes(&dongs), ["99999100"]);
    let (status, _, ri) = get(&app, "/v1/regions?parent=99999200", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        ri,
        json!({ "parent": "99999200", "resolved_parent": "99999100", "regions": [{
            "code": "9999910001", "legal_dong_code": "9999910001", "level": "ri",
            "name": "가리", "full_name": "가상도 가상시 가동 가리", "lat": null, "lon": null,
        }] })
    );
    for (parent, refused) in [
        ("99999300", StatusCode::NOT_FOUND),
        ("98", StatusCode::NOT_FOUND),
        ("999", StatusCode::BAD_REQUEST),
        ("9999910001", StatusCode::BAD_REQUEST),
        ("9a", StatusCode::BAD_REQUEST),
    ] {
        let (status, _, _) = get(&app, &format!("/v1/regions?parent={parent}"), None).await?;
        assert_eq!(status, refused, "{parent}");
    }
    Ok(())
}

#[tokio::test]
async fn a_code_answers_with_the_region_it_stands_for_today() -> Result<()> {
    let app = service(&[]).await?;
    let (status, _, answer) = get(
        &app,
        "/v1/regions:lookup?codes=9999920000,9999910001,9999930000,9899910000,9999910001",
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        answer,
        json!({ "found": [
            {
                "asked": "9999920000",
                "region": {
                    "code": "99999100", "legal_dong_code": "9999910000", "level": "legal_dong",
                    "name": "가동", "full_name": "가상도 가상시 가동", "lat": null, "lon": null,
                },
                // Renumbered whole; its parcels are registered under the code of today.
                "former_code": "9999920000",
                "registered_codes": ["9999910000"],
            },
            {
                "asked": "9999910001",
                "region": {
                    "code": "9999910001", "legal_dong_code": "9999910001", "level": "ri",
                    "name": "가리", "full_name": "가상도 가상시 가동 가리", "lat": null, "lon": null,
                },
                // Two became it: neither is the same land.
                "former_code": null,
                "registered_codes": [],
            },
            // It split: no one region is it.
            { "asked": "9999930000", "region": null, "former_code": null, "registered_codes": [] },
            // No region has the code.
            { "asked": "9899910000", "region": null, "former_code": null, "registered_codes": [] },
        ] })
    );

    let many = vec!["9999910000"; 201].join(",");
    let (status, _, _) = get(&app, &format!("/v1/regions:lookup?codes={many}"), None).await?;
    assert_eq!(status, StatusCode::OK, "one code, however often");
    let many: Vec<String> = (0..201).map(|n| format!("99999{n:05}")).collect();
    for refused in ["", "99999", "9999910000,", "99999100ab", &many.join(",")] {
        let (status, _, _) =
            get(&app, &format!("/v1/regions:lookup?codes={refused}"), None).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    }
    Ok(())
}

/// 2026-12-22: 세종 has a 시군구 row alone, so the 시도 list left it out and its dongs could not be reached.
#[tokio::test]
async fn a_single_tier_city_is_a_sido_and_its_one_sigungu() -> Result<()> {
    let app = service(&[
        ("9811000000", "나상시", "나상시"),
        ("9811010100", "나동", "나상시 나동"),
        ("9711000000", "다구", "다상도 다구"),
        ("9998000000", "라시", "라시"),
    ])
    .await?;
    let (_, _, top) = get(&app, "/v1/regions", None).await?;
    assert_eq!(
        codes(&top),
        ["98", "99"],
        "97's 시군구 names a 시도 above it, and 99980 has one: gaps in the names, no cities"
    );
    assert_eq!(top["regions"][0]["level"], "sido");
    let (_, _, city) = get(&app, "/v1/regions?parent=98", None).await?;
    assert_eq!(codes(&city), ["98110"]);
    let (_, _, dongs) = get(&app, "/v1/regions?parent=98110", None).await?;
    assert_eq!(codes(&dongs), ["98110101"]);
    let (status, _, _) = get(&app, "/v1/regions?parent=97", None).await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    Ok(())
}
