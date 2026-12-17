#[cfg(test)]
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;
#[cfg(test)]
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use deadpool_redis::redis;
use product_identity_infrastructure::middleware::AuthenticatedUser;

use crate::http::client_address::client_address;
use crate::http::problem::problem;
use crate::route_policy::RoutePolicies;

const RATE_LUA: &str = r#"
local key = KEYS[1]
local now = tonumber(ARGV[1])
local window_ms = tonumber(ARGV[2])
local limit = tonumber(ARGV[3])
redis.call("ZREMRANGEBYSCORE", key, 0, now - window_ms)
local count = redis.call("ZCARD", key)
if count >= limit then
  return {0, 0}
end
local seq = redis.call("INCR", key .. ":seq")
redis.call("EXPIRE", key .. ":seq", math.ceil(window_ms / 1000) + 60)
redis.call("ZADD", key, now, now .. ":" .. seq)
redis.call("PEXPIRE", key, window_ms)
return {1, limit - count - 1}
"#;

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
}

impl BackendRateLimitState {
    #[must_use]
    pub fn new(limiter: Arc<dyn BackendRateLimiter>, routes: RoutePolicies) -> Self {
        Self { limiter, routes }
    }
}

pub struct RedisBackendRateLimiter {
    pool: Arc<deadpool_redis::Pool>,
}

impl RedisBackendRateLimiter {
    #[must_use]
    pub const fn new(pool: Arc<deadpool_redis::Pool>) -> Self {
        Self { pool }
    }
}

pub struct AllowAllBackendRateLimiter;

#[async_trait]
impl BackendRateLimiter for AllowAllBackendRateLimiter {
    async fn check(
        &self,
        _key: &str,
        limit: u32,
        _window_seconds: u64,
    ) -> Result<BackendRateDecision, BackendRateLimitError> {
        Ok(BackendRateDecision {
            allowed: true,
            remaining: limit,
        })
    }
}

#[async_trait]
impl BackendRateLimiter for RedisBackendRateLimiter {
    async fn check(
        &self,
        key: &str,
        limit: u32,
        window_seconds: u64,
    ) -> Result<BackendRateDecision, BackendRateLimitError> {
        let mut conn = self
            .pool
            .get()
            .await
            .map_err(|error| BackendRateLimitError(error.to_string()))?;
        let now_ms = u64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| BackendRateLimitError(error.to_string()))?
                .as_millis(),
        )
        .map_err(|error| BackendRateLimitError(error.to_string()))?;
        let result: (i64, i64) = redis::cmd("EVAL")
            .arg(RATE_LUA)
            .arg(1)
            .arg(format!("rate:{key}"))
            .arg(now_ms)
            .arg(window_seconds.saturating_mul(1000))
            .arg(limit)
            .query_async(&mut conn)
            .await
            .map_err(|error| BackendRateLimitError(error.to_string()))?;
        Ok(BackendRateDecision {
            allowed: result.0 == 1,
            remaining: u32::try_from(result.1.max(0)).unwrap_or(u32::MAX),
        })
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
        if let Some(auth) = parts.extensions.get::<AuthenticatedUser>() {
            return format!("{}:{}", rule.key_prefix, auth.claims.sub);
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
    use chrono::Utc;
    use shared_kernel::email::Email;
    use shared_kernel::id::Id;
    use tower::ServiceExt;
    use user_domain::entity::{User, UserKind};

    use super::*;
    use crate::route_policy::{BackendRoutePolicy, RoutePolicies};
    use product_identity_infrastructure::claims::{Audience, Claims};
    use product_identity_infrastructure::middleware::AuthenticatedUser;

    async fn insert_auth(mut req: Request<Body>, next: middleware::Next) -> Response {
        req.extensions_mut().insert(test_auth("sub-rate-1"));
        next.run(req).await
    }

    fn test_auth(sub: &str) -> AuthenticatedUser {
        let user = User::try_new(
            Id::new(),
            sub,
            Email::try_new("rate@example.com").unwrap(),
            "rate-user",
            UserKind::Individual,
            Utc::now(),
        )
        .unwrap();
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
        };
        AuthenticatedUser { user, claims }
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
                BackendRateLimitState::new(limiter, routes),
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
                BackendRateLimitState::new(limiter.clone(), routes),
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
}
