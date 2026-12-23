use super::*;

#[tokio::test]
async fn health_returns_liveness_json_contract() -> Result<(), Box<dyn Error>> {
    let state = Arc::new(AppState::bootstrap_for_test()?);
    let app = router(state);

    let response = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/healthz")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE),
        Some(&HeaderValue::from_static("application/json"))
    );

    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let payload: serde_json::Value = serde_json::from_slice(&body)?;
    assert_eq!(payload["service"], "foundation-api");
    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["version"], env!("CARGO_PKG_VERSION"));

    Ok(())
}

#[tokio::test]
async fn router_serves_pipeline_graph_registry() -> Result<(), Box<dyn Error>> {
    let state = Arc::new(AppState::bootstrap_for_test()?);
    let app = router(state);

    let response = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/catalog/v1/pipeline-graph")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);

    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let payload: serde_json::Value = serde_json::from_slice(&body)?;
    assert_eq!(payload["schema_version"], 2);
    assert_eq!(
        payload["viewer_policy"]["canonical_store"],
        "foundation-platform"
    );
    assert!(payload["nodes"]
        .as_array()
        .is_some_and(|nodes| nodes.len() >= 32));

    Ok(())
}

#[tokio::test]
async fn register_complex_requires_bearer_token() -> Result<(), Box<dyn Error>> {
    let state = Arc::new(AppState::bootstrap_for_test()?);
    let app = router(state);
    let body = serde_json::json!({
        "official_complex_code": "1234567",
        "name": "테스트산단",
        "kind": "national",
        "primary_bjdong_code": "1111010100",
        "area_m2": 1000
    });

    let response = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/catalog/v1/complexes")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

/// The catalog reads over `catalog.parcel`, `catalog.building` and `catalog.building_unit` are
/// retired: the R2 edge serves those facts, and the tables are dropped once no
/// release reads them. A route coming back would read a table that is gone, so each must stay 404.
#[tokio::test]
async fn retired_postgres_copy_routes_are_not_mounted() -> Result<(), Box<dyn Error>> {
    let state = Arc::new(AppState::bootstrap_for_test()?);
    let id = uuid::Uuid::now_v7();
    let pnu = "9999900101100010000";
    for (method, uri) in [
        (Method::GET, format!("/catalog/v1/parcels/{id}")),
        (Method::PATCH, format!("/catalog/v1/parcels/{id}/kind")),
        (
            Method::GET,
            format!("/catalog/v1/parcels/by-pnu/{pnu}/buildings"),
        ),
        (
            Method::GET,
            format!("/catalog/v1/parcels/by-pnu/{pnu}/units"),
        ),
        (Method::GET, format!("/catalog/v1/buildings/{id}")),
        (Method::GET, format!("/catalog/v1/buildings/{id}/units")),
        (
            Method::GET,
            "/catalog/v1/buildings/by-register-pk/1-1".to_owned(),
        ),
        (
            Method::GET,
            format!("/catalog/v1/complexes/{id}/anchor-summary"),
        ),
    ] {
        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .method(method.clone())
                    .uri(&uri)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {uri}");
    }
    Ok(())
}

#[test]
fn readiness_status_maps_dependency_result_to_http_status() {
    assert_eq!(super::readiness_status(true), StatusCode::OK);
    assert_eq!(
        super::readiness_status(false),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn router_rejects_over_concurrency() -> Result<(), Box<dyn Error + Send + Sync>> {
    let traffic = TrafficConfig {
        request_timeout_ms: 1_000,
        max_concurrency: 1,
        body_limit_bytes: 1_048_576,
    };
    let app = Router::new()
        .route("/slow-test", get(slow_test_handler))
        .layer(middleware::from_fn_with_state(
            TrafficRuntime::new(traffic),
            enforce_concurrency_limit,
        ));

    let first_app = app.clone();
    let first = tokio::spawn(async move {
        first_app
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/slow-test")
                    .body(Body::empty())
                    .map_err(Box::<dyn Error + Send + Sync>::from)?,
            )
            .await
            .map_err(Box::<dyn Error + Send + Sync>::from)
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let overloaded_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/slow-test")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(
        overloaded_response.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    let _ = first
        .await
        .map_err(Box::<dyn Error + Send + Sync>::from)??;

    Ok(())
}
