//! One of our services shows another the token AWS signs for its role: whose it must be, whom for and until when.

use std::{sync::Arc, time::Duration};

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use foundation_disposable_database::issuer::{issuer, role_token, role_tokens};
use foundation_identity_token::IdentityTokenVerifier;
use service_shell::{
    routes, Api, Behind, Caller, Identities, Limits, RoleToken, Service, Services,
};
use tower::ServiceExt as _;
use wiremock::MockServer;

const AUDIENCE: &str = "the-other-service";
const ROLE: &str = "arn:aws:iam::000000000000:role/the-web";

#[derive(Clone)]
struct App;

impl<D> axum::extract::FromRef<Behind<D, Self>> for App {
    fn from_ref(behind: &Behind<D, Self>) -> Self {
        behind.state.clone()
    }
}

#[utoipa::path(get, path = "/v1/inside", responses((status = 200)))]
async fn inside(caller: Caller<Service>) -> &'static str {
    caller.0
}

/// The service whose one caller runs as [`ROLE`], and the verifier it knows the caller by.
fn service(issuer: &str) -> anyhow::Result<Router> {
    let tokens = IdentityTokenVerifier::new(
        issuer,
        AUDIENCE,
        Duration::from_secs(2),
        Duration::from_secs(5),
    )?;
    Api::new().route(Service("web"), routes!(inside)).router(
        &App,
        Identities {
            services: Some(Arc::new(Services {
                tokens: Arc::new(tokens),
                roles: [("web".to_owned(), ROLE.to_owned())].into(),
                secrets: [].into(),
            })),
            ..Identities::default()
        },
        Limits::default(),
    )
}

async fn answer(service: &Router, token: &str) -> anyhow::Result<StatusCode> {
    let request = Request::get("/v1/inside").header("authorization", format!("Bearer {token}"));
    Ok(service
        .clone()
        .oneshot(request.body(Body::empty())?)
        .await?
        .status())
}

#[tokio::test]
async fn only_the_callers_own_role_for_this_service_and_in_time_comes_in(
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let aws = issuer().await;
    let service = service(&aws.uri())?;
    let another = "arn:aws:iam::000000000000:role/another";
    for (audience, role, lasts_s, wanted) in [
        (AUDIENCE, ROLE, 300, StatusCode::OK),
        (AUDIENCE, another, 300, StatusCode::UNAUTHORIZED),
        ("another-service", ROLE, 300, StatusCode::UNAUTHORIZED),
        (AUDIENCE, ROLE, -300, StatusCode::UNAUTHORIZED),
    ] {
        let token = role_token(&aws.uri(), audience, role, lasts_s)?;
        assert_eq!(
            answer(&service, &token).await?,
            wanted,
            "{audience} {role} {lasts_s}"
        );
    }
    let elsewhere = role_token("https://another.invalid", AUDIENCE, ROLE, 300)?;
    assert_eq!(
        answer(&service, &elsewhere).await?,
        StatusCode::UNAUTHORIZED
    );
    Ok(())
}

#[tokio::test]
async fn no_one_comes_in_while_the_issuers_keys_were_never_read(
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let silent = MockServer::start().await;
    let token = role_token(&silent.uri(), AUDIENCE, ROLE, 300)?;
    assert_eq!(
        answer(&service(&silent.uri())?, &token).await?,
        StatusCode::SERVICE_UNAVAILABLE
    );
    Ok(())
}

#[tokio::test]
async fn a_token_is_asked_for_again_only_when_it_is_about_to_end(
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    for (lasts_s, asked) in [(300, 1), (30, 2)] {
        let aws = MockServer::start().await;
        let role = RoleToken::new(role_tokens(&aws, "synthetic", lasts_s).await, AUDIENCE);
        assert_eq!(role.get().await?, "synthetic");
        assert_eq!(role.get().await?, "synthetic");
        let requests = aws.received_requests().await.unwrap_or_default();
        assert_eq!(requests.len(), asked, "{lasts_s}");
        let body = String::from_utf8_lossy(&requests[0].body).into_owned();
        assert!(body.contains(AUDIENCE) && body.contains("DurationSeconds=300"));
    }
    Ok(())
}
