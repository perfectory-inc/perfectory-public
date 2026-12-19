//! Health check endpoints (SP-Obs T7).
//!
//! K8s / ECS 가 *liveness* (재시작 trigger) ↔ *readiness* (트래픽 cut) 구분
//! 필요. 본 모듈이 두 개 분리:
//!
//! - `GET /healthz` — liveness (process 가 살아 있는가). 항상 200
//! - `GET /readyz` — readiness (DB ping 성공?). 다운
//!   시 503 → load balancer 가 트래픽 cut, restart trigger X
//! - `GET /readyz/db` — DB 단독 debug. non-production router only.
//!
//! 응답 body 는 작은 JSON `{ "status": "ok" }`. 503 시 `ProblemDetails`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Json;
use axum::Router;
use serde::Serialize;
use sqlx::PgPool;

use crate::http::problem::{problem, ProblemResponse};

/// 핸들러 공유 상태 — DB pool.
#[derive(Clone)]
pub struct HealthState {
    /// Postgres 연결 풀.
    pub pool: PgPool,
}

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    /// 상태 라벨 (`"ok"`).
    pub status: &'static str,
}

/// Build the public health router.
///
/// `/readyz/db` is intentionally opt-in so production can omit the debug DB-only
/// endpoint instead of relying on comments, ALB rules, or future network policy.
pub fn public_router(state: HealthState, expose_db_debug_route: bool) -> Router<()> {
    let router = Router::new()
        .route("/healthz", get(liveness))
        .route("/readyz", get(readiness));

    let router = if expose_db_debug_route {
        router.route("/readyz/db", get(db_health))
    } else {
        router
    };

    router.with_state(state)
}

/// `GET /healthz` — liveness probe.
///
/// process 가 살아서 응답할 수 있다는 것만 보장. DB check X — K8s
/// liveness probe 가 false 면 *재시작* trigger 라 외부 의존 down 으로 재시작
/// 사이클 일으키면 안 됨.
#[allow(clippy::unused_async)] // axum handler 시그니처 요구.
pub async fn liveness() -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok" })
}

/// `GET /readyz` — readiness probe.
///
/// DB ping (`SELECT 1`). 실패 → 503 → load balancer 가 트래픽 cut. K8s readiness
/// probe 가 false 일 때 traffic drain 되지만 *재시작은 안* 함. 세션·한도도 같은 DB 라
/// ping 하나로 충분해요.
#[tracing::instrument(skip(state))]
pub async fn readiness(
    State(state): State<HealthState>,
) -> Result<Json<HealthResponse>, ProblemResponse> {
    sqlx::query("select 1")
        .fetch_one(&state.pool)
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "readiness: DB ping failed");
            problem(
                "not-ready/db",
                "DB 에 연결할 수 없어요",
                StatusCode::SERVICE_UNAVAILABLE,
                None,
            )
        })?;

    Ok(Json(HealthResponse { status: "ok" }))
}

/// `GET /readyz/db` — DB 단독 health check (debug / on-call).
///
/// **SECURITY**: production omits this route from `public_router`; `/readyz`
/// remains the production DB-aware readiness endpoint.
#[tracing::instrument(skip(state))]
pub async fn db_health(
    State(state): State<HealthState>,
) -> Result<Json<HealthResponse>, ProblemResponse> {
    sqlx::query("select 1")
        .fetch_one(&state.pool)
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "db_health: ping failed");
            problem(
                "not-ready/db",
                "DB 에 연결할 수 없어요",
                StatusCode::SERVICE_UNAVAILABLE,
                None,
            )
        })?;
    Ok(Json(HealthResponse { status: "ok" }))
}

#[cfg(test)]
mod tests {
    use super::{public_router, HealthState};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use sqlx::postgres::PgPoolOptions;
    use std::error::Error;
    use tower::ServiceExt;

    #[tokio::test]
    async fn public_router_omits_db_debug_route_when_disabled(
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://gongzzang:gongzzang@127.0.0.1:1/gongzzang")?;
        let app = public_router(HealthState { pool }, false);

        let response = app
            .oneshot(Request::builder().uri("/readyz/db").body(Body::empty())?)
            .await?;

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        Ok(())
    }
}
