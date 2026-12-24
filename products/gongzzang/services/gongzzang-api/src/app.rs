use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, patch, post};
use axum::{middleware, Router};
use product_identity_infrastructure::middleware::{auth_layer, signed_in_layer, AuthState};
use tower_http::trace::TraceLayer;

use crate::backend_authorization::{enforce_backend_roles, BackendAuthorizationState};
use crate::backend_rate_limit::{
    self, enforce_backend_rate_limit, BackendRateLimitState, PgBackendRateLimiter,
};
use crate::route_policy::RoutePolicies;
use crate::routes::platform::{pass_signed_in, pass_to_platform, Platform};
use crate::settings::Settings;
use crate::startup::{
    build_client_ip_source, build_internal_auth_secret, build_verifier, connect_postgres,
    db_max_connections, is_production_env, required_setting, StartupError,
};
use crate::{http, routes, session_store, startup, traffic_auth_policy};

pub async fn run() -> ExitCode {
    match async_main().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(event = "startup_failed", error = %error, "api startup failed");
            ExitCode::FAILURE
        }
    }
}

#[allow(clippy::too_many_lines)]
async fn async_main() -> Result<(), StartupError> {
    let settings = Settings::from_env();
    let database_url = required_setting(settings.database_url, "DATABASE_URL")?;
    let dev_mode = settings.auth_dev_mode.as_deref() == Some("true");
    let is_production = is_production_env();

    let pool = connect_postgres(
        &database_url,
        db_max_connections(settings.db_max_connections, is_production)?,
    )
    .await?;

    let (members, member_directory) = startup::build_members(dev_mode)?;
    let (listing_api, member_api) = startup::build_platform()?;

    let verifier = build_verifier(dev_mode, is_production)?;
    let backend_rate_limiter: Arc<dyn backend_rate_limit::BackendRateLimiter> =
        Arc::new(PgBackendRateLimiter::new(pool.clone()));
    // One table from the registry, looked up by the route axum matched (route_policy.rs).
    let route_policies = RoutePolicies::new(traffic_auth_policy::BACKEND_ROUTE_POLICIES);
    let backend_rate_limit_state = BackendRateLimitState::new(
        backend_rate_limiter,
        route_policies.clone(),
        settings.gongzzang_load_token,
    );
    let backend_authorization_state = BackendAuthorizationState::new(route_policies);
    // The front door's client-address source, read by the rate limiter and the audit context.
    let client_ip_source = build_client_ip_source(is_production)?;

    let jti_denylist: Option<Arc<dyn product_identity_infrastructure::jti_denylist::JtiDenylist>> =
        Some(Arc::new(
            product_identity_infrastructure::jti_denylist::PgJtiDenylist::new(pool.clone()),
        ));
    // Expired sessions, denials, locks and rate windows read as absent; this deletes them. audit_log's months
    // exist before the first write (so a bad retention stops the start), and the sweep keeps them.
    session_store::keep_audit_months(&pool)
        .await
        .map_err(|source| StartupError::AuditMonths {
            source: Box::new(source),
        })?;
    tokio::spawn(session_store::sweep_expired(pool.clone()));

    let auth_state = AuthState {
        verifier,
        members: member_directory,
        jti_denylist,
        fail_closed_on_denylist_error: is_production,
    };

    let internal_auth_secret = build_internal_auth_secret(is_production)?;
    let auth_event_state = routes::auth_event::AuthEventState {
        pool,
        internal_auth_secret,
    };

    let health_state = routes::health::HealthState {
        pool: auth_event_state.pool.clone(),
    };

    let public: Router<()> = routes::health::public_router(health_state, !is_production);
    let protected: Router<()> = Router::new()
        .route("/users/me", get(routes::users::me))
        .layer(middleware::from_fn_with_state(
            backend_authorization_state.clone(),
            enforce_backend_roles,
        ))
        .layer(middleware::from_fn_with_state(
            backend_rate_limit_state.clone(),
            enforce_backend_rate_limit,
        ))
        .layer(middleware::from_fn_with_state(
            auth_state.clone(),
            auth_layer,
        ));

    let platform_router: Router<()> = listing_routes()
        .with_state(listing_api)
        .merge(member_routes().with_state(member_api.clone()))
        .layer(middleware::from_fn_with_state(
            backend_authorization_state.clone(),
            enforce_backend_roles,
        ))
        .layer(middleware::from_fn_with_state(
            backend_rate_limit_state.clone(),
            enforce_backend_rate_limit,
        ))
        .layer(middleware::from_fn_with_state(
            auth_state.clone(),
            auth_layer,
        ));

    let bookmarks_state = routes::bookmarks::BookmarksState {
        members: members.clone(),
    };
    let bookmarks_router: Router<()> = Router::new()
        .route(
            "/listings/{id}/bookmark",
            post(routes::bookmarks::toggle_bookmark).delete(routes::bookmarks::delete_bookmark),
        )
        .route("/me/bookmarks", get(routes::bookmarks::list_my_bookmarks))
        .with_state(bookmarks_state)
        .layer(middleware::from_fn_with_state(
            backend_authorization_state.clone(),
            enforce_backend_roles,
        ))
        .layer(middleware::from_fn_with_state(
            backend_rate_limit_state.clone(),
            enforce_backend_rate_limit,
        ))
        .layer(middleware::from_fn_with_state(
            auth_state.clone(),
            auth_layer,
        ));

    let membership_state = routes::membership::MembershipState {
        members: members.clone(),
    };
    let signed_in_router: Router<()> = signed_in_routes()
        .with_state(membership_state)
        .merge(
            Router::new()
                .route("/me/return", post(pass_signed_in))
                .route("/members/me", get(pass_signed_in))
                .with_state(member_api),
        )
        .layer(middleware::from_fn_with_state(
            backend_authorization_state.clone(),
            enforce_backend_roles,
        ))
        .layer(middleware::from_fn_with_state(
            backend_rate_limit_state.clone(),
            enforce_backend_rate_limit,
        ))
        .layer(middleware::from_fn_with_state(
            auth_state.clone(),
            signed_in_layer,
        ));
    let notifications_state = routes::notifications::NotificationsState {
        members: members.clone(),
    };
    let notifications_router: Router<()> = Router::new()
        .route(
            "/me/notifications",
            get(routes::notifications::list_notifications),
        )
        .route(
            "/me/notifications/unread-count",
            get(routes::notifications::unread_count),
        )
        .route(
            "/me/notifications/{id}/read",
            patch(routes::notifications::mark_read),
        )
        .route(
            "/me/notifications/mark-all-read",
            post(routes::notifications::mark_all_read),
        )
        .with_state(notifications_state)
        .layer(middleware::from_fn_with_state(
            backend_authorization_state,
            enforce_backend_roles,
        ))
        .layer(middleware::from_fn_with_state(
            backend_rate_limit_state,
            enforce_backend_rate_limit,
        ))
        .layer(middleware::from_fn_with_state(auth_state, auth_layer));

    let sign_in_state = routes::sign_in::SignInState {
        members,
        internal_auth_secret: auth_event_state.internal_auth_secret.clone(),
        caller: Settings::from_env()
            .foundation_platform_member_sign_in_caller
            .filter(|caller| !caller.is_empty())
            .map(Arc::from),
    };
    let sign_in: Router<()> = Router::new()
        .route("/internal/sign-in/options", post(routes::sign_in::options))
        .route(
            "/internal/sign-in/password",
            post(routes::sign_in::password),
        )
        .route("/internal/sign-in/idp", post(routes::sign_in::idp))
        .route(
            "/internal/sign-in/idp/finish",
            post(routes::sign_in::idp_finish),
        )
        .route("/internal/sign-in/terms", post(routes::sign_in::terms))
        .route(
            "/internal/sign-in/identity",
            post(routes::sign_in::identity),
        )
        .route(
            "/internal/sign-in/identity/finish",
            post(routes::sign_in::identity_finish),
        )
        .route(
            "/internal/sign-in/password/new",
            post(routes::sign_in::password_new),
        )
        .with_state(sign_in_state);
    let internal: Router<()> = Router::new()
        .route(
            "/internal/auth/event",
            post(routes::auth_event::post_auth_event),
        )
        .with_state(auth_event_state)
        .merge(sign_in);

    let app = public
        .merge(protected)
        .merge(platform_router)
        .merge(bookmarks_router)
        .merge(notifications_router)
        .merge(signed_in_router)
        .merge(internal)
        .layer(client_ip_source.into_extension())
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn(http::request_id::request_id_layer));

    let addr = Settings::from_env()
        .api_listen_addr
        .unwrap_or_else(|| "0.0.0.0:8080".to_owned());
    tracing::info!("api listening on {addr}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|source| StartupError::Bind {
            addr: addr.clone(),
            source,
        })?;
    // The socket peer is the `ConnectInfo` client-address source (http::client_address).
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(stopped())
    .await
    .map_err(|source| StartupError::Serve { source })
}

/// Resolves when the task is asked to stop: ECS sends SIGTERM, a terminal Ctrl-C.
async fn stopped() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// The largest photo the member service takes (its `papers.max_bytes`), which says itself what is too large.
const PAPER_MAX_BYTES: usize = 10 * 1024 * 1024;

/// What the platform's listing service answers a signed-in member: each route of ours is the platform's under `/v1`.
fn listing_routes() -> Router<Platform> {
    Router::new()
        // As the signed-in member, so the platform shows what their visibility allows.
        .route("/listings", get(pass_to_platform).post(pass_to_platform))
        .route("/listings/mine", get(pass_to_platform))
        // A transition, `{id}:{action}` (submit, close): one segment, as the platform's.
        .route(
            "/listings/{id}",
            get(pass_to_platform)
                .put(pass_to_platform)
                .post(pass_to_platform),
        )
        .route("/listings/{id}/newest", get(pass_to_platform))
        .route("/listings/{id}/photos", get(pass_to_platform))
        .route("/listings/{id}/reports", post(pass_to_platform))
        .route("/listings/photos", post(pass_to_platform))
        .route("/listings/photos/{upload_id}", post(pass_to_platform))
}

/// What the platform's member service answers a signed-in member, the same way.
fn member_routes() -> Router<Platform> {
    Router::new()
        .route("/me/memberships", get(pass_to_platform))
        .route("/me/claims", get(pass_to_platform).post(pass_to_platform))
        .route("/me/claims/{claim_id}/papers", post(pass_to_platform))
        .route(
            "/me/documents",
            // A little over: the member service refuses a photo past its limit in its own words.
            post(pass_to_platform).layer(DefaultBodyLimit::max(PAPER_MAX_BYTES + 1024 * 1024)),
        )
        .route("/me/documents/{document_id}", get(pass_to_platform))
        .route(
            "/organizations/{organization_id}/members",
            get(pass_to_platform),
        )
        .route(
            "/organizations/{organization_id}/members/{member_id}",
            patch(pass_to_platform).delete(pass_to_platform),
        )
        .route(
            "/organizations/{organization_id}/invite",
            get(pass_to_platform).post(pass_to_platform),
        )
        .route("/invites/{code}", get(pass_to_platform))
        .route("/invites/{code}/join", post(pass_to_platform))
}

/// 로그인만 확인하는 경로(`signed_in_layer`): 아직 회원이 아닌 사람의 가입까지(본인인증이 가입보다 먼저예요)와, 정지된
/// 회원도 하는 동의 관리. 누구에게 여는지는 회원 서비스가 정해요.
fn signed_in_routes() -> Router<routes::membership::MembershipState> {
    Router::new()
        .route("/me/membership", get(routes::membership::membership))
        .route(
            "/me/identity-verifications",
            post(routes::identity_verifications::start_identity_verification),
        )
        .route("/me/sign-up", post(routes::membership::sign_up))
        .route("/me/identity", post(routes::membership::record_identity))
        .route(
            "/me/consents",
            get(routes::membership::consents).post(routes::membership::answer),
        )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use product_identity_infrastructure::middleware::{MemberToken, SignedIn};
    use tower::ServiceExt as _;

    use super::signed_in_routes;
    use crate::routes::membership::MembershipState;

    /// A person with a sign-in and no member yet reaches the member service on every step of a sign-up, as one suspended
    /// does with their consents.
    #[tokio::test]
    async fn the_routes_of_a_sign_in_take_someone_who_is_no_member_who_may_act() {
        let claims = serde_json::from_value(serde_json::json!({
            "sub": "a-sign-in", "jti": "a-token", "exp": 0, "iss": "an-issuer", "aud": "a-project",
        }))
        .unwrap();
        let app = signed_in_routes()
            .with_state(MembershipState { members: None })
            .layer(axum::Extension(SignedIn {
                claims,
                token: MemberToken("a-token".into()),
            }));
        for (path, body) in [
            (
                "/me/identity-verifications",
                r#"{"return_url":"https://web.example.invalid/back"}"#,
            ),
            ("/me/sign-up", r#"{"consents":[],"identity_token":"a.b"}"#),
            ("/me/identity", r#"{"identity_token":"a.b"}"#),
            ("/me/consents", r#"{"answers":[]}"#),
        ] {
            let request = Request::post(path)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap();
            // No member service here: its 503 says the request came as far as asking it.
            assert_eq!(
                app.clone().oneshot(request).await.unwrap().status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "{path}"
            );
        }
    }
}
