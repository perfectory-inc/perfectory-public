//! The service over fakes that say what was asked of them, a login server, and the tokens it is asked with.

use std::error::Error;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use authorization_application::ports::{
    ExternalAccountLinkPersistenceError, ExternalAccountLinkUnitOfWork, RoleGrantPersistenceError,
    RoleGrantUnitOfWork,
};
use authorization_application::{AssignStaffRole, EvaluateAccess, LinkStaffExternalAccount};
use authorization_domain::{Permission, RoleCode, RoleGrant};
use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{Duration, TimeZone, Utc};
use identity_api::router;
use identity_api::staff_accounts::StaffAccounts;
use identity_api::state::{AppState, AuditReader, ReadinessProbe, StaffAdministration};
use identity_contracts::PrincipalId;
use identity_shared_kernel::StaffId;
use jsonwebtoken::{encode, Algorithm, Header};
use serde::Serialize;
use serde_json::{json, Value};
use service_identity_application::ports::{
    IdentityAuditSink, ServiceAuthorizationAudit, ServiceCredentialVerifier,
};
use service_identity_application::AuthorizeServiceCall;
use service_identity_domain::{ServiceIdentityError, ValidatedServicePrincipal};
use service_identity_infrastructure::{ServicePrincipalReader, ZitadelMachineTokenVerifier};
use staff_identity_application::ports::{
    EffectiveRoleReader, OidcVerifier, StaffRepository, StaffSessionUnitOfWork, VerifiedOidcClaims,
};
use staff_identity_application::VerifyStaffSession;
use staff_identity_domain::{
    ExternalAccount, ExternalAccountLink, Staff, StaffIdentityError, StaffSession,
};
use staff_identity_infrastructure::ZitadelOidcVerifier;
use tower::ServiceExt;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const ACTOR_ID: Uuid = Uuid::from_u128(1);
pub const TARGET_ID: Uuid = Uuid::from_u128(2);
pub const SERVICE_ID: Uuid = Uuid::from_u128(3);
const USER_ID: Uuid = Uuid::from_u128(4);
pub const EXPIRES_AT: i64 = 4_102_444_800;
pub const COLLISION_SUBJECT: &str = "shared-zitadel-subject";
const TEST_KID: &str = "rsa-test-key";

/// A login server with a working operator, two working administrators and one who has set no password yet, none of whom
/// `ListUsers` leaves out.
pub async fn login_server() -> MockServer {
    let person = |id: &str, name: &str| {
        json!({"userId": id, "state": "USER_STATE_ACTIVE", "human": {"profile": {"displayName": name},
            "email": {"email": format!("{id}@example.invalid")}, "passwordChanged": "2026-12-01T00:00:00Z"}})
    };
    let mut invited = person("staff-invited", "합성 새 직원");
    invited["human"]["passwordChanged"] = Value::Null;
    let grant = |user: &str, project: &str, role: &str| {
        json!({"id": format!("{user}-{project}"), "user": {"id": user}, "project": {"id": project},
            "state": "STATE_ACTIVE", "roles": [{"key": role}]})
    };
    let server = MockServer::start().await;
    for (called, answer) in [
        (
            "/zitadel.user.v2.UserService/ListUsers",
            json!({"details": {"totalResult": "4"},
                "result": [person("staff-user", "합성 직원"), person("staff-admin", "합성 관리자"),
                    person("staff-manager", "합성 다른 관리자"), invited]}),
        ),
        (
            "/zitadel.authorization.v2.AuthorizationService/ListAuthorizations",
            json!({"pagination": {"totalResult": "8"}, "authorizations": [
                grant("staff-user", "3", "staff"), grant("staff-user", "5", "Operator"),
                grant("staff-admin", "3", "staff"), grant("staff-admin", "5", "Admin"),
                grant("staff-manager", "3", "staff"), grant("staff-manager", "5", "Admin"),
                grant("staff-invited", "3", "staff"), grant("staff-invited", "5", "Operator")]}),
        ),
        (
            "/zitadel.user.v2.UserService/ListAuthenticationMethodTypes",
            json!({}),
        ),
        (
            "/zitadel.user.v2.UserService/ListUserMetadata",
            json!({"metadata": [{"key": "staff_name", "value": "7KeA7J2AIOydtOumhA=="}]}),
        ),
    ] {
        Mock::given(method("POST"))
            .and(path(called))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&server)
            .await;
    }
    server
}

pub struct Harness {
    pub app: axum::Router,
    pub events: Arc<Mutex<Vec<&'static str>>>,
}

pub fn test_harness(database_ready: bool) -> Harness {
    test_harness_with_readiness(database_ready, true)
}

pub fn test_harness_with_readiness(database_ready: bool, issuer_ready: bool) -> Harness {
    harness(
        database_ready,
        issuer_ready,
        staff_accounts("http://identity.invalid"),
    )
}

pub const AUDIT_READER: &str = "synthetic-audit-reader-of-the-tests";

fn audit_reader() -> AuditReader {
    match AuditReader::new(AUDIT_READER.to_owned()) {
        Ok(reader) => reader,
        Err(error) => unreachable!("a synthetic audit reader: {error}"),
    }
}

/// Staff accounts over the Zitadel at `url`, and a record nobody answers for.
pub fn staff_accounts(url: &str) -> Arc<StaffAccounts> {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_millis(200))
        .connect_lazy("postgres://nobody@127.0.0.1:1/identity");
    match pool {
        Ok(pool) => staff_accounts_in(url, pool),
        Err(error) => unreachable!("a synthetic address: {error}"),
    }
}

/// Staff accounts over the Zitadel at `url`, with their record in `pool`.
pub fn staff_accounts_in(url: &str, pool: sqlx::PgPool) -> Arc<StaffAccounts> {
    let settings = json!({"token": "synthetic", "user": "1", "organization": "2", "access_project": "3",
        "access_role": "staff", "login_pages": "4"});
    let made = serde_json::from_value(settings)
        .map_err(Into::into)
        .and_then(|settings| {
            StaffAccounts::new(url, "https://identity.example.test", "5", settings, pool)
        });
    match made {
        Ok(accounts) => Arc::new(accounts),
        Err(error) => unreachable!("synthetic staff accounts: {error}"),
    }
}

pub fn harness(
    database_ready: bool,
    issuer_ready: bool,
    staff_accounts: Arc<StaffAccounts>,
) -> Harness {
    let events = Arc::new(Mutex::new(Vec::new()));
    let staff = Arc::new(FakeOidcVerifier {
        events: events.clone(),
    });
    let services = Arc::new(FakeServiceVerifier {
        events: events.clone(),
    });
    let ready = FakeReadinessProbe(database_ready, issuer_ready);
    composed(events, (staff, services), ready, staff_accounts)
}

/// The service with the verifiers of production, of what `issuer` signs.
pub fn real_verifier_harness(issuer: &str, staff_accounts: Arc<StaffAccounts>) -> Harness {
    let staff = Arc::new(ZitadelOidcVerifier::new(issuer, "identity-api"));
    let services = Arc::new(ZitadelMachineTokenVerifier::new(
        issuer,
        "identity-api",
        Arc::new(CollisionServiceReader),
    ));
    let ready = FakeReadinessProbe(true, true);
    composed(Arc::default(), (staff, services), ready, staff_accounts)
}

fn composed(
    events: Arc<Mutex<Vec<&'static str>>>,
    (staff, services): (Arc<dyn OidcVerifier>, Arc<dyn ServiceCredentialVerifier>),
    ready: FakeReadinessProbe,
    staff_accounts: Arc<StaffAccounts>,
) -> Harness {
    let session_uow = Arc::new(FakeSessionUnitOfWork {
        events: events.clone(),
    });
    let verify = Arc::new(VerifyStaffSession::new(
        Arc::new(FakeStaffRepository),
        session_uow.clone(),
        Arc::new(FakeRoleReader),
        staff,
    ));
    let revoke = Arc::new(staff_identity_application::RevokeStaffSession::new(
        session_uow,
    ));
    let assign = Arc::new(AssignStaffRole::new(Arc::new(FakeRoleGrantUnitOfWork {
        events: events.clone(),
    })));
    let authorize = Arc::new(AuthorizeServiceCall::new(Arc::new(FakeAuditSink {
        events: events.clone(),
    })));
    let link = Arc::new(LinkStaffExternalAccount::new(Arc::new(
        FakeExternalAccountLinkUnitOfWork {
            events: events.clone(),
        },
    )));
    let state = AppState::new(
        verify,
        revoke,
        StaffAdministration {
            assign_staff_role: assign,
            link_external_account: link,
            staff_accounts,
            audit_reader: audit_reader(),
        },
        EvaluateAccess::new(),
        services,
        authorize,
        Arc::new(ready),
    );
    Harness {
        app: router(Arc::new(state)),
        events,
    }
}

struct FakeOidcVerifier {
    events: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait]
impl OidcVerifier for FakeOidcVerifier {
    async fn verify_bearer(&self, token: &str) -> Result<VerifiedOidcClaims, StaffIdentityError> {
        record(&self.events, "staff.verify");
        let (kind, subject) = test_token_claims(token).ok_or_else(|| {
            StaffIdentityError::InvalidClaims("malformed test credential".to_owned())
        })?;
        if kind.as_deref() != Some("staff") {
            return Err(StaffIdentityError::InvalidClaims(
                "principal_kind must be staff".to_owned(),
            ));
        }
        match subject.as_str() {
            "invalid-secret" => Err(StaffIdentityError::InvalidClaims(
                "bad-signature".to_owned(),
            )),
            "expired-secret" => Err(StaffIdentityError::SessionExpired),
            "staff-infra" => Err(StaffIdentityError::Infrastructure(
                "database-detail".to_owned(),
            )),
            value => Ok(VerifiedOidcClaims {
                subject: value.to_owned(),
                jti: if value == "revoked-secret" {
                    "revoked"
                } else {
                    "active"
                }
                .to_owned(),
                issued_at: Utc::now() - Duration::minutes(1),
                expires_at: Utc
                    .timestamp_opt(EXPIRES_AT, 0)
                    .single()
                    .unwrap_or_else(Utc::now),
            }),
        }
    }
}

struct FakeStaffRepository;

#[async_trait]
impl StaffRepository for FakeStaffRepository {
    async fn find_by_zitadel_subject(
        &self,
        subject: &str,
    ) -> Result<Option<Staff>, StaffIdentityError> {
        let id = match subject {
            "staff-admin" | COLLISION_SUBJECT => ACTOR_ID,
            "staff-user" | "staff-manager" => USER_ID,
            _ => return Ok(None),
        };
        Ok(Some(Staff {
            id: StaffId::new(id),
            zitadel_subject: subject.to_owned(),
            email: "admin@example.test".to_owned(),
            display_name: "Admin".to_owned(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            version: 1,
        }))
    }

    async fn is_jti_revoked(&self, jti: &str) -> Result<bool, StaffIdentityError> {
        Ok(jti == "revoked")
    }
}

struct CollisionServiceReader;

#[async_trait]
impl ServicePrincipalReader for CollisionServiceReader {
    async fn read_by_zitadel_subject(
        &self,
        subject: &str,
    ) -> Result<Option<ValidatedServicePrincipal>, ServiceIdentityError> {
        Ok(
            (subject == COLLISION_SUBJECT).then(|| ValidatedServicePrincipal {
                principal_id: PrincipalId::new(SERVICE_ID),
                capabilities: Vec::new(),
            }),
        )
    }
}

struct FakeSessionUnitOfWork {
    events: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait]
impl StaffSessionUnitOfWork for FakeSessionUnitOfWork {
    async fn persist_verified_session(
        &self,
        _session: &StaffSession,
    ) -> Result<(), StaffIdentityError> {
        record(&self.events, "session.persist");
        Ok(())
    }

    async fn revoke_jti(
        &self,
        _jti: &str,
        _reason: &str,
        _revoked_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), StaffIdentityError> {
        record(&self.events, "session.revoke");
        Ok(())
    }
}

struct FakeRoleReader;

#[async_trait]
impl EffectiveRoleReader for FakeRoleReader {
    async fn read_effective_roles(
        &self,
        staff_id: StaffId,
    ) -> Result<Vec<RoleCode>, StaffIdentityError> {
        let names = if staff_id == StaffId::new(ACTOR_ID) {
            vec!["MASTER_ADMIN", "CATALOG_ADMIN"]
        } else {
            vec!["CATALOG_VIEWER"]
        };
        names
            .into_iter()
            .map(|name| {
                RoleCode::parse(name)
                    .map_err(|error| StaffIdentityError::Infrastructure(error.to_string()))
            })
            .collect()
    }
}

struct FakeRoleGrantUnitOfWork {
    events: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait]
impl RoleGrantUnitOfWork for FakeRoleGrantUnitOfWork {
    async fn assign_role(
        &self,
        staff_id: StaffId,
        role_code: &RoleCode,
        granted_by: StaffId,
    ) -> Result<RoleGrant, RoleGrantPersistenceError> {
        record(&self.events, "role.assign");
        match role_code.as_str() {
            "DUPLICATE" => Err(RoleGrantPersistenceError::DuplicateRole),
            "INFRA" => Err(RoleGrantPersistenceError::Infrastructure(
                "database-detail".to_owned(),
            )),
            _ => Ok(RoleGrant {
                staff_id,
                role_code: role_code.clone(),
                granted_at: Utc::now(),
                granted_by,
            }),
        }
    }
}

struct FakeServiceVerifier {
    events: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait]
impl ServiceCredentialVerifier for FakeServiceVerifier {
    async fn verify_credential(
        &self,
        token: &str,
    ) -> Result<ValidatedServicePrincipal, ServiceIdentityError> {
        record(&self.events, "service.verify");
        let (kind, subject) =
            test_token_claims(token).ok_or(ServiceIdentityError::InvalidCredential)?;
        if kind.as_deref() != Some("service") || !subject.starts_with("service-") {
            return Err(ServiceIdentityError::InvalidCredential);
        }
        if subject == "service-timeout" {
            return Err(ServiceIdentityError::Infrastructure(
                "zitadel-timeout-detail".to_owned(),
            ));
        }
        let capabilities = if subject == "service-allow" {
            vec![Permission::parse("catalog:read")
                .map_err(|error| ServiceIdentityError::Infrastructure(error.to_string()))?]
        } else {
            Vec::new()
        };
        Ok(ValidatedServicePrincipal {
            principal_id: PrincipalId::new(SERVICE_ID),
            capabilities,
        })
    }
}

struct FakeAuditSink {
    events: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait]
impl IdentityAuditSink for FakeAuditSink {
    async fn record_service_authorization(
        &self,
        _audit: &ServiceAuthorizationAudit,
    ) -> Result<(), ServiceIdentityError> {
        record(&self.events, "service.audit");
        Ok(())
    }
}

/// (database answers, issuer answers)
struct FakeReadinessProbe(bool, bool);

#[async_trait]
impl ReadinessProbe for FakeReadinessProbe {
    async fn database_ready(&self) -> bool {
        self.0
    }

    async fn issuer_ready(&self) -> bool {
        self.1
    }
}

pub struct TestResponse {
    pub status: StatusCode,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

pub async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    authorization: Option<String>,
    body: Option<Value>,
    headers: &[(&str, &str)],
) -> Result<TestResponse, Box<dyn Error>> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(value) = authorization {
        builder = builder.header(header::AUTHORIZATION, value);
    }
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request_body = if let Some(value) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&value)?)
    } else {
        Body::empty()
    };
    collect_response(app.clone().oneshot(builder.body(request_body)?).await?).await
}

pub async fn send_raw(
    app: &axum::Router,
    uri: &str,
    authorization: String,
    content_type: &str,
    body: &str,
) -> Result<TestResponse, Box<dyn Error>> {
    let request = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::AUTHORIZATION, authorization)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body.to_owned()))?;
    collect_response(app.clone().oneshot(request).await?).await
}

async fn collect_response(
    response: axum::response::Response,
) -> Result<TestResponse, Box<dyn Error>> {
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let body = to_bytes(response.into_body(), usize::MAX).await?.to_vec();
    Ok(TestResponse {
        status,
        content_type,
        body,
    })
}

pub fn bearer(principal_kind: Option<&str>, subject: &str) -> String {
    format!("Bearer {}", test_token(principal_kind, subject))
}

fn test_token(principal_kind: Option<&str>, subject: &str) -> String {
    let payload = json!({
        "principal_kind": principal_kind,
        "sub": subject,
    });
    format!(
        "e30.{}.test-signature",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap_or_default())
    )
}

fn test_token_claims(token: &str) -> Option<(Option<String>, String)> {
    let payload = token.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD.decode(payload).ok()?;
    let claims: Value = serde_json::from_slice(&decoded).ok()?;
    Some((
        claims["principal_kind"].as_str().map(str::to_owned),
        claims["sub"].as_str()?.to_owned(),
    ))
}

#[derive(Serialize)]
struct SignedTestClaims<'a> {
    sub: &'a str,
    jti: &'a str,
    iat: i64,
    exp: i64,
    iss: &'a str,
    aud: &'a str,
    principal_kind: &'a str,
}

pub fn signed_token(
    issuer: &str,
    audience: &str,
    principal_kind: &str,
    subject: &str,
) -> Result<String, jsonwebtoken::errors::Error> {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(TEST_KID.to_owned());
    let now = Utc::now().timestamp();
    encode(
        &header,
        &SignedTestClaims {
            sub: subject,
            jti: "integration-test-jti",
            iat: now,
            exp: now + 300,
            iss: issuer,
            aud: audience,
            principal_kind,
        },
        &identity_oidc_keys::test_support::rsa_key().encoding,
    )
}

pub fn replace_principal_kind_without_resigning(
    token: &str,
    principal_kind: &str,
) -> Result<String, Box<dyn Error>> {
    let mut segments = token.split('.');
    let header = segments.next().ok_or("header")?;
    let payload = segments.next().ok_or("payload")?;
    let signature = segments.next().ok_or("signature")?;
    let mut claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload)?)?;
    claims["principal_kind"] = Value::String(principal_kind.to_owned());
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
    Ok(format!("{header}.{payload}.{signature}"))
}

/// Has `server` be the issuer that signs [`signed_token`].
pub async fn publish_keys(server: &MockServer) {
    let discovery = json!({"jwks_uri": format!("{}/keys", server.uri())});
    for (at, answer) in [
        ("/.well-known/openid-configuration", discovery),
        ("/keys", test_jwks_json()),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(server)
            .await;
    }
}

fn test_jwks_json() -> Value {
    json!({
        "keys": [{
            "kty": "RSA",
            "use": "sig",
            "kid": TEST_KID,
            "alg": "RS256",
            "n": identity_oidc_keys::test_support::rsa_key().n,
            "e": identity_oidc_keys::test_support::rsa_key().e
        }]
    })
}

pub fn policy_body() -> Value {
    json!({
        "resource": "catalog",
        "action": "read",
        "resource_id": "parcel-1",
        "trace_id": "trace-1"
    })
}

pub fn assert_opaque_internal_error(
    response: &TestResponse,
    forbidden: &[&str],
) -> Result<(), Box<dyn Error>> {
    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    let body: Value = serde_json::from_slice(&response.body)?;
    assert_eq!(body["code"], "internal_error");
    assert!(Uuid::parse_str(body["correlation_id"].as_str().ok_or("correlation_id")?).is_ok());
    let text = String::from_utf8(response.body.clone())?;
    for value in forbidden {
        assert!(!text.contains(value), "opaque response leaked {value}");
    }
    Ok(())
}

fn record(events: &Arc<Mutex<Vec<&'static str>>>, event: &'static str) {
    if let Ok(mut guard) = events.lock() {
        guard.push(event);
    }
}

pub fn count_event(events: &Arc<Mutex<Vec<&'static str>>>, expected: &str) -> usize {
    event_snapshot(events)
        .into_iter()
        .filter(|event| *event == expected)
        .count()
}

pub fn event_snapshot(events: &Arc<Mutex<Vec<&'static str>>>) -> Vec<&'static str> {
    events.lock().map(|guard| guard.clone()).unwrap_or_default()
}

struct FakeExternalAccountLinkUnitOfWork {
    events: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait]
impl ExternalAccountLinkUnitOfWork for FakeExternalAccountLinkUnitOfWork {
    async fn link(
        &self,
        staff_id: StaffId,
        account: &ExternalAccount,
        valid_from: chrono::DateTime<Utc>,
        linked_by: StaffId,
    ) -> Result<ExternalAccountLink, ExternalAccountLinkPersistenceError> {
        record(&self.events, "account.link");
        if account.external_id() == "409" {
            return Err(ExternalAccountLinkPersistenceError::AlreadyLinked);
        }
        Ok(ExternalAccountLink {
            staff_id,
            account: account.clone(),
            valid_from,
            valid_to: None,
            linked_by,
        })
    }

    async fn unlink(
        &self,
        staff_id: StaffId,
        account: &ExternalAccount,
        unlinked_by: StaffId,
    ) -> Result<ExternalAccountLink, ExternalAccountLinkPersistenceError> {
        record(&self.events, "account.unlink");
        if account.external_id() == "404" {
            return Err(ExternalAccountLinkPersistenceError::NotLinked);
        }
        let now = Utc::now();
        Ok(ExternalAccountLink {
            staff_id,
            account: account.clone(),
            valid_from: now,
            valid_to: Some(now),
            linked_by: unlinked_by,
        })
    }
}
