//! Identity HTTP route registration and health endpoints.

pub mod policy;
pub mod staff;
pub mod staff_accounts;
pub mod staff_audit;

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Serialize;
use tower_http::{catch_panic::CatchPanicLayer, timeout::TimeoutLayer};
use utoipa::ToSchema;

use crate::state::AppState;

/// How long a request may take: the staff console waits 15 seconds (`ANSWERS_WITHIN_MS`), and this answer comes first.
const ANSWER_WITHIN: Duration = Duration::from_secs(14);

/// `routes` whose every request ends within `within`, a panic as that request's own 500.
fn guarded(routes: Router, within: Duration) -> Router {
    routes
        .layer(CatchPanicLayer::new())
        .layer(TimeoutLayer::with_status_code(
            StatusCode::GATEWAY_TIMEOUT,
            within,
        ))
}

pub fn router(state: Arc<AppState>) -> Router {
    let routes = Router::new()
        .route(
            "/identity/v1/staff/sessions/verify",
            post(staff::verify_session),
        )
        .route(
            "/identity/v1/staff/sessions/revoke",
            post(staff::revoke_session),
        )
        .route(
            "/identity/v1/staff/{staff_id}/roles",
            post(staff::assign_role),
        )
        .route(
            "/identity/v1/staff/{staff_id}/external-accounts",
            post(staff::change_external_account),
        )
        .route(
            "/identity/v1/staff-accounts",
            get(staff_accounts::list).post(staff_accounts::invite),
        )
        .route(
            "/identity/v1/staff-accounts/{user_id}/roles",
            put(staff_accounts::change_roles),
        )
        .route(
            "/identity/v1/staff-accounts/{user_id}/name",
            put(staff_accounts::rename),
        )
        .route(
            "/identity/v1/staff-accounts/{user_id}/deactivate",
            post(staff_accounts::deactivate),
        )
        .route(
            "/identity/v1/staff-accounts/{user_id}/password-link",
            post(staff_accounts::password_link),
        )
        .route("/identity/v1/staff-names", get(staff_accounts::names))
        .route("/identity/v1/staff/password", get(staff_accounts::password))
        .route("/identity/v1/staff-audit-events", get(staff_audit::since))
        .route("/identity/v1/policy/decisions", post(policy::decide))
        .route("/healthz", get(live))
        .route("/readyz", get(ready))
        .with_state(state);
    guarded(routes, ANSWER_WITHIN)
}

/// Safe health response without configuration details.
#[derive(Serialize, ToSchema)]
pub struct HealthResponse {
    status: &'static str,
}

/// Safe readiness response without connection or verifier secrets.
#[derive(Serialize, ToSchema)]
pub struct ReadinessResponse {
    status: &'static str,
    database: &'static str,
    /// Whether the issuer's discovery document answers from this process's network.
    issuer: &'static str,
    verifier_configuration: &'static str,
}

#[utoipa::path(
    get,
    path = "/healthz",
    responses((status = 200, description = "Process is live", body = HealthResponse))
)]
pub async fn live() -> Json<HealthResponse> {
    Json(HealthResponse { status: "live" })
}

#[utoipa::path(
    get,
    path = "/readyz",
    responses(
        (status = 200, description = "Identity dependencies are ready", body = ReadinessResponse),
        (status = 503, description = "Identity dependencies are unavailable", body = ReadinessResponse)
    )
)]
pub async fn ready(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
) -> (StatusCode, Json<ReadinessResponse>) {
    let readiness = state.readiness().await;
    let status = if readiness.is_ready() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(ReadinessResponse {
            status: if readiness.is_degraded() {
                "degraded"
            } else if readiness.is_ready() {
                "ready"
            } else {
                "not_ready"
            },
            database: if readiness.database {
                "ok"
            } else {
                "unavailable"
            },
            issuer: if readiness.issuer {
                "reachable"
            } else {
                "unreachable"
            },
            verifier_configuration: if readiness.verifier_configuration_valid {
                "valid"
            } else {
                "invalid"
            },
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt as _;

    #[tokio::test]
    async fn a_request_that_panics_or_never_ends_is_answered() -> anyhow::Result<()> {
        #[allow(clippy::panic)] // What this test is about.
        async fn panics() {
            panic!("a handler's own mistake")
        }
        let routes = Router::new()
            .route("/panics", get(panics))
            .route("/waits", get(std::future::pending::<()>));
        let routes = guarded(routes, Duration::from_millis(20));
        for (path, status) in [
            ("/panics", StatusCode::INTERNAL_SERVER_ERROR),
            ("/waits", StatusCode::GATEWAY_TIMEOUT),
        ] {
            let asked = Request::get(path).body(Body::empty())?;
            let answer = routes.clone().oneshot(asked).await?;
            assert_eq!(answer.status(), status, "{path}");
        }
        Ok(())
    }
}
