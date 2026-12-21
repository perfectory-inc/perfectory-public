#[cfg(test)]
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;
#[cfg(test)]
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use product_identity_infrastructure::middleware::{AuthenticatedUser, SignedIn};

use crate::http::client_address::client_address;
use crate::http::problem::problem;
use crate::route_policy::RoutePolicies;

// A sliding window a key, estimated from two fixed windows: this window's count plus the last window's,
// weighted by how much of it the sliding window still covers (its requests taken as spread evenly), so a burst
// across a window boundary cannot pass twice the limit. A window row lives two windows; the API's sweep deletes
// expired rows (session_store::sweep_expired).
const RATE_SQL: &str = "WITH w AS (
       SELECT to_timestamp(floor(extract(epoch FROM now()) / $2) * $2) AS start,
              extract(epoch FROM now()) / $2 - floor(extract(epoch FROM now()) / $2) AS elapsed
     ), cur AS (
       INSERT INTO rate_limit_window (key, window_start, hits, expires_at)
       SELECT $1, w.start, 1, w.start + make_interval(secs => 2 * $2::double precision) FROM w
       ON CONFLICT (key, window_start) DO UPDATE SET hits = rate_limit_window.hits + 1
       RETURNING hits
     )
     SELECT (cur.hits + coalesce(prev.hits, 0) * (1 - w.elapsed))::double precision AS weighted
     FROM cur CROSS JOIN w
     LEFT JOIN rate_limit_window prev
       ON prev.key = $1 AND prev.window_start = w.start - make_interval(secs => $2::double precision)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendRateKeyStrategy {
    #[allow(
        dead_code,
        reason = "a public route's rule keys on the client address; the registry declares none now"
    )]
    ClientIp,
    SessionSub,
}

/// The rate rule the registry gives one route (`route_policy::BackendRoutePolicy::rate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendRateRule {
    pub key_prefix: &'static str,
    pub key_strategy: BackendRateKeyStrategy,
    pub limit: u32,
    pub window_seconds: u64,
    pub problem_type: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendRateDecision {
    pub allowed: bool,
    pub remaining: u32,
}

#[derive(Debug, thiserror::Error)]
#[error("backend rate limiter unavailable: {0}")]
pub struct BackendRateLimitError(String);

#[async_trait]
pub trait BackendRateLimiter: Send + Sync {
    async fn check(
        &self,
        key: &str,
        limit: u32,
        window_seconds: u64,
    ) -> Result<BackendRateDecision, BackendRateLimitError>;
}

#[derive(Clone)]
pub struct BackendRateLimitState {
    limiter: Arc<dyn BackendRateLimiter>,
    routes: RoutePolicies,
    /// Our load test's token (the platform's `gongzzang_app.load_token_source`); none skips nothing.
    load_token: Option<Arc<str>>,
}

impl BackendRateLimitState {
    #[must_use]
    pub fn new(
        limiter: Arc<dyn BackendRateLimiter>,
        routes: RoutePolicies,
        load_token: Option<String>,
    ) -> Self {
        Self {
            limiter,
            routes,
            load_token: load_token.filter(|token| !token.is_empty()).map(Arc::from),
        }
    }

    /// Whether the request carries our load test's token in [`LOAD_TOKEN_HEADER`]: both sides hashed, so the
    /// comparison runs over equal lengths whatever was sent, in constant time.
    fn is_our_load_test(&self, parts: &Parts) -> bool {
        use sha2::{Digest, Sha256};
        use subtle::ConstantTimeEq;
        let (Some(token), Some(sent)) = (&self.load_token, parts.headers.get(LOAD_TOKEN_HEADER))
        else {
            return false;
        };
        Sha256::digest(sent.as_bytes())
            .ct_eq(&Sha256::digest(token.as_bytes()))
            .into()
    }
}

/// The header our load test sends its token in (the platform's r2-connections `visitor_rate_limit.load_token_header`).
pub const LOAD_TOKEN_HEADER: &str = "foundation-load-token";

pub struct PgBackendRateLimiter {
    pool: sqlx::PgPool,
}

impl PgBackendRateLimiter {
    #[must_use]
    pub const fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl BackendRateLimiter for PgBackendRateLimiter {
    async fn check(
        &self,
        key: &str,
        limit: u32,
        window_seconds: u64,
    ) -> Result<BackendRateDecision, BackendRateLimitError> {
        let window = i64::try_from(window_seconds.max(1)).unwrap_or(i64::MAX);
        let weighted: f64 = sqlx::query_scalar(RATE_SQL)
            .bind(format!("api:{key}"))
            .bind(window)
            .fetch_one(&self.pool)
            .await
            .map_err(|error| BackendRateLimitError(error.to_string()))?;
        Ok(decision(weighted, limit))
    }
}

/// The sliding window's estimated count against its limit: the request that makes it pass the limit is refused.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the remainder is clamped to 0..=limit before it narrows"
)]
fn decision(weighted: f64, limit: u32) -> BackendRateDecision {
    let limit_f = f64::from(limit);
    BackendRateDecision {
        allowed: weighted <= limit_f,
        remaining: (limit_f - weighted).floor().clamp(0.0, limit_f) as u32,
    }
}

pub async fn enforce_backend_rate_limit(
    State(state): State<BackendRateLimitState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let rule = match state.routes.for_request(&req) {
        Ok(policy) => policy.rate,
        Err(refusal) => return refusal.into_response(),
    };
    let Some(rule) = rule else {
        return next.run(req).await;
    };
    let (mut parts, body) = req.into_parts();
    if state.is_our_load_test(&parts) {
        return next.run(Request::from_parts(parts, body)).await;
    }
    let key = resolve_rate_key(&rule, &mut parts).await;
    let req = Request::from_parts(parts, body);
    match state
        .limiter
        .check(&key, rule.limit, rule.window_seconds)
        .await
    {
        Ok(decision) if decision.allowed => next.run(req).await,
        Ok(_) => problem(
            rule.problem_type,
            "요청이 너무 많아요",
            StatusCode::TOO_MANY_REQUESTS,
            Some("잠시 후 다시 시도해 주세요.".to_owned()),
        )
        .into_response(),
        Err(error) => {
            tracing::error!(error = %error, "backend rate limiter failed");
            problem(
                "backend/rate-limit-unavailable",
                "요청 제한을 확인할 수 없어요",
                StatusCode::SERVICE_UNAVAILABLE,
                Some("잠시 후 다시 시도해 주세요.".to_owned()),
            )
            .into_response()
        }
    }
}

/// The limit key: the session subject, or the client address from the configured source
/// (`http::client_address`). A request without that address shares the `unknown` key, so a
/// missing header limits sooner instead of opening a new budget.
async fn resolve_rate_key(rule: &BackendRateRule, parts: &mut Parts) -> String {
    if rule.key_strategy == BackendRateKeyStrategy::SessionSub {
        let subject = parts
            .extensions
            .get::<AuthenticatedUser>()
            .map(|auth| &auth.claims.sub)
            .or_else(|| {
                parts
                    .extensions
                    .get::<SignedIn>()
                    .map(|signed_in| &signed_in.claims.sub)
            });
        if let Some(sub) = subject {
            return format!("{}:{sub}", rule.key_prefix);
        }
    }
    let subject = client_address(parts)
        .await
        .map_or_else(|| "unknown".to_owned(), |ip| ip.to_string());
    format!("{}:{subject}", rule.key_prefix)
}

#[cfg(test)]
#[derive(Default)]
struct InMemoryBackendRateLimiter {
    entries: Mutex<HashMap<String, Vec<Instant>>>,
    last_key: Mutex<Option<String>>,
}

#[cfg(test)]
impl InMemoryBackendRateLimiter {
    fn last_key(&self) -> Option<String> {
        self.last_key.lock().ok()?.clone()
    }
}

#[cfg(test)]
#[async_trait]
#[allow(clippy::significant_drop_tightening)]
impl BackendRateLimiter for InMemoryBackendRateLimiter {
    async fn check(
        &self,
        key: &str,
        limit: u32,
        window_seconds: u64,
    ) -> Result<BackendRateDecision, BackendRateLimitError> {
        *self
            .last_key
            .lock()
            .map_err(|error| BackendRateLimitError(error.to_string()))? = Some(key.to_owned());
        let limit_as_usize = usize::try_from(limit).unwrap_or(usize::MAX);
        let remaining = {
            let mut entries = self
                .entries
                .lock()
                .map_err(|error| BackendRateLimitError(error.to_string()))?;
            let now = Instant::now();
            let window = Duration::from_secs(window_seconds);
            let hits = entries.entry(key.to_owned()).or_default();
            hits.retain(|hit| now.duration_since(*hit) < window);
            if hits.len() >= limit_as_usize {
                return Ok(BackendRateDecision {
                    allowed: false,
                    remaining: 0,
                });
            }
            hits.push(now);
            limit.saturating_sub(u32::try_from(hits.len()).unwrap_or(u32::MAX))
        };
        Ok(BackendRateDecision {
            allowed: true,
            remaining,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use std::sync::Arc;

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use axum::middleware;
    use axum::response::Response;
    use axum::routing::get;
    use axum::Router;
    use axum_client_ip::ClientIpSource;

    use tower::ServiceExt;

    use super::*;
    use crate::route_policy::{BackendRoutePolicy, RoutePolicies};
    use product_identity_infrastructure::claims::{Audience, Claims};
    use product_identity_infrastructure::middleware::AuthenticatedUser;

    async fn insert_auth(mut req: Request<Body>, next: middleware::Next) -> Response {
        req.extensions_mut().insert(test_auth("sub-rate-1"));
        next.run(req).await
    }

    fn test_auth(sub: &str) -> AuthenticatedUser {
        let claims = Claims {
            sub: sub.to_owned(),
            email: Some("rate@example.com".to_owned()),
            name: Some("rate-user".to_owned()),
            preferred_username: None,
            jti: "jti-rate".to_owned(),
            exp: 4_102_444_800,
            nbf: None,
            iss: "issuer".to_owned(),
            aud: Audience::Single("aud".to_owned()),
            roles: Vec::new(),
        };
        AuthenticatedUser {
            member_id: shared_kernel::member::MemberId::from_u128(1),
            token: product_identity_infrastructure::middleware::MemberToken(std::sync::Arc::from(
                "test-token",
            )),
            claims,
        }
    }

    const fn rate_policy(
        path: &'static str,
        key_prefix: &'static str,
        key_strategy: BackendRateKeyStrategy,
        limit: u32,
    ) -> BackendRoutePolicy {
        BackendRoutePolicy {
            method: "GET",
            path,
            rate: Some(BackendRateRule {
                key_prefix,
                key_strategy,
                limit,
                window_seconds: 60,
                problem_type: "backend/too-many-requests",
            }),
            required_roles: &[],
        }
    }

    /// A listing route limited to one request per client address, behind `source`.
    fn limited_listing_app(
        limiter: Arc<InMemoryBackendRateLimiter>,
        source: ClientIpSource,
    ) -> Router {
        let routes = RoutePolicies::new(&[rate_policy(
            "/listings/{id}",
            "test:read",
            BackendRateKeyStrategy::ClientIp,
            1,
        )]);
        Router::new()
            .route("/listings/{id}", get(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(
                BackendRateLimitState::new(limiter, routes, Some("load-secret".to_owned())),
                enforce_backend_rate_limit,
            ))
            .layer(source.into_extension())
    }

    async fn get_listing(app: &Router, headers: &[(&str, &str)]) -> Response {
        let mut request = Request::builder().uri("/listings/listing_1");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        app.clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn middleware_rejects_registered_route_after_policy_limit() {
        let limiter = Arc::new(InMemoryBackendRateLimiter::default());
        let app = limited_listing_app(limiter, ClientIpSource::RightmostXForwardedFor);
        let client = [("x-forwarded-for", "203.0.113.10")];

        assert_eq!(get_listing(&app, &client).await.status(), StatusCode::OK);
        let second = get_listing(&app, &client).await;
        assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
        let body =
            String::from_utf8(to_bytes(second.into_body(), 1024).await.unwrap().to_vec()).unwrap();
        assert!(body.contains("https://gongzzang.com/errors/backend/too-many-requests"));
    }

    #[tokio::test]
    async fn our_load_tests_token_alone_skips_the_limit() {
        let limiter = Arc::new(InMemoryBackendRateLimiter::default());
        let app = limited_listing_app(limiter, ClientIpSource::RightmostXForwardedFor);
        let client = ("x-forwarded-for", "203.0.113.10");

        for _ in 0..3 {
            let ours = get_listing(&app, &[client, (LOAD_TOKEN_HEADER, "load-secret")]).await;
            assert_eq!(ours.status(), StatusCode::OK);
        }
        assert_eq!(get_listing(&app, &[client]).await.status(), StatusCode::OK);
        let forged = get_listing(&app, &[client, (LOAD_TOKEN_HEADER, "guess")]).await;
        assert_eq!(forged.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    /// Regression for the leftmost `X-Forwarded-For` key: the caller writes the left of the list
    /// and the proxy in front appends the right, so rotating the left must not open a new budget.
    #[tokio::test]
    async fn forged_x_forwarded_for_cannot_change_the_limit_key_behind_a_proxy() {
        let limiter = Arc::new(InMemoryBackendRateLimiter::default());
        let app = limited_listing_app(limiter.clone(), ClientIpSource::RightmostXForwardedFor);

        let first = get_listing(&app, &[("x-forwarded-for", "198.51.100.1, 203.0.113.10")]).await;
        assert_eq!(first.status(), StatusCode::OK);
        let forged = get_listing(&app, &[("x-forwarded-for", "198.51.100.2, 203.0.113.10")]).await;

        assert_eq!(forged.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            limiter.last_key().as_deref(),
            Some("test:read:203.0.113.10")
        );
    }

    #[tokio::test]
    async fn forged_x_forwarded_for_cannot_change_the_limit_key_behind_cloudflare() {
        let limiter = Arc::new(InMemoryBackendRateLimiter::default());
        let app = limited_listing_app(limiter.clone(), ClientIpSource::CfConnectingIp);

        let first = get_listing(
            &app,
            &[
                ("cf-connecting-ip", "203.0.113.10"),
                ("x-forwarded-for", "198.51.100.1"),
            ],
        )
        .await;
        assert_eq!(first.status(), StatusCode::OK);
        let forged = get_listing(
            &app,
            &[
                ("cf-connecting-ip", "203.0.113.10"),
                ("x-forwarded-for", "198.51.100.2"),
            ],
        )
        .await;

        assert_eq!(forged.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            limiter.last_key().as_deref(),
            Some("test:read:203.0.113.10")
        );
    }

    #[tokio::test]
    async fn missing_client_address_shares_one_key() {
        let limiter = Arc::new(InMemoryBackendRateLimiter::default());
        let app = limited_listing_app(limiter.clone(), ClientIpSource::CfConnectingIp);

        assert_eq!(get_listing(&app, &[]).await.status(), StatusCode::OK);
        let second = get_listing(&app, &[("x-forwarded-for", "198.51.100.2")]).await;

        assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(limiter.last_key().as_deref(), Some("test:read:unknown"));
    }

    #[tokio::test]
    async fn session_sub_key_strategy_uses_authenticated_user_extension() {
        let limiter = Arc::new(InMemoryBackendRateLimiter::default());
        let routes = RoutePolicies::new(&[rate_policy(
            "/users/me",
            "test:session",
            BackendRateKeyStrategy::SessionSub,
            10,
        )]);
        let app = Router::new()
            .route("/users/me", get(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(
                BackendRateLimitState::new(limiter.clone(), routes, None),
                enforce_backend_rate_limit,
            ))
            .layer(middleware::from_fn(insert_auth))
            .layer(ClientIpSource::RightmostXForwardedFor.into_extension());

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/users/me")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            limiter.last_key().as_deref(),
            Some("test:session:sub-rate-1")
        );
    }

    #[test]
    fn the_request_that_passes_the_sliding_window_s_limit_is_refused() {
        let allowed = |remaining| BackendRateDecision {
            allowed: true,
            remaining,
        };
        assert_eq!(super::decision(3.0, 3), allowed(0));
        assert_eq!(super::decision(1.0, 3), allowed(2));
        // One request now and a full last window (3) half covered: 1 + 1.5.
        assert_eq!(super::decision(2.5, 3), allowed(0));
        assert_eq!(
            super::decision(3.5, 3),
            BackendRateDecision {
                allowed: false,
                remaining: 0
            }
        );
    }
}
