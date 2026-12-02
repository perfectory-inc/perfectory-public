use axum::body::Body;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use product_identity_infrastructure::errors::AuthError;
use product_identity_infrastructure::middleware::AuthenticatedUser;

use crate::route_policy::RoutePolicies;

/// The registry's role rules, looked up by the route axum matched (`route_policy`).
#[derive(Clone)]
pub struct BackendAuthorizationState {
    routes: RoutePolicies,
}

impl BackendAuthorizationState {
    #[must_use]
    pub const fn new(routes: RoutePolicies) -> Self {
        Self { routes }
    }
}

pub async fn enforce_backend_roles(
    State(state): State<BackendAuthorizationState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let required_roles = match state.routes.for_request(&req) {
        Ok(policy) => policy.required_roles,
        Err(refusal) => return refusal.into_response(),
    };
    if required_roles.is_empty() {
        return next.run(req).await;
    }
    let Some(auth) = req.extensions().get::<AuthenticatedUser>() else {
        return AuthError::MissingToken.into_response();
    };
    if required_roles
        .iter()
        .any(|role| auth.user.roles.contains(role))
    {
        next.run(req).await
    } else {
        AuthError::InsufficientRole.into_response()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::middleware;
    use axum::routing::post;
    use axum::Router;
    use chrono::Utc;
    use product_identity_infrastructure::claims::{Audience, Claims};
    use product_identity_infrastructure::middleware::AuthenticatedUser;
    use shared_kernel::email::Email;
    use shared_kernel::id::Id;
    use tower::ServiceExt;
    use user_domain::entity::{User, UserKind, UserRole};

    use super::*;
    use crate::route_policy::BackendRoutePolicy;

    async fn insert_auth(
        mut req: Request<Body>,
        next: middleware::Next,
    ) -> axum::response::Response {
        req.extensions_mut()
            .insert(test_auth(vec![UserRole::Buyer]));
        next.run(req).await
    }

    fn test_auth(roles: Vec<UserRole>) -> AuthenticatedUser {
        let user = User::try_new_full(
            Id::new(),
            "sub-role-1",
            Email::try_new("role@example.com").unwrap(),
            None,
            "role-user",
            UserKind::Individual,
            None,
            None,
            roles,
            None,
            None,
            Utc::now(),
        )
        .unwrap();
        let claims = Claims {
            sub: "sub-role-1".to_owned(),
            email: Some("role@example.com".to_owned()),
            name: Some("role-user".to_owned()),
            preferred_username: None,
            jti: "jti-role".to_owned(),
            exp: 4_102_444_800,
            nbf: None,
            iss: "issuer".to_owned(),
            aud: Audience::Single("aud".to_owned()),
        };
        AuthenticatedUser { user, claims }
    }

    #[tokio::test]
    async fn middleware_rejects_matching_route_when_required_role_missing() {
        let state = BackendAuthorizationState::new(RoutePolicies::new(&[BackendRoutePolicy {
            method: "POST",
            path: "/listings",
            rate: None,
            required_roles: &[UserRole::Broker],
        }]));
        let app = Router::new()
            .route("/listings", post(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(state, enforce_backend_roles))
            .layer(middleware::from_fn(insert_auth));

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/listings")
                    .method("POST")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}
