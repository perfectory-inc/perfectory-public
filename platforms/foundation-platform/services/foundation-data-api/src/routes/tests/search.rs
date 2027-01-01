//! The search: names from the engine, the parcels of a number from the files.

use std::sync::Arc;

use anyhow::Result;
use axum::http::{header, StatusCode};
use axum::routing::{get as got, post};
use axum::{Json, Router};
use meilisearch_sdk::client::Client;
use serde_json::{json, Value};

use super::{edition, get, opening_beside, BORN_IN, LAND, PNU};
use crate::search::{search, Engine};

/// The service beside an engine at `url`.
async fn service(url: &str) -> Result<Router> {
    let engine = Engine {
        client: Client::new(url, Some("key"))?,
        index: "names".into(),
        kinds: Arc::from(["region".to_owned()]),
        road_kind: "road".into(),
        synonyms: Arc::default(),
    };
    let beside = Router::new()
        .route("/v1/search", got(search))
        .with_state(engine);
    let mut datasets = edition("대", "2026-12-30")?;
    for dataset in &mut datasets {
        if dataset.name == crate::serving::PARCEL_NUMBER {
            let numbered = json!({
                "key": PNU, "born_in": BORN_IN, "place_id": LAND, "pnu": "", "status": "standing", "now_at": "",
            });
            *dataset = crate::serving::shelf::dataset(dataset.name, &[numbered])?;
        }
    }
    let (_shelf, keeper, app) = opening_beside(datasets, beside).await?;
    keeper.look().await;
    Ok(app)
}

#[tokio::test]
async fn a_lot_number_is_answered_with_the_edition_its_parcels_are_of() -> Result<()> {
    let found = |hits: Value| json!({ "hits": hits, "processingTimeMs": 0, "query": "" });
    let dong = json!([{
        "name_id": "region:9999910100", "name": "다상동", "display_name": "가상도 나상시 다상동",
        "legal_dong_code": "9999910100",
    }]);
    let answer = json!({ "results": [found(json!([])), found(dong), found(json!([]))] });
    let engine = Router::new().route(
        "/multi-search",
        post(move || async move { Json(answer.clone()) }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move { axum::serve(listener, engine).await });

    let app = service(&url).await?;
    let (status, headers, answer) = get(
        &app,
        "/v1/search?q=%EB%8B%A4%EC%83%81%EB%8F%99%2012-3",
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-cache");
    assert_eq!(answer["query"], "다상동 12-3");
    assert_eq!(answer["groups"], json!([{ "kind": "region", "hits": [] }]));
    let lot = &answer["lots"][0];
    assert_eq!((&lot["pnu"], &lot["place_id"]), (&json!(PNU), &json!(LAND)));
    assert_eq!(lot["label"], "가상도 나상시 다상동 12-3");
    Ok(())
}

/// Names alone are the engine's to tell.
#[tokio::test]
async fn a_dead_engine_takes_the_search_with_it_and_nothing_else() -> Result<()> {
    let app = service("http://127.0.0.1:9").await?;
    let (status, headers, answer) = get(&app, "/v1/search?q=a", None).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(headers.contains_key(header::RETRY_AFTER));
    assert_eq!(answer, json!({ "error": "search is unavailable" }));
    for path in [
        format!("/v1/parcels/{PNU}"),
        format!("/v1/places/{LAND}"),
        "/v1/regions".to_owned(),
    ] {
        assert_eq!(get(&app, &path, None).await?.0, StatusCode::OK, "{path}");
    }
    let (status, ..) = get(&app, "/v1/search?q=", None).await?;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "no question is no matter of the engine"
    );
    Ok(())
}
