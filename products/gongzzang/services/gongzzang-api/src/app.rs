use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use axum::routing::get;
use axum::{middleware, Router};
use product_identity_infrastructure::middleware::{auth_layer, signed_in_layer, AuthState};
use tower_http::trace::TraceLayer;

use crate::backend_authorization::{enforce_backend_roles, BackendAuthorizationState};
use crate::backend_rate_limit::{
    self, enforce_backend_rate_limit, BackendRateLimitState, PgBackendRateLimiter,
};
use crate::route_policy::RoutePolicies;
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
    let listings_state = routes::listings::ListingsState {
        listing_api: startup::build_listing_api()?,
    };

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

    let listings_router: Router<()> = Router::new()
        // The list and one listing as the signed-in member, so the platform shows them what their visibility allows.
        .route(
            "/listings",
            get(routes::listings::pass_to_platform).post(routes::listings::pass_to_platform),
        )
        .route("/listings/mine", get(routes::listings::pass_to_platform))
        // A transition, `{id}:{action}` (submit, close): one segment, as the platform's.
        .route(
            "/listings/{id}",
            get(routes::listings::pass_to_platform)
                .put(routes::listings::pass_to_platform)
                .post(routes::listings::pass_to_platform),
        )
        .route(
            "/listings/{id}/newest",
            get(routes::listings::pass_to_platform),
        )
        .route(
            "/listings/{id}/photos",
            get(routes::listings::pass_to_platform),
        )
        .route(
            "/listings/{id}/reports",
            axum::routing::post(routes::listings::pass_to_platform),
        )
        .route(
            "/listings/photos",
            axum::routing::post(routes::listings::pass_to_platform),
        )
        .route(
            "/listings/photos/{upload_id}",
            axum::routing::post(routes::listings::pass_to_platform),
        )
        .with_state(listings_state.clone())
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
            axum::routing::post(routes::bookmarks::toggle_bookmark)
                .delete(routes::bookmarks::delete_bookmark),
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

    let brokerages_state = routes::brokerages::BrokeragesState {
        members: members.clone(),
    };
    let brokerages_router: Router<()> = Router::new()
        .route(
            "/me/brokerages",
            get(routes::brokerages::list_my_brokerages).post(routes::brokerages::claim_brokerage),
        )
        .route(
            "/me/brokerages/{brokerage_id}/invite",
            get(routes::brokerages::brokerage_invite)
                .post(routes::brokerages::remake_brokerage_invite),
        )
        .route(
            "/me/brokerages/{brokerage_id}/members",
            get(routes::brokerages::office_members),
        )
        .route(
            "/me/brokerages/{brokerage_id}/members/{member_id}",
            axum::routing::post(routes::brokerages::set_office_member_role),
        )
        .route(
            "/me/brokerages/{brokerage_id}/members/{member_id}/remove",
            axum::routing::post(routes::brokerages::remove_office_member),
        )
        .route(
            "/me/brokerage-invites/{code}",
            get(routes::brokerages::invited_brokerage),
        )
        .route(
            "/me/brokerage-invites/{code}/join",
            axum::routing::post(routes::brokerages::join_brokerage),
        )
        .route(
            "/me/businesses",
            get(routes::businesses::list_my_businesses).post(routes::businesses::claim_business),
        )
        .route(
            "/me/business-certificates",
            axum::routing::post(routes::businesses::upload_business_certificate)
                // base64 makes the photo a third larger.
                .layer(axum::extract::DefaultBodyLimit::max(
                    routes::businesses::CERTIFICATE_MAX_BYTES / 3 * 4 + 1024,
                )),
        )
        .route(
            "/me/business-documents",
            axum::routing::post(routes::businesses::upload_business_document).layer(
                axum::extract::DefaultBodyLimit::max(
                    routes::businesses::CERTIFICATE_MAX_BYTES / 3 * 4 + 1024,
                ),
            ),
        )
        .with_state(brokerages_state)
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
    let sign_up_router: Router<()> = sign_up_routes()
        .with_state(membership_state.clone())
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
    let consents_router: Router<()> = Router::new()
        .route(
            "/me/consents",
            get(routes::membership::consents).post(routes::membership::answer),
        )
        .with_state(membership_state)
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
            axum::routing::patch(routes::notifications::mark_read),
        )
        .route(
            "/me/notifications/mark-all-read",
            axum::routing::post(routes::notifications::mark_all_read),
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
        .route(
            "/internal/sign-in/options",
            axum::routing::post(routes::sign_in::options),
        )
        .route(
            "/internal/sign-in/password",
            axum::routing::post(routes::sign_in::password),
        )
        .route(
            "/internal/sign-in/idp",
            axum::routing::post(routes::sign_in::idp),
        )
        .route(
            "/internal/sign-in/idp/finish",
            axum::routing::post(routes::sign_in::idp_finish),
        )
        .with_state(sign_in_state);
    let internal: Router<()> = Router::new()
        .route(
            "/internal/auth/event",
            axum::routing::post(routes::auth_event::post_auth_event),
        )
        .with_state(auth_event_state)
        .merge(sign_in);

    let app = public
        .merge(protected)
        .merge(listings_router)
        .merge(bookmarks_router)
        .merge(brokerages_router)
        .merge(notifications_router)
        .merge(sign_up_router)
        .merge(consents_router)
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

/// 가입까지의 경로: 아직 회원이 아닐 수 있어 로그인만 확인해요(`signed_in_layer`). 본인인증이 가입보다 먼저예요.
fn sign_up_routes() -> Router<routes::membership::MembershipState> {
    Router::new()
        .route("/me/membership", get(routes::membership::membership))
        .route(
            "/me/identity-verifications",
            axum::routing::post(routes::identity_verifications::start_identity_verification),
        )
        .route(
            "/me/sign-up",
            axum::routing::post(routes::membership::sign_up),
        )
        .route(
            "/me/identity",
            axum::routing::post(routes::membership::record_identity),
        )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use product_identity_infrastructure::middleware::{MemberToken, SignedIn};
    use tower::ServiceExt as _;

    use super::sign_up_routes;
    use crate::routes::membership::MembershipState;

    /// A person with a sign-in and no member yet reaches the member service on every step of a sign-up.
    #[tokio::test]
    async fn every_step_of_a_sign_up_takes_someone_who_is_no_member_yet() {
        let claims = serde_json::from_value(serde_json::json!({
            "sub": "a-sign-in", "jti": "a-token", "exp": 0, "iss": "an-issuer", "aud": "a-project",
        }))
        .unwrap();
        let app = sign_up_routes()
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
