//! The registry's policy for the route a request is on.
//!
//! axum's router matches a request against the mounted route templates once and records the
//! template in the request's [`MatchedPath`] extension ("`MatchedPath` can also be accessed from
//! middleware via request extensions", axum 0.8 `extract::MatchedPath`). The table generated from
//! the registry (`traffic_auth_policy::BACKEND_ROUTE_POLICIES`) spells the same templates, so a
//! request's policy is an exact lookup: the router is the only path matcher.
//!
//! A mounted route the registry does not declare is refused with 500 instead of running without
//! its rate limit or role check. A method the registry does not declare on a declared route gets
//! 405. axum answers `HEAD` with the `GET` handler, so `HEAD` takes the `GET` row.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::MatchedPath;
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use shared_kernel::member::UserRole;

use crate::backend_rate_limit::BackendRateRule;
use crate::http::problem::problem;

/// One declared backend route and method, as generated from the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendRoutePolicy {
    pub method: &'static str,
    /// The axum route template exactly as `app.rs` mounts it.
    pub path: &'static str,
    pub rate: Option<BackendRateRule>,
    pub required_roles: &'static [UserRole],
}

/// The generated table, indexed by route template.
#[derive(Clone)]
pub struct RoutePolicies {
    by_template: Arc<HashMap<&'static str, Vec<BackendRoutePolicy>>>,
}

impl RoutePolicies {
    #[must_use]
    pub fn new(policies: &[BackendRoutePolicy]) -> Self {
        let mut by_template: HashMap<&'static str, Vec<BackendRoutePolicy>> = HashMap::new();
        for policy in policies {
            by_template.entry(policy.path).or_default().push(*policy);
        }
        Self {
            by_template: Arc::new(by_template),
        }
    }

    /// The declared policy for the route axum matched.
    ///
    /// # Errors
    ///
    /// [`RouteRefusal`] when the route or the method is not declared; send its response.
    pub fn for_request<B>(&self, req: &Request<B>) -> Result<&BackendRoutePolicy, RouteRefusal> {
        let Some(template) = req
            .extensions()
            .get::<MatchedPath>()
            .map(MatchedPath::as_str)
        else {
            return Err(undeclared_route(req.uri().path()));
        };
        let Some(declared) = self.by_template.get(template) else {
            return Err(undeclared_route(template));
        };
        let method = declared_method(req.method());
        declared
            .iter()
            .find(|policy| policy.method == method)
            .ok_or(RouteRefusal::MethodNotDeclared)
    }
}

/// Why a request has no declared policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteRefusal {
    /// The route axum matched is not in the registry: refused with 500.
    RouteNotDeclared,
    /// The route is declared, this method is not: 405.
    MethodNotDeclared,
}

impl IntoResponse for RouteRefusal {
    fn into_response(self) -> Response {
        match self {
            Self::RouteNotDeclared => problem(
                "backend/route-not-declared",
                "이 경로는 아직 열려 있지 않아요",
                StatusCode::INTERNAL_SERVER_ERROR,
                None,
            )
            .into_response(),
            Self::MethodNotDeclared => problem(
                "backend/method-not-allowed",
                "허용되지 않는 요청 방식이에요",
                StatusCode::METHOD_NOT_ALLOWED,
                None,
            )
            .into_response(),
        }
    }
}

fn declared_method(method: &Method) -> &str {
    if method == Method::HEAD {
        Method::GET.as_str()
    } else {
        method.as_str()
    }
}

fn undeclared_route(route: &str) -> RouteRefusal {
    tracing::error!(
        route,
        "mounted route is missing from the traffic/auth policy registry; refusing"
    );
    RouteRefusal::RouteNotDeclared
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use std::collections::BTreeSet;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::middleware::{self, Next};
    use axum::response::Response;
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

    use super::*;
    use crate::traffic_auth_policy::BACKEND_ROUTE_POLICIES;

    /// Every `.route("…")` template in the files that mount the API's routes.
    fn mounted_templates() -> BTreeSet<String> {
        let sources = [include_str!("app.rs"), include_str!("routes/health.rs")];
        let mut templates = BTreeSet::new();
        for source in sources {
            for (index, _) in source.match_indices(".route(") {
                let rest = source[index + ".route(".len()..].trim_start();
                if let Some(literal) = rest.strip_prefix('"') {
                    let end = literal.find('"').expect("route literal is closed");
                    templates.insert(literal[..end].to_owned());
                }
            }
        }
        templates
    }

    /// The router and the registry declare the same routes: a route mounted without a registry
    /// row would otherwise reach production with no rate limit or role check (refused at runtime
    /// by `for_request`, caught here first), and a registry row with no route is dead policy.
    #[test]
    fn mounted_routes_are_exactly_the_registry_routes() {
        let declared: BTreeSet<String> = BACKEND_ROUTE_POLICIES
            .iter()
            .map(|policy| policy.path.to_owned())
            .collect();
        let mounted = mounted_templates();
        assert!(!mounted.is_empty(), "no .route(\"…\") found in app.rs");
        assert_eq!(mounted, declared);
    }

    async fn echo_policy(
        axum::extract::State(policies): axum::extract::State<RoutePolicies>,
        req: Request<Body>,
        next: Next,
    ) -> Response {
        match policies.for_request(&req) {
            Ok(policy) => {
                let path = policy.path;
                let mut response = next.run(req).await;
                response
                    .headers_mut()
                    .insert("x-policy-route", path.parse().unwrap());
                response
            }
            Err(refusal) => refusal.into_response(),
        }
    }

    fn app(policies: &[BackendRoutePolicy]) -> Router {
        Router::new()
            .route("/listings/{id}", get(|| async { "ok" }))
            .route("/undeclared/{id}", get(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(
                RoutePolicies::new(policies),
                echo_policy,
            ))
    }

    const LISTING: BackendRoutePolicy = BackendRoutePolicy {
        method: "GET",
        path: "/listings/{id}",
        rate: None,
        required_roles: &[],
    };

    async fn send(app: Router, method: &str, uri: &str) -> Response {
        app.oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn policy_is_found_by_the_template_axum_matched() {
        let response = send(app(&[LISTING]), "GET", "/listings/listing_1").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-policy-route"], "/listings/{id}");
    }

    #[tokio::test]
    async fn head_takes_the_get_row() {
        let response = send(app(&[LISTING]), "HEAD", "/listings/listing_1").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-policy-route"], "/listings/{id}");
    }

    #[tokio::test]
    async fn mounted_route_missing_from_the_registry_is_refused() {
        let response = send(app(&[LISTING]), "GET", "/undeclared/1").await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn undeclared_method_on_a_declared_route_is_405() {
        let response = send(app(&[LISTING]), "DELETE", "/listings/listing_1").await;
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
}
