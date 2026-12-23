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
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("search.key"), "synthetic")?;
    std::fs::write(dir.path().join("said-names.json"), "{}")?;
    write_copy(&dir.path().join("parcels.duckdb"), more)?;
    let settings = DataApiSettings {
        listen: "127.0.0.1:0".to_owned(),
        search_url: "http://127.0.0.1:9".to_owned(),
        serving_dir: dir.path().to_string_lossy().into_owned(),
        copy_store: None,
        copy_region: None,
        copy_prefix: None,
        sido: Vec::new(),
    };
    Ok((AppState::open(&settings)?, dir))
}

fn write_copy(path: &std::path::Path, more: &str) -> Outcome {
    let copy = duckdb::Connection::open(path)?;
    copy.execute_batch(
        "CREATE TABLE parcel_codes AS SELECT * FROM (VALUES \
           ('9999910101100010000', 'p1'), ('9999910101100020000', 'p2')) AS t(pnu, place_id); \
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
         CREATE TABLE region_moves AS SELECT * FROM (VALUES \
           ('9999920000', '9999910000', 'current'), ('9999930000', NULL, 'split')) \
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
           AS t(sigungu, road_name, main_no, sub_no, underground, pnu, place_id);",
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
    let (status, _, redirected) = get(&app, "/v1/places/p3").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(redirected["redirect_to"], "p1");
    assert!(redirected["document"].is_null());
    assert_eq!(get(&app, "/v1/places/none").await?.0, StatusCode::NOT_FOUND);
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
