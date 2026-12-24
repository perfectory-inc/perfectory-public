//! What the listing service's store tests share: the logins, a seeded writer and a member, and one request to the router.

use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use foundation_disposable_database::TestResult;
use foundation_listing_api::{filter::Queryables, router, schema, AppState, Writer};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;

/// The login production gives the listing service.
pub const LISTING: &str = "foundation_listing";
/// The erasure run's.
pub const ERASER: &str = "foundation_listing_eraser";

/// The writer of a version a test seeds straight into the store.
pub const SEEDED: Writer<'static> = Writer {
    member: None,
    part: "system",
    action: "seed",
};

/// Signs `member` up in the store, and into `office` when one is named: whose listings the public sees.
pub async fn acts(pool: &PgPool, member: Uuid, office: Option<Uuid>) -> TestResult<()> {
    for sql in [
        "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $1::text)",
        "INSERT INTO member.member_version (member_id, version, kind) VALUES ($1, 1, 'person')",
    ] {
        sqlx::query(sql).bind(member).execute(pool).await?;
    }
    if let Some(office) = office {
        sqlx::query(
            "INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number) \
             VALUES ($1, 'brokerage', '99999', $1::text)",
        )
        .bind(office)
        .execute(pool)
        .await?;
        joins(pool, member, office).await?;
    }
    Ok(())
}

/// Puts `member` in `office` as its broker.
pub async fn joins(pool: &PgPool, member: Uuid, office: Uuid) -> TestResult<()> {
    sqlx::query(
        "INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through) \
         VALUES ($1, $2, 1, 'broker', true, 'staff')",
    )
    .bind(office)
    .bind(member)
    .execute(pool)
    .await?;
    Ok(())
}

pub fn fields() -> Value {
    json!({
        "primary_pnu": "9999910100100010000",
        "asset_type": "land",
        "transaction_method": "direct",
        "deal_type": "sale",
        "visibility": "public",
        "scope": "all",
        "sale_price_krw": 1_000_000_000,
        "assets": [{ "asset_type": "land", "is_primary": true, "order_number": 1, "pnu": "9999910100100010000" }]
    })
}

/// One request: its status, its `ETag` and its body.
pub async fn ask(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    if_match: Option<&str>,
    body: Option<&Value>,
) -> TestResult<(StatusCode, Option<String>, Value)> {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(tag) = if_match {
        request = request.header(header::IF_MATCH, tag);
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let response = app
        .clone()
        .oneshot(
            request
                .header(header::CONTENT_TYPE, "application/json")
                .body(body)?,
        )
        .await?;
    let status = response.status();
    let tag = response
        .headers()
        .get(header::ETAG)
        .and_then(|tag| tag.to_str().ok())
        .map(str::to_owned);
    let bytes = to_bytes(response.into_body(), 1 << 20).await?;
    Ok((
        status,
        tag,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    ))
}

pub fn app_without_writes(pool: PgPool) -> TestResult<Router> {
    Ok(router(AppState {
        pool,
        places: None,
        queryables: Arc::new(Queryables::from_contract(&schema()?)?),
        writes: None,
        photos: None,
    }))
}
