use super::*;

#[tokio::test]
async fn router_allows_gongzzang_manifest_preflight() -> Result<(), Box<dyn Error>> {
    let state = Arc::new(AppState::bootstrap_for_test()?);
    let app = router(state);

    let response = app
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/catalog/v1/vector-tiles/runtime-manifest")
                .header(header::ORIGIN, "http://localhost:3000")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some(&HeaderValue::from_static("http://localhost:3000"))
    );
    Ok(())
}

#[tokio::test]
async fn router_allows_gongzzang_preview_preflights() -> Result<(), Box<dyn Error>> {
    let state = Arc::new(AppState::bootstrap_for_test()?);
    let app = router(state);

    let response = app
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/catalog/v1/vector-tiles/runtime-manifest")
                .header(header::ORIGIN, "http://localhost:3900")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some(&HeaderValue::from_static("http://localhost:3900"))
    );
    Ok(())
}
