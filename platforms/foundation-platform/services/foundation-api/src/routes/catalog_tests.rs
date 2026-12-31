use super::ApiError;

// An internal error must not leak server detail (DB DSNs, provider URLs,
// table names) to API clients; the 500 body is opaque and carries a correlation id instead.
#[tokio::test]
async fn internal_error_response_is_opaque_with_correlation_id() {
    use axum::response::IntoResponse;

    let secret_dsn = "postgres://app:s3cr3t@db.internal:5432/foundation_platform";
    let response = ApiError::Internal(format!("connection failed: {secret_dsn}")).into_response();

    assert_eq!(
        response.status(),
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    );
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("collect response body");
    let body = String::from_utf8(bytes.to_vec()).expect("utf8 body");

    assert!(!body.contains("s3cr3t"), "internal detail leaked: {body}");
    assert!(
        !body.contains("postgres://"),
        "internal detail leaked: {body}"
    );
    assert!(
        body.contains("internal server error"),
        "missing opaque message: {body}"
    );
    assert!(
        body.contains("correlation_id"),
        "missing correlation id: {body}"
    );
}
