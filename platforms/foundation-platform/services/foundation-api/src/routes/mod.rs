//! axum 라우터 조립.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, MethodRouter};
use axum::{Json, Router};
use serde::Serialize;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::request_id::{
    MakeRequestUuid, PropagateRequestIdLayer, RequestId, SetRequestIdLayer,
};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::warn;

use crate::identity_authorization::{IdentityAuthorizationError, RequiredPrincipalKind};
use crate::state::{AppState, SchemaReadiness};
use crate::traffic::{TrafficConfig, TrafficRuntime};

const FOUNDATION_PLATFORM_RUNTIME_ENV: &str =
    foundation_shared_kernel::settings::names::RUNTIME_ENV;
const DEFAULT_LOCAL_CORS_ALLOWED_ORIGINS: &str =
    "http://localhost:3000,http://127.0.0.1:3000,http://localhost:3900,http://127.0.0.1:3900";

mod api_error;
pub mod catalog;
mod catalog_openapi;
mod data_catalog;
mod lineage_review;
mod normalization;
pub mod pipeline_graph;

use api_error::ApiError;

pub use catalog_openapi::catalog_openapi_document;
pub use data_catalog::data_catalog_openapi_document;
pub use lineage_review::lineage_review_openapi_document;

#[cfg(test)]
pub fn router(state: Arc<AppState>) -> Router {
    router_with_traffic(state, TrafficConfig::default())
}

pub fn router_with_traffic(state: Arc<AppState>, traffic: TrafficConfig) -> Router {
    let runtime = TrafficRuntime::new(traffic);
    application_routes(&state)
        .with_state(state)
        .layer(DefaultBodyLimit::max(traffic.body_limit_bytes))
        .layer(middleware::from_fn_with_state(
            runtime,
            enforce_concurrency_limit,
        ))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_millis(traffic.request_timeout_ms),
        ))
        .layer(cors_layer_from_env())
        // One log line per request with its id (tower-http 0.6 `trace` and `request-id`). The id is
        // the caller's `x-request-id` when it sent one, a v4 UUID otherwise, and goes back on the
        // response. Outermost first, as tower-http's request_id module orders them: set, trace,
        // propagate.
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(request_span)
                .on_response(DefaultOnResponse::new().level(tracing::Level::INFO)),
        )
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
}

/// The request's span: its method, canonical route (not the path, which carries PNUs and ids) and id.
fn request_span(request: &Request<Body>) -> tracing::Span {
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .and_then(|id| id.header_value().to_str().ok())
        .unwrap_or("-");
    tracing::info_span!(
        "request",
        method = %request.method(),
        route = %canonical_route_label(request.uri().path()),
        request_id = %request_id,
    )
}

fn application_routes(state: &Arc<AppState>) -> Router<Arc<AppState>> {
    Router::new()
        .merge(system_routes())
        .merge(complex_catalog_routes(state))
        .merge(parcel_catalog_routes())
        .merge(lakehouse_catalog_routes(state))
        .merge(map_catalog_routes(state))
        .merge(normalization::routes(state))
        .merge(lineage_review::routes(state))
        .merge(data_catalog::routes(state))
}

fn system_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/healthz", get(health))
        .route("/readyz", get(ready))
        .route(
            "/catalog/v1/pipeline-graph",
            get(pipeline_graph::get_pipeline_graph),
        )
}

fn complex_catalog_routes(state: &Arc<AppState>) -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/catalog/v1/complexes",
            get(catalog::complex_search::list_complexes).merge(protected_route(
                post(catalog::register_complex),
                state,
                STAFF_CATALOG_WRITE,
                None,
            )),
        )
        .route(
            "/catalog/v1/complexes/{id}",
            get(catalog::get_complex).merge(protected_route(
                patch(catalog::update_complex),
                state,
                STAFF_CATALOG_WRITE,
                Some("id"),
            )),
        )
        .route(
            "/catalog/v1/complexes/{id}/archive",
            protected_route(
                post(catalog::archive_complex),
                state,
                STAFF_CATALOG_WRITE,
                Some("id"),
            ),
        )
        .merge(complex_catalog_asset_routes(state))
        .route(
            "/catalog/v1/industry-groups",
            get(catalog::list_industry_groups),
        )
}

fn complex_catalog_asset_routes(state: &Arc<AppState>) -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/catalog/v1/complexes/{id}/notices",
            protected_route(
                get(catalog::list_complex_notices),
                state,
                SERVICE_CATALOG_READ,
                Some("id"),
            ),
        )
        .route(
            "/catalog/v1/complexes/{id}/attachments",
            protected_route(
                get(catalog::list_complex_attachments),
                state,
                SERVICE_CATALOG_READ,
                Some("id"),
            ),
        )
        .route(
            "/catalog/v1/complexes/{id}/blueprints",
            protected_route(
                get(catalog::list_complex_blueprints),
                state,
                SERVICE_CATALOG_READ,
                Some("id"),
            ),
        )
        .route(
            "/catalog/v1/complexes/{id}/spatial-layers",
            protected_route(
                get(catalog::list_complex_spatial_layers),
                state,
                SERVICE_CATALOG_READ,
                Some("id"),
            ),
        )
        .route(
            "/catalog/v1/complexes/{id}/digital-twin-assets",
            protected_route(
                get(catalog::list_complex_digital_twin_assets),
                state,
                SERVICE_CATALOG_READ,
                Some("id"),
            ),
        )
}

fn parcel_catalog_routes() -> Router<Arc<AppState>> {
    Router::new().route(
        "/catalog/v1/parcels/{id}/industry-assignments",
        get(catalog::list_parcel_industry_assignments),
    )
}

fn lakehouse_catalog_routes(state: &Arc<AppState>) -> Router<Arc<AppState>> {
    Router::new().route(
        "/catalog/v1/lakehouse/batch-runs",
        protected_route(
            post(catalog::record_lakehouse_batch_run),
            state,
            STAFF_LAKEHOUSE_BATCH_AUDIT,
            None,
        ),
    )
}

fn map_catalog_routes(state: &Arc<AppState>) -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/catalog/v1/vector-tiles/runtime-manifest",
            get(catalog::get_vector_tile_runtime_manifest),
        )
        .route(
            "/catalog/v1/map-edits/{unit}",
            protected_route(
                post(catalog::map_edits::append_map_edit),
                state,
                STAFF_SPATIAL_MAP_EDIT,
                Some("unit"),
            ),
        )
}

#[derive(Clone, Copy)]
struct IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind,
    resource: &'static str,
    action: &'static str,
}

const STAFF_CATALOG_WRITE: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Staff,
    resource: "foundation.catalog",
    action: "write",
};
const SERVICE_CATALOG_READ: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Service,
    resource: "foundation.catalog",
    action: "read",
};
const STAFF_LAKEHOUSE_BATCH_AUDIT: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Staff,
    resource: "foundation.lakehouse",
    action: "batch_audit",
};
const STAFF_SPATIAL_MAP_EDIT: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Staff,
    resource: "foundation.spatial",
    action: "map_edit",
};
/// Reading the data catalog.
const STAFF_METADATA_READ: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Staff,
    resource: "foundation.metadata",
    action: "read",
};
const STAFF_LINEAGE_REVIEW: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Staff,
    resource: "foundation.lineage",
    action: "review",
};
const STAFF_LINEAGE_ADJUDICATE: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Staff,
    resource: "foundation.lineage",
    action: "adjudicate",
};
/// Running an AWS lane once now.
const STAFF_JOBS_OPERATE: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Staff,
    resource: "foundation.operations",
    action: "operate",
};
/// Reading the audit chain of every change to the platform.
const STAFF_AUDIT_READ: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Staff,
    resource: "foundation.operations",
    action: "audit_read",
};
const SERVICE_NORMALIZATION_PROPOSE: IdentityRoutePolicy = IdentityRoutePolicy {
    required_principal_kind: RequiredPrincipalKind::Service,
    resource: "foundation.normalization",
    action: "propose",
};

/// Every Identity policy a Foundation route asks for. The same list, as data, is
/// `config/identity-route-policies.contract.json` (checked by `routes::tests::route_policies`), and
/// Identity checks its staff role matrix and workload policy against that file.
#[cfg(test)]
const ROUTE_POLICIES: [IdentityRoutePolicy; 10] = [
    STAFF_CATALOG_WRITE,
    SERVICE_CATALOG_READ,
    STAFF_LAKEHOUSE_BATCH_AUDIT,
    STAFF_SPATIAL_MAP_EDIT,
    STAFF_METADATA_READ,
    STAFF_LINEAGE_REVIEW,
    STAFF_LINEAGE_ADJUDICATE,
    STAFF_JOBS_OPERATE,
    STAFF_AUDIT_READ,
    SERVICE_NORMALIZATION_PROPOSE,
];

#[derive(Clone)]
struct IdentityRouteAuthorizationState {
    app_state: Arc<AppState>,
    policy: IdentityRoutePolicy,
    resource_id_parameter: Option<&'static str>,
}

fn protected_route(
    route: MethodRouter<Arc<AppState>>,
    state: &Arc<AppState>,
    policy: IdentityRoutePolicy,
    resource_id_parameter: Option<&'static str>,
) -> MethodRouter<Arc<AppState>> {
    route.route_layer(middleware::from_fn_with_state(
        IdentityRouteAuthorizationState {
            app_state: state.clone(),
            policy,
            resource_id_parameter,
        },
        enforce_identity_authorization,
    ))
}

async fn enforce_identity_authorization(
    State(state): State<IdentityRouteAuthorizationState>,
    Path(parameters): Path<BTreeMap<String, String>>,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    let Some(bearer) = bearer_token(request.headers()) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let trace_id = request
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map_or_else(|| uuid::Uuid::now_v7().to_string(), ToOwned::to_owned);
    let resource_id = state
        .resource_id_parameter
        .and_then(|parameter| parameters.get(parameter))
        .map(String::as_str);
    match state
        .app_state
        .identity_authorization
        .authorize(
            bearer,
            state.policy.required_principal_kind,
            state.policy.resource,
            state.policy.action,
            resource_id,
            &trace_id,
        )
        .await
    {
        Ok(principal) => {
            request.extensions_mut().insert(principal);
            next.run(request).await
        }
        Err(error) => identity_error_status(error).into_response(),
    }
}

fn bearer_token(headers: &axum::http::HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = raw.split_once(char::is_whitespace)?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

const fn identity_error_status(error: IdentityAuthorizationError) -> StatusCode {
    match error {
        IdentityAuthorizationError::Unauthorized => StatusCode::UNAUTHORIZED,
        IdentityAuthorizationError::Forbidden => StatusCode::FORBIDDEN,
        IdentityAuthorizationError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn enforce_concurrency_limit(
    State(traffic): State<TrafficRuntime>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let Some(_permit) = traffic.try_acquire_concurrency() else {
        tracing::warn!(path = %request.uri().path(), "503: the concurrency limit is reached");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };

    next.run(request).await
}

#[derive(Serialize, utoipa::ToSchema)]
struct HealthResponse {
    service: &'static str,
    status: &'static str,
    version: &'static str,
}

#[derive(Serialize, utoipa::ToSchema)]
struct ReadinessResponse {
    service: &'static str,
    status: &'static str,
    version: &'static str,
    database: &'static str,
    /// `ok`, `behind`, or `unknown` — whether the database holds every shipped migration.
    schema: &'static str,
    /// How many shipped migrations the database is missing. Zero when `schema` is not `behind`.
    migrations_missing: usize,
}

#[utoipa::path(
    get,
    path = "/healthz",
    operation_id = "health",
    responses((status = 200, description = "Service process is alive", body = HealthResponse))
)]
async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "foundation-api",
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

#[utoipa::path(
    get,
    path = "/readyz",
    operation_id = "ready",
    responses(
        (status = 200, description = "Service dependencies are ready", body = ReadinessResponse),
        (status = 503, description = "Service dependencies are unavailable", body = ReadinessResponse)
    )
)]
async fn ready(State(state): State<Arc<AppState>>) -> (StatusCode, Json<ReadinessResponse>) {
    let database_ready = state.database_ready().await;
    // Connectivity is not readiness. For six weeks the database answered `SELECT 1` while
    // holding 4 of 33 migrations, so this endpoint said ready and the API answered 500 —
    // a database this binary cannot use is one it must not claim.
    let schema = if database_ready {
        state.schema_ready().await
    } else {
        SchemaReadiness::Unknown
    };
    let ready = database_ready && schema.is_ready();
    (
        readiness_status(ready),
        Json(ReadinessResponse {
            service: "foundation-api",
            status: if ready { "ready" } else { "not_ready" },
            version: env!("CARGO_PKG_VERSION"),
            database: if database_ready { "ok" } else { "unavailable" },
            schema: schema_field(schema),
            migrations_missing: match schema {
                SchemaReadiness::Behind { missing, .. } => missing,
                SchemaReadiness::Ready { .. } | SchemaReadiness::Unknown => 0,
            },
        }),
    )
}

const fn schema_field(schema: SchemaReadiness) -> &'static str {
    match schema {
        SchemaReadiness::Ready { .. } => "ok",
        SchemaReadiness::Behind { .. } => "behind",
        SchemaReadiness::Unknown => "unknown",
    }
}

const fn readiness_status(ready: bool) -> StatusCode {
    if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

// Route labels use axum 0.8 `{param}` template syntax; they are plain strings, not format args.
#[allow(clippy::literal_string_with_formatting_args)]
fn canonical_route_label(path: &str) -> String {
    let segments = path
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();

    match segments.as_slice() {
        [] => "/".to_owned(),
        ["healthz"] => "/healthz".to_owned(),
        ["readyz"] => "/readyz".to_owned(),
        ["catalog", "v1", "pipeline-graph"] => "/catalog/v1/pipeline-graph".to_owned(),
        ["catalog", "v1", "complexes"] => "/catalog/v1/complexes".to_owned(),
        ["catalog", "v1", "complexes", _] => "/catalog/v1/complexes/{id}".to_owned(),
        ["catalog", "v1", "complexes", _, "archive"] => {
            "/catalog/v1/complexes/{id}/archive".to_owned()
        }
        // Every by-PNU parcel read was retired, but requests still
        // arrive (old clients, scanners) and 404. Keep the PNU normalized so those 404s stay one
        // log label instead of one per PNU — this normalizer bounds cardinality, it does not route.
        ["catalog", "v1", "parcels", "by-pnu", ..] => "/catalog/v1/parcels/by-pnu/{pnu}".to_owned(),
        ["catalog", "v1", "complexes", _, "notices"] => {
            "/catalog/v1/complexes/{id}/notices".to_owned()
        }
        ["catalog", "v1", "complexes", _, "attachments"] => {
            "/catalog/v1/complexes/{id}/attachments".to_owned()
        }
        ["catalog", "v1", "complexes", _, "blueprints"] => {
            "/catalog/v1/complexes/{id}/blueprints".to_owned()
        }
        ["catalog", "v1", "complexes", _, "spatial-layers"] => {
            "/catalog/v1/complexes/{id}/spatial-layers".to_owned()
        }
        ["catalog", "v1", "complexes", _, "digital-twin-assets"] => {
            "/catalog/v1/complexes/{id}/digital-twin-assets".to_owned()
        }
        ["catalog", "v1", "industry-groups"] => "/catalog/v1/industry-groups".to_owned(),
        ["catalog", "v1", "lakehouse", "batch-runs"] => {
            "/catalog/v1/lakehouse/batch-runs".to_owned()
        }
        ["catalog", "v1", "map-edits", _] => "/catalog/v1/map-edits/{unit}".to_owned(),
        ["catalog", "v1", "parcels", _, "industry-assignments"] => {
            "/catalog/v1/parcels/{id}/industry-assignments".to_owned()
        }
        ["internal", "normalization", "proposals"] => {
            "/internal/normalization/proposals".to_owned()
        }
        ["catalog", "v1", "normalization", "proposals", _, action]
            if matches!(*action, "approve" | "reject" | "apply") =>
        {
            "/catalog/v1/normalization/proposals/{id}/{action}".to_owned()
        }
        ["catalog", "v1", "normalization", "applications", _, action]
            if matches!(*action, "rollback") =>
        {
            "/catalog/v1/normalization/applications/{id}/{action}".to_owned()
        }
        ["catalog", "v1", "lineage-review", "items"] => {
            "/catalog/v1/lineage-review/items".to_owned()
        }
        ["catalog", "v1", "lineage-review", "items", _] => {
            "/catalog/v1/lineage-review/items/{id}".to_owned()
        }
        ["catalog", "v1", "lineage-review", "items", _, action]
            if matches!(*action, "claim" | "release" | "decisions") =>
        {
            "/catalog/v1/lineage-review/items/{id}/{action}".to_owned()
        }
        ["catalog", "v1", "lineage-review", "decisions", _, "approval"] => {
            "/catalog/v1/lineage-review/decisions/{id}/approval".to_owned()
        }
        _ => path.to_owned(),
    }
}

fn cors_layer_from_env() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(cors_allowed_origins_from_env()))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::ACCEPT,
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::IF_NONE_MATCH,
        ])
        .expose_headers([header::ETAG])
}

fn cors_allowed_origins_from_env() -> Vec<HeaderValue> {
    let raw =
        crate::environment::lookup(foundation_shared_kernel::settings::names::CORS_ALLOWED_ORIGINS);
    let runtime_env = crate::environment::lookup(FOUNDATION_PLATFORM_RUNTIME_ENV);
    cors_allowed_origins_from(raw.as_deref(), runtime_env.as_deref())
}

fn cors_allowed_origins_from(raw: Option<&str>, runtime_env: Option<&str>) -> Vec<HeaderValue> {
    let production = is_production_runtime(runtime_env);
    let raw = match raw.and_then(non_empty_trimmed) {
        Some(raw) => raw,
        None if production => {
            warn!(
                env = FOUNDATION_PLATFORM_RUNTIME_ENV,
                "production CORS has no explicit FOUNDATION_PLATFORM_CORS_ALLOWED_ORIGINS; allowing no origins"
            );
            return Vec::new();
        }
        None => DEFAULT_LOCAL_CORS_ALLOWED_ORIGINS,
    };

    let origins = parse_cors_origins(raw);

    if origins.is_empty() {
        if production {
            warn!("production CORS parsed no valid origins; allowing no origins");
            Vec::new()
        } else {
            parse_cors_origins(DEFAULT_LOCAL_CORS_ALLOWED_ORIGINS)
        }
    } else {
        origins
    }
}

fn parse_cors_origins(raw: &str) -> Vec<HeaderValue> {
    raw.split(',')
        .filter_map(|origin| {
            let origin = origin.trim();
            if origin.is_empty() {
                return None;
            }
            let parsed = match reqwest::Url::parse(origin) {
                Ok(parsed)
                    if matches!(parsed.scheme(), "http" | "https")
                        && parsed.username().is_empty()
                        && parsed.password().is_none()
                        && parsed.query().is_none()
                        && parsed.fragment().is_none()
                        && parsed.origin().ascii_serialization() == origin =>
                {
                    parsed
                }
                Ok(_) | Err(_) => {
                    warn!(%origin, "ignoring CORS value that is not a serialized HTTP origin");
                    return None;
                }
            };
            debug_assert_eq!(parsed.origin().ascii_serialization(), origin);
            match HeaderValue::from_str(origin) {
                Ok(value) => Some(value),
                Err(err) => {
                    warn!(%origin, error = %err, "ignoring invalid CORS origin");
                    None
                }
            }
        })
        .collect::<Vec<_>>()
}

fn non_empty_trimmed(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn is_production_runtime(runtime_env: Option<&str>) -> bool {
    runtime_env.map(str::trim).is_some_and(|value| {
        value.eq_ignore_ascii_case("production") || value.eq_ignore_ascii_case("prod")
    })
}

#[cfg(test)]
mod tests;
