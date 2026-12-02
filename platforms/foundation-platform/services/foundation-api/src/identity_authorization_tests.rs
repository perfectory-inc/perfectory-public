use std::error::Error;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::Utc;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde::Serialize;
use serde_json::json;
use tokio::sync::Notify;
use tower::ServiceExt;
use uuid::Uuid;
use wiremock::matchers::{body_json, header as header_matcher, method, path};
use wiremock::{Mock, MockServer, Request as WiremockRequest, Respond, ResponseTemplate};

use crate::identity_authorization::{
    AuthorizedPrincipal, HttpIdentityAuthorization, IdentityAuthorization,
    IdentityAuthorizationError, RequiredPrincipalKind,
};
use crate::identity_http_client::HttpIdentityClient;
use crate::identity_token_verifier::{IdentityTokenVerificationError, IdentityTokenVerifier};
use crate::routes::{router, router_with_traffic};
use crate::state::AppState;
use crate::traffic::TrafficConfig;

const TEST_KID: &str = "foundation-rsa-test-key";
const ROTATED_TEST_KID: &str = "foundation-rsa-rotated-key";
const TEST_AUDIENCE: &str = "foundation-api";

#[derive(Clone, Debug, Eq, PartialEq)]
struct AuthorizationCall {
    required_principal_kind: RequiredPrincipalKind,
    resource: String,
    action: String,
    resource_id: Option<String>,
    trace_id: String,
}

struct RecordingAuthorization {
    calls: Arc<Mutex<Vec<AuthorizationCall>>>,
    error: IdentityAuthorizationError,
}

struct BlockingAuthorization {
    calls: Arc<AtomicUsize>,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl IdentityAuthorization for RecordingAuthorization {
    async fn authorize(
        &self,
        _bearer: &str,
        required_principal_kind: RequiredPrincipalKind,
        resource: &str,
        action: &str,
        resource_id: Option<&str>,
        trace_id: &str,
    ) -> Result<AuthorizedPrincipal, IdentityAuthorizationError> {
        self.calls
            .lock()
            .map_err(|_| IdentityAuthorizationError::Unavailable)?
            .push(AuthorizationCall {
                required_principal_kind,
                resource: resource.to_owned(),
                action: action.to_owned(),
                resource_id: resource_id.map(str::to_owned),
                trace_id: trace_id.to_owned(),
            });
        Err(self.error)
    }
}

#[async_trait]
impl IdentityAuthorization for BlockingAuthorization {
    async fn authorize(
        &self,
        _bearer: &str,
        _required_principal_kind: RequiredPrincipalKind,
        _resource: &str,
        _action: &str,
        _resource_id: Option<&str>,
        _trace_id: &str,
    ) -> Result<AuthorizedPrincipal, IdentityAuthorizationError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        self.release.notified().await;
        Err(IdentityAuthorizationError::Unavailable)
    }
}

#[derive(Clone)]
struct ServiceRouteCase {
    name: &'static str,
    method: Method,
    uri: &'static str,
    resource: &'static str,
    action: &'static str,
    resource_id: Option<&'static str>,
}

#[tokio::test]
async fn service_route_matrix_derives_policy_and_fails_closed() -> Result<(), Box<dyn Error>> {
    for case in service_route_cases() {
        for (error, expected_status) in [
            (IdentityAuthorizationError::Forbidden, StatusCode::FORBIDDEN),
            (
                IdentityAuthorizationError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
                Arc::new(RecordingAuthorization {
                    calls: calls.clone(),
                    error,
                }),
            )?);
            let trace_id = format!("trace-{}-{}", case.name, expected_status.as_u16());

            let response = router(state)
                .oneshot(service_route_request(
                    &case,
                    Some("signed-service-token"),
                    &trace_id,
                )?)
                .await?;

            assert_eq!(response.status(), expected_status, "route: {}", case.name);
            assert_eq!(
                *calls.lock().map_err(|_| "authorization calls poisoned")?,
                vec![AuthorizationCall {
                    required_principal_kind: RequiredPrincipalKind::Service,
                    resource: case.resource.to_owned(),
                    action: case.action.to_owned(),
                    resource_id: case.resource_id.map(str::to_owned),
                    trace_id,
                }],
                "route: {}",
                case.name
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn service_route_matrix_rejects_missing_bearer_without_policy_call(
) -> Result<(), Box<dyn Error>> {
    for case in service_route_cases() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
            Arc::new(RecordingAuthorization {
                calls: calls.clone(),
                error: IdentityAuthorizationError::Forbidden,
            }),
        )?);

        let response = router(state)
            .oneshot(service_route_request(&case, None, "trace-missing")?)
            .await?;

        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "route: {}",
            case.name
        );
        assert!(
            calls
                .lock()
                .map_err(|_| "authorization calls poisoned")?
                .is_empty(),
            "route: {}",
            case.name
        );
    }
    Ok(())
}

#[tokio::test]
async fn protected_get_head_requests_cannot_bypass_authorization() -> Result<(), Box<dyn Error>> {
    for case in service_route_cases()
        .into_iter()
        .filter(|case| case.method == Method::GET)
    {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
            Arc::new(RecordingAuthorization {
                calls: calls.clone(),
                error: IdentityAuthorizationError::Forbidden,
            }),
        )?);
        let head_case = ServiceRouteCase {
            method: Method::HEAD,
            ..case.clone()
        };

        let response = router(state)
            .oneshot(service_route_request(&head_case, None, "trace-head")?)
            .await?;

        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "route: {}",
            case.name
        );
        assert!(calls
            .lock()
            .map_err(|_| "authorization calls poisoned")?
            .is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn staff_path_routes_forward_exact_resource_id() -> Result<(), Box<dyn Error>> {
    let cases = [
        (
            Method::PATCH,
            "/catalog/v1/complexes/018f7c6a-0000-7000-8000-000000000011",
            "018f7c6a-0000-7000-8000-000000000011",
        ),
        (
            Method::POST,
            "/catalog/v1/normalization/proposals/018f7c6a-0000-7000-8000-000000000013/approve",
            "018f7c6a-0000-7000-8000-000000000013",
        ),
        (
            Method::POST,
            "/catalog/v1/normalization/applications/018f7c6a-0000-7000-8000-000000000014/rollback",
            "018f7c6a-0000-7000-8000-000000000014",
        ),
    ];

    for (method, uri, resource_id) in cases {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
            Arc::new(RecordingAuthorization {
                calls: calls.clone(),
                error: IdentityAuthorizationError::Forbidden,
            }),
        )?);
        let response = router(state)
            .oneshot(protected_request(
                method,
                uri,
                "staff-token",
                "trace-staff-id",
            )?)
            .await?;

        assert_eq!(response.status(), StatusCode::FORBIDDEN, "route: {uri}");
        assert_eq!(
            *calls.lock().map_err(|_| "authorization calls poisoned")?,
            vec![AuthorizationCall {
                required_principal_kind: RequiredPrincipalKind::Staff,
                resource: "foundation.catalog".to_owned(),
                action: "write".to_owned(),
                resource_id: Some(resource_id.to_owned()),
                trace_id: "trace-staff-id".to_owned(),
            }]
        );
    }
    Ok(())
}

#[tokio::test]
async fn public_health_route_bypasses_identity_policy() -> Result<(), Box<dyn Error>> {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
        Arc::new(RecordingAuthorization {
            calls: calls.clone(),
            error: IdentityAuthorizationError::Forbidden,
        }),
    )?);

    let response = router(state)
        .oneshot(Request::builder().uri("/healthz").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(calls
        .lock()
        .map_err(|_| "authorization calls poisoned")?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn a_time_claim_of_the_wrong_type_or_an_hmac_token_is_unauthorized(
) -> Result<(), Box<dyn Error>> {
    let zitadel = MockServer::start().await;
    mount_zitadel_metadata(&zitadel).await;
    let verifier = IdentityTokenVerifier::new(
        zitadel.uri(),
        TEST_AUDIENCE,
        Duration::from_secs(1),
        Duration::from_secs(2),
    )?;
    let now = Utc::now().timestamp();
    let claims = json!({"sub": "service-subject", "iat": now, "exp": now + 300, "iss": zitadel.uri(),
                        "aud": TEST_AUDIENCE, "principal_kind": "service"});
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(TEST_KID.to_owned());
    let rsa = test_rsa_key().encoding.clone();
    let mut started = claims.clone();
    started["nbf"] = json!(now - 60);
    assert!(verifier
        .verify(&encode(&header, &started, &rsa)?)
        .await
        .is_ok());
    // GHSA-h395-gr6q-cpjc: a string `nbf` or `exp` must not read as an absent claim.
    let later = (now + 86_400).to_string();
    for (claim, value) in [
        ("nbf", json!(later)),
        ("exp", json!(later)),
        ("nbf", json!(now + 86_400)),
    ] {
        let mut forged = claims.clone();
        forged[claim] = value.clone();
        let result = verifier.verify(&encode(&header, &forged, &rsa)?).await;
        assert!(
            matches!(result, Err(IdentityTokenVerificationError::Unauthorized)),
            "{claim} = {value}"
        );
    }
    // Algorithm confusion: the header says HS256 and the "secret" is the published RSA key.
    let mut hmac = Header::new(Algorithm::HS256);
    hmac.kid = Some(TEST_KID.to_owned());
    let token = encode(
        &hmac,
        &claims,
        &EncodingKey::from_secret(test_rsa_key().n.as_bytes()),
    )?;
    assert!(matches!(
        verifier.verify(&token).await,
        Err(IdentityTokenVerificationError::Unauthorized)
    ));
    Ok(())
}

#[tokio::test]
async fn forged_service_token_is_unauthorized_before_identity_policy_call(
) -> Result<(), Box<dyn Error>> {
    let zitadel = MockServer::start().await;
    mount_zitadel_metadata(&zitadel).await;
    let identity = MockServer::start().await;
    let verifier = IdentityTokenVerifier::new(
        zitadel.uri(),
        TEST_AUDIENCE,
        Duration::from_secs(1),
        Duration::from_secs(2),
    )?;
    let valid_token = signed_token(&zitadel.uri(), "service")?;
    assert!(
        verifier.verify(&valid_token).await.is_ok(),
        "prime the verifier before testing local signature rejection"
    );
    let client = HttpIdentityClient::new(
        identity.uri(),
        Duration::from_millis(100),
        Duration::from_millis(200),
    )?;
    let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
        Arc::new(HttpIdentityAuthorization::new(
            verifier,
            client,
            Duration::from_secs(1),
        )),
    )?);
    let token = corrupt_signature(&valid_token);
    let normalization = service_route_cases()
        .into_iter()
        .find(|case| case.name == "normalization_proposal")
        .ok_or("normalization route missing")?;

    let response = router(state)
        .oneshot(service_route_request(
            &normalization,
            Some(&token),
            "trace-forged-route",
        )?)
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(identity
        .received_requests()
        .await
        .unwrap_or_default()
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn principal_kind_mismatch_is_forbidden_before_identity_policy_call(
) -> Result<(), Box<dyn Error>> {
    let zitadel = MockServer::start().await;
    mount_zitadel_metadata(&zitadel).await;
    let identity = MockServer::start().await;
    let verifier = IdentityTokenVerifier::new(
        zitadel.uri(),
        TEST_AUDIENCE,
        Duration::from_millis(100),
        Duration::from_millis(200),
    )?;
    let client = HttpIdentityClient::new(
        identity.uri(),
        Duration::from_millis(100),
        Duration::from_millis(200),
    )?;
    let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
        Arc::new(HttpIdentityAuthorization::new(
            verifier,
            client,
            Duration::from_secs(1),
        )),
    )?);
    let token = signed_token(&zitadel.uri(), "staff")?;
    let route = service_route_cases()[0].clone();

    let response = router(state)
        .oneshot(service_route_request(
            &route,
            Some(&token),
            "trace-kind-mismatch",
        )?)
        .await?;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(identity
        .received_requests()
        .await
        .unwrap_or_default()
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn identity_policy_timeout_returns_service_unavailable_through_router(
) -> Result<(), Box<dyn Error>> {
    let zitadel = MockServer::start().await;
    mount_zitadel_metadata(&zitadel).await;
    let identity = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/identity/v1/policy/decisions"))
        .and(body_json(json!({
            "resource": "foundation.normalization",
            "action": "propose",
            "resource_id": null,
            "trace_id": "trace-policy-timeout"
        })))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(100)))
        // Timed out, not re-sent: only a request that never reached Identity is retried.
        .expect(1)
        .mount(&identity)
        .await;
    let verifier = IdentityTokenVerifier::new(
        zitadel.uri(),
        TEST_AUDIENCE,
        Duration::from_millis(100),
        Duration::from_millis(200),
    )?;
    let client = HttpIdentityClient::new(
        identity.uri(),
        Duration::from_millis(20),
        Duration::from_millis(20),
    )?;
    let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
        Arc::new(HttpIdentityAuthorization::new(
            verifier,
            client,
            Duration::from_secs(1),
        )),
    )?);
    let token = signed_token(&zitadel.uri(), "service")?;
    let normalization = service_route_cases()
        .into_iter()
        .find(|case| case.name == "normalization_proposal")
        .ok_or("normalization route missing")?;

    let response = router(state)
        .oneshot(service_route_request(
            &normalization,
            Some(&token),
            "trace-policy-timeout",
        )?)
        .await?;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn catalog_write_derives_identity_policy_and_maps_deny_to_forbidden(
) -> Result<(), Box<dyn Error>> {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let authorization = Arc::new(RecordingAuthorization {
        calls: calls.clone(),
        error: IdentityAuthorizationError::Forbidden,
    });
    let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
        authorization,
    )?);
    let response = router(state)
        .oneshot(catalog_write_request("staff-token", "trace-route-deny")?)
        .await?;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        *calls.lock().map_err(|_| "authorization calls poisoned")?,
        vec![AuthorizationCall {
            required_principal_kind: RequiredPrincipalKind::Staff,
            resource: "foundation.catalog".to_owned(),
            action: "write".to_owned(),
            resource_id: None,
            trace_id: "trace-route-deny".to_owned(),
        }]
    );
    Ok(())
}

#[tokio::test]
async fn identity_infrastructure_failure_never_allows_catalog_write() -> Result<(), Box<dyn Error>>
{
    let authorization = Arc::new(RecordingAuthorization {
        calls: Arc::new(Mutex::new(Vec::new())),
        error: IdentityAuthorizationError::Unavailable,
    });
    let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
        authorization,
    )?);
    let response = router(state)
        .oneshot(catalog_write_request("staff-token", "trace-route-timeout")?)
        .await?;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn identity_dependency_timeout_returns_503_before_outer_timeout() -> Result<(), Box<dyn Error>>
{
    let zitadel = MockServer::start().await;
    mount_zitadel_metadata(&zitadel).await;
    let identity = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/identity/v1/policy/decisions"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(200)))
        .mount(&identity)
        .await;
    let verifier = IdentityTokenVerifier::new(
        zitadel.uri(),
        TEST_AUDIENCE,
        Duration::from_secs(1),
        Duration::from_secs(2),
    )?;
    let token = signed_token(&zitadel.uri(), "staff")?;
    assert!(
        verifier.verify(&token).await.is_ok(),
        "prime token metadata so this test isolates the policy timeout"
    );
    let client = HttpIdentityClient::new(
        identity.uri(),
        Duration::from_millis(50),
        Duration::from_millis(200),
    )?;
    let authorization =
        HttpIdentityAuthorization::new(verifier, client, Duration::from_millis(100));
    let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
        Arc::new(authorization),
    )?);
    let traffic = TrafficConfig {
        request_timeout_ms: 2_000,
        ..TrafficConfig::default()
    };
    let started = tokio::time::Instant::now();
    let response = router_with_traffic(state, traffic)
        .oneshot(catalog_write_request(&token, "trace-route-timeout")?)
        .await?;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(started.elapsed() < Duration::from_secs(2));
    Ok(())
}

#[tokio::test]
async fn concurrency_budget_includes_identity_authorization() -> Result<(), Box<dyn Error>> {
    let calls = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let authorization = Arc::new(BlockingAuthorization {
        calls: calls.clone(),
        entered: entered.clone(),
        release: release.clone(),
    });
    let state = Arc::new(AppState::bootstrap_for_test_with_identity_authorization(
        authorization,
    )?);
    let traffic = TrafficConfig {
        request_timeout_ms: 500,
        max_concurrency: 1,
        ..TrafficConfig::default()
    };
    let app = router_with_traffic(state, traffic);
    let first_route = service_route_cases()[0].clone();
    let first = tokio::spawn(app.clone().oneshot(service_route_request(
        &first_route,
        Some("service-token"),
        "trace-concurrency-1",
    )?));
    tokio::time::timeout(Duration::from_millis(100), entered.notified()).await?;

    let second = tokio::time::timeout(
        Duration::from_millis(100),
        app.oneshot(service_route_request(
            &first_route,
            Some("service-token"),
            "trace-concurrency-2",
        )?),
    )
    .await??;

    assert_eq!(second.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    release.notify_one();
    assert_eq!(first.await??.status(), StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[test]
fn identity_endpoints_require_https_except_explicit_loopback() {
    let timeout = Duration::from_millis(100);

    assert!(HttpIdentityClient::new("http://identity.example.com", timeout, timeout).is_err());
    assert!(IdentityTokenVerifier::new(
        "http://issuer.example.com",
        TEST_AUDIENCE,
        timeout,
        timeout,
    )
    .is_err());
    assert!(HttpIdentityClient::new("http://localhost:18080", timeout, timeout).is_ok());
    assert!(
        IdentityTokenVerifier::new("http://127.0.0.1:18081", TEST_AUDIENCE, timeout, timeout,)
            .is_ok()
    );
}

#[tokio::test]
async fn discovery_rejects_cross_origin_jwks_uri_before_fetch() -> Result<(), Box<dyn Error>> {
    let issuer = MockServer::start().await;
    let foreign_jwks = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/openid-configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jwks_uri": format!("{}/keys", foreign_jwks.uri())
        })))
        .mount(&issuer)
        .await;
    let verifier = IdentityTokenVerifier::new(
        issuer.uri(),
        TEST_AUDIENCE,
        Duration::from_millis(100),
        Duration::from_millis(200),
    )?;
    let token = signed_token(&issuer.uri(), "service")?;

    let result = verifier.verify(&token).await;

    assert_eq!(
        result,
        Err(crate::identity_token_verifier::IdentityTokenVerificationError::Infrastructure)
    );
    assert!(foreign_jwks
        .received_requests()
        .await
        .unwrap_or_default()
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn unknown_kid_refresh_is_single_flight_and_rate_limited() -> Result<(), Box<dyn Error>> {
    let zitadel = MockServer::start().await;
    let jwks_fetches = Arc::new(AtomicUsize::new(0));
    mount_rotating_zitadel_metadata(&zitadel, jwks_fetches.clone()).await;
    let cooldown = Duration::from_millis(60);
    let verifier = IdentityTokenVerifier::new_with_unknown_kid_cooldown(
        zitadel.uri(),
        TEST_AUDIENCE,
        Duration::from_millis(100),
        Duration::from_millis(200),
        cooldown,
    )?;
    let cached_token = signed_token(&zitadel.uri(), "service")?;
    assert!(verifier.verify(&cached_token).await.is_ok());
    assert_eq!(jwks_fetches.load(Ordering::SeqCst), 1);

    let random_tokens = (0..16)
        .map(|index| signed_token_with_kid(&zitadel.uri(), "service", &format!("random-{index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let mut attempts = Vec::new();
    for token in random_tokens {
        let verifier = verifier.clone();
        attempts.push(tokio::spawn(async move { verifier.verify(&token).await }));
    }
    for attempt in attempts {
        assert_eq!(
            attempt.await?,
            Err(crate::identity_token_verifier::IdentityTokenVerificationError::Unauthorized)
        );
    }

    assert_eq!(jwks_fetches.load(Ordering::SeqCst), 2);
    assert!(verifier.verify(&cached_token).await.is_ok());
    let another_unknown = signed_token_with_kid(&zitadel.uri(), "service", "another-random")?;
    assert_eq!(
        verifier.verify(&another_unknown).await,
        Err(crate::identity_token_verifier::IdentityTokenVerificationError::Unauthorized)
    );
    assert_eq!(jwks_fetches.load(Ordering::SeqCst), 2);

    tokio::time::sleep(cooldown + Duration::from_millis(10)).await;
    let rotated_token = signed_token_with_kid(&zitadel.uri(), "service", ROTATED_TEST_KID)?;
    assert!(verifier.verify(&rotated_token).await.is_ok());
    assert_eq!(jwks_fetches.load(Ordering::SeqCst), 3);
    Ok(())
}

#[tokio::test]
async fn http_identity_client_forwards_only_bearer_and_published_decision_body(
) -> Result<(), Box<dyn Error>> {
    let identity = MockServer::start().await;
    let principal_id = Uuid::now_v7();
    Mock::given(method("POST"))
        .and(path("/identity/v1/policy/decisions"))
        .and(header_matcher("authorization", "Bearer signed-token"))
        .and(body_json(json!({
            "resource": "foundation.catalog",
            "action": "read",
            "resource_id": "parcel-1",
            "trace_id": "trace-client-1"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "principal_id": principal_id,
            "decision": "deny",
            "reason_code": "missing_service_capability",
            "evaluated_at": Utc::now(),
        })))
        .expect(1)
        .mount(&identity)
        .await;
    // What is forwarded is the subject here, not how fast: on 2026-11-13 a stalled CI runner let
    // the 200 ms this client used to get pass before the mock answered, and the merge queue
    // dropped the pull request under test and the two queued behind it.
    let client = HttpIdentityClient::new(
        identity.uri(),
        Duration::from_secs(5),
        Duration::from_secs(10),
    )?;

    let result = client
        .authorize(
            "signed-token",
            "foundation.catalog",
            "read",
            Some("parcel-1"),
            "trace-client-1",
        )
        .await;

    assert_eq!(result, Err(IdentityAuthorizationError::Forbidden));
    Ok(())
}

#[tokio::test]
async fn invalid_signature_is_unauthorized_before_identity_policy_call(
) -> Result<(), Box<dyn Error>> {
    let zitadel = MockServer::start().await;
    mount_zitadel_metadata(&zitadel).await;
    let identity = MockServer::start().await;
    let verifier = IdentityTokenVerifier::new(
        zitadel.uri(),
        TEST_AUDIENCE,
        Duration::from_secs(1),
        Duration::from_secs(2),
    )?;
    let valid_token = signed_token(&zitadel.uri(), "service")?;
    assert!(
        verifier.verify(&valid_token).await.is_ok(),
        "prime the verifier before testing local signature rejection"
    );
    let client = HttpIdentityClient::new(
        identity.uri(),
        Duration::from_millis(100),
        Duration::from_millis(200),
    )?;
    let authorization = HttpIdentityAuthorization::new(verifier, client, Duration::from_secs(1));
    let token = corrupt_signature(&valid_token);

    let result = authorization
        .authorize(
            &token,
            RequiredPrincipalKind::Service,
            "foundation.catalog",
            "read",
            None,
            "trace-forged",
        )
        .await;

    assert_eq!(result, Err(IdentityAuthorizationError::Unauthorized));
    assert!(identity
        .received_requests()
        .await
        .unwrap_or_default()
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn identity_request_timeout_fails_closed() -> Result<(), Box<dyn Error>> {
    let identity = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/identity/v1/policy/decisions"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(200)))
        // A request Identity is still working on is not sent again.
        .expect(1)
        .mount(&identity)
        .await;
    let client = HttpIdentityClient::new(
        identity.uri(),
        Duration::from_millis(20),
        Duration::from_millis(20),
    )?;

    let result = client
        .authorize(
            "signed-token",
            "foundation.catalog",
            "write",
            None,
            "trace-timeout",
        )
        .await;

    assert_eq!(result, Err(IdentityAuthorizationError::Unavailable));
    Ok(())
}

/// 2026-10-17: Dawneer's review list answered 503 in 0.5-1 s while Identity was healthy. The
/// policy decision was cut at one fifth of the authorization budget (400 ms of 2 s) and sent
/// again, so a staff decision that took longer than a slice failed though the budget had time.
///
/// The budget is 10 s and the decision takes 2.5 s (a slice is 2 s): the ratio is the subject, and
/// a 2 s budget left the token metadata fetches 400 ms each, which a stalled CI runner used up
/// before the decision was ever asked (2026-11-13, merge queue).
#[tokio::test]
async fn a_policy_decision_slower_than_a_budget_slice_is_answered_within_the_budget(
) -> Result<(), Box<dyn Error>> {
    let zitadel = MockServer::start().await;
    mount_zitadel_metadata(&zitadel).await;
    let identity = MockServer::start().await;
    let principal_id = Uuid::now_v7();
    Mock::given(method("POST"))
        .and(path("/identity/v1/policy/decisions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(2_500))
                .set_body_json(json!({
                    "principal_id": principal_id,
                    "decision": "allow",
                    "reason_code": "staff_role",
                    "evaluated_at": Utc::now(),
                })),
        )
        .expect(1)
        .mount(&identity)
        .await;
    let authorization = crate::state::http_identity_authorization(
        zitadel.uri(),
        TEST_AUDIENCE.to_owned(),
        identity.uri(),
        Duration::from_secs(10),
    )?;
    let token = signed_token(&zitadel.uri(), "staff")?;

    let principal = authorization
        .authorize(
            &token,
            RequiredPrincipalKind::Staff,
            "foundation.lineage",
            "review",
            None,
            "trace-slow-decision",
        )
        .await?;

    assert_eq!(principal.principal_id, principal_id);
    Ok(())
}

fn catalog_write_request(token: &str, trace_id: &str) -> Result<Request<Body>, axum::http::Error> {
    let body = json!({
        "official_complex_code": "1234567",
        "name": "test complex",
        "kind": "national",
        "primary_bjdong_code": "9999900101",
        "area_m2": 1000
    });
    Request::builder()
        .method(Method::POST)
        .uri("/catalog/v1/complexes")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-request-id", trace_id)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
}

fn protected_request(
    method: Method,
    uri: &str,
    token: &str,
    trace_id: &str,
) -> Result<Request<Body>, axum::http::Error> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-request-id", trace_id)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
}

fn service_route_cases() -> [ServiceRouteCase; 3] {
    // The parcel and building catalog reads were retired (root ADR-0109, ADR-0194 §3), so no
    // PNU-scoped read is left; `complex_notices` is the representative catalog read. Several tests
    // use `service_route_cases()[0]` as that representative, so it must stay a live route.
    [
        // Was `complex_parcels` until ADR-0021 deleted that route. Replaced rather than dropped:
        // this is the matrix's only complex-id-scoped case, so removing it would have stopped
        // anything from proving that a complex route passes its own `{id}` to the policy as the
        // resource id. `/notices` carries the identical `protected_route(.., SERVICE_CATALOG_READ,
        // Some("id"))` shape.
        ServiceRouteCase {
            name: "complex_notices",
            method: Method::GET,
            uri: "/catalog/v1/complexes/018f7c6a-0000-7000-8000-000000000001/notices",
            resource: "foundation.catalog",
            action: "read",
            resource_id: Some("018f7c6a-0000-7000-8000-000000000001"),
        },
        ServiceRouteCase {
            name: "lakehouse_artifact",
            method: Method::POST,
            uri: "/internal/lakehouse/artifacts",
            resource: "foundation.lakehouse",
            action: "write",
            resource_id: None,
        },
        ServiceRouteCase {
            name: "normalization_proposal",
            method: Method::POST,
            uri: "/internal/normalization/proposals",
            resource: "foundation.normalization",
            action: "propose",
            resource_id: None,
        },
    ]
}

fn service_route_request(
    case: &ServiceRouteCase,
    token: Option<&str>,
    trace_id: &str,
) -> Result<Request<Body>, axum::http::Error> {
    let mut request = Request::builder()
        .method(case.method.clone())
        .uri(case.uri)
        .header("x-request-id", trace_id)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::from("{}"))
}

async fn mount_zitadel_metadata(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/.well-known/openid-configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jwks_uri": format!("{}/keys", server.uri())
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/keys"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "keys": [{
                "kty": "RSA",
                "use": "sig",
                "kid": TEST_KID,
                "alg": "RS256",
                "n": test_rsa_key().n,
                "e": test_rsa_key().e
            }]
        })))
        .mount(server)
        .await;
}

#[derive(Clone)]
struct RotatingJwksResponse {
    fetches: Arc<AtomicUsize>,
}

impl Respond for RotatingJwksResponse {
    fn respond(&self, _request: &WiremockRequest) -> ResponseTemplate {
        let fetch = self.fetches.fetch_add(1, Ordering::SeqCst);
        let mut keys = vec![json!({
            "kty": "RSA",
            "use": "sig",
            "kid": TEST_KID,
            "alg": "RS256",
            "n": test_rsa_key().n,
            "e": test_rsa_key().e
        })];
        if fetch >= 2 {
            keys.push(json!({
                "kty": "RSA",
                "use": "sig",
                "kid": ROTATED_TEST_KID,
                "alg": "RS256",
                "n": test_rsa_key().n,
                "e": test_rsa_key().e
            }));
        }
        ResponseTemplate::new(200).set_body_json(json!({ "keys": keys }))
    }
}

async fn mount_rotating_zitadel_metadata(server: &MockServer, fetches: Arc<AtomicUsize>) {
    Mock::given(method("GET"))
        .and(path("/.well-known/openid-configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jwks_uri": format!("{}/keys", server.uri())
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/keys"))
        .respond_with(RotatingJwksResponse { fetches })
        .mount(server)
        .await;
}

#[derive(Serialize)]
struct SignedClaims<'a> {
    sub: &'a str,
    iat: i64,
    exp: i64,
    iss: &'a str,
    aud: &'a str,
    principal_kind: &'a str,
}

fn signed_token(issuer: &str, principal_kind: &str) -> Result<String, Box<dyn Error>> {
    signed_token_with_kid(issuer, principal_kind, TEST_KID)
}

fn signed_token_with_kid(
    issuer: &str,
    principal_kind: &str,
    kid: &str,
) -> Result<String, Box<dyn Error>> {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.to_owned());
    let now = Utc::now().timestamp();
    Ok(encode(
        &header,
        &SignedClaims {
            sub: "service-subject",
            iat: now,
            exp: now + 300,
            iss: issuer,
            aud: TEST_AUDIENCE,
            principal_kind,
        },
        &test_rsa_key().encoding,
    )?)
}

fn corrupt_signature(token: &str) -> String {
    let Some((signing_input, signature)) = token.rsplit_once('.') else {
        return token.to_owned();
    };
    format!("{signing_input}.{}", "A".repeat(signature.len()))
}

/// A test signing key made when the tests run, so no private key sits in the repository (W123,
/// 2026-12-02: this file carried a committed RSA private key whose PEM header `format!` split, so
/// the secret scanner saw no `BEGIN PRIVATE KEY` line). aws-lc-rs generates it once per process.
struct TestRsaKey {
    encoding: EncodingKey,
    n: String,
    e: String,
}

#[allow(clippy::expect_used, clippy::panic)]
fn test_rsa_key() -> &'static TestRsaKey {
    use base64::Engine as _;
    static KEY: std::sync::OnceLock<TestRsaKey> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        let pair = aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048)
            .expect("generate an RSA test key");
        let der: aws_lc_rs::encoding::Pkcs8V1Der<'static> =
            aws_lc_rs::encoding::AsDer::as_der(&pair).expect("encode the test key as PKCS#8");
        let bytes: &[u8] = der.as_ref();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----
{}
-----END PRIVATE KEY-----
",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        let encoding = EncodingKey::from_rsa_pem(pem.as_bytes()).expect("read the test key");
        let jwk = jsonwebtoken::jwk::Jwk::from_encoding_key(&encoding, Algorithm::RS256)
            .expect("test key JWK");
        let jsonwebtoken::jwk::AlgorithmParameters::RSA(rsa) = jwk.algorithm else {
            panic!("an RSA key gives RSA parameters");
        };
        TestRsaKey {
            encoding,
            n: rsa.n,
            e: rsa.e,
        }
    })
}
