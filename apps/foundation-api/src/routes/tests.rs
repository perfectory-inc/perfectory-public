use super::{
    canonical_route_label, cors_allowed_origins_from, enforce_concurrency_limit,
    parse_cors_origins, readiness_status, router,
};
use crate::identity_authorization::{
    AuthorizedPrincipal, IdentityAuthorization, IdentityAuthorizationError,
};
use crate::state::AppState;
use crate::traffic::{TrafficConfig, TrafficRuntime};
use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::middleware;
use axum::routing::get;
use axum::Router;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tower::ServiceExt;

async fn slow_test_handler() -> StatusCode {
    tokio::time::sleep(Duration::from_millis(200)).await;
    StatusCode::OK
}

mod audit;
mod cors_and_labels;
mod health;
mod lineage_review;
mod map_edits;
mod route_policies;
mod routing;
mod run_now;
