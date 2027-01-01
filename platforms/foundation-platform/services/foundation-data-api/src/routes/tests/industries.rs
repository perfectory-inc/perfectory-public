use anyhow::Result;
use axum::http::{header, StatusCode};
use serde_json::{json, Value};

use super::{get, opening, service_on, tag};
use crate::serving::shelf::{dataset, Dataset};
use crate::serving::{FACTORY_REGION, REGION};

/// Two 시군구 and the 법정동 of one, with the factories the map cannot tell the industry or the place of.
fn counted() -> Result<Vec<Dataset>> {
    let region = |code: &str, name: &str, at: Option<f64>| {
        let full_name = format!("가상도 {name}");
        json!({ "key": code, "name": name, "full_name": full_name, "lat": at, "lon": at })
    };
    let factories = |code: &str, unknown_industry: i64, unplaced: i64| json!({ "key": code, "unknown_industry": unknown_industry, "unplaced": unplaced });
    Ok(vec![
        dataset(
            REGION,
            &[
                region("9999800000", "나상시", Some(0.25)),
                region("9999900000", "가상시", Some(0.5)),
                region("9999910000", "가상시 가동", None),
                region("9999910001", "가상시 가동 가리", None),
            ],
        )?,
        dataset(
            FACTORY_REGION,
            &[
                factories("0000000000", 7, 8),
                // No region in force has the code.
                factories("9999810100", 10, 20),
                factories("9999900000", 5, 6),
                factories("9999910000", 1, 2),
                factories("9999910001", 3, 4),
            ],
        )?,
    ])
}

fn told(code: &str, name: &str, at: Option<f64>, [unknown, unplaced]: [i64; 2]) -> Value {
    json!({
        "code": code, "name": name, "lat": at, "lon": at,
        "unknown_industry_factory_count": unknown, "unplaced_factory_count": unplaced,
    })
}

#[tokio::test]
async fn the_factories_the_map_cannot_tell_are_counted_by_region() -> Result<()> {
    let (_shelf, _keeper, app) = service_on(counted()?).await?;
    let (status, headers, sigungus) =
        get(&app, "/v1/industries/regions?level=sigungu", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(
        sigungus,
        json!({
            "regions": [
                told("99998", "가상도 나상시", Some(0.25), [10, 20]),
                told("99999", "가상도 가상시", Some(0.5), [9, 12]),
            ],
            "no_region_factory_count": 8,
        })
    );
    let dongs = "/v1/industries/regions?level=dong&under=";
    assert_eq!(
        get(&app, &format!("{dongs}99999"), None).await?.2,
        json!({
            "regions": [told("99999100", "가상도 가상시 가동", None, [4, 6])],
            // The 시군구 is all their address says.
            "no_region_factory_count": 6,
        })
    );
    assert_eq!(
        get(&app, &format!("{dongs}99998"), None).await?.2,
        json!({ "regions": [], "no_region_factory_count": 0 })
    );
    Ok(())
}

#[tokio::test]
async fn the_factories_are_counted_by_a_level_of_regions_alone() -> Result<()> {
    let (_shelf, _keeper, app) = service_on(counted()?).await?;
    for refused in [
        "level=dong",
        "level=sigungu&under=99999",
        "level=ri",
        "level=dong&under=9999",
        "level=dong&under=9999a",
    ] {
        let uri = format!("/v1/industries/regions?{refused}");
        let (status, headers, _) = get(&app, &uri, None).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{refused}");
    }
    Ok(())
}

/// They are the release's own, so no edition is waited for.
#[tokio::test]
async fn every_industry_is_told_under_its_division_with_the_words_said_for_it() -> Result<()> {
    let (_shelf, _keeper, app) = opening(Vec::new()).await?;
    let (status, headers, answer) = get(&app, "/v1/industries", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/json");
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-cache");
    assert_eq!(
        answer["popular"][0],
        json!({ "term": "도금", "code": "25922", "name": "도금업" })
    );
    assert_eq!(answer["divisions"][0]["code"], "01");
    assert_eq!(answer["divisions"][0]["name"], "농업");
    assert_eq!(
        answer["divisions"][0]["industries"][0]["code"], "01110",
        "by code"
    );
    let mut industries = 0;
    for division in answer["divisions"].as_array().into_iter().flatten() {
        let under = division["code"].as_str().unwrap_or_default();
        for industry in division["industries"].as_array().into_iter().flatten() {
            let code = industry["code"].as_str().unwrap_or_default();
            assert!(code.starts_with(under) && code.len() == 5, "{code}");
            industries += 1;
        }
    }
    let codes = foundation_shared_kernel::industry_codes::industry_codes()?;
    assert_eq!(industries, codes.of_length(5).count());

    let (again, _, _) = get(&app, "/v1/industries", Some(tag(&headers)?)).await?;
    assert_eq!(again, StatusCode::NOT_MODIFIED);
    Ok(())
}
