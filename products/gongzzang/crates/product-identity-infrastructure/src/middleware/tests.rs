#![allow(clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use axum::{Extension, Router};
use tower::ServiceExt;

use super::*;
use crate::jti_denylist::{JtiDenylist, JtiError};

/// The member service, by token: who signed up.
#[derive(Clone, Default)]
struct FakeMembers {
    members: Arc<Mutex<HashMap<String, Result<MemberId, NoMember>>>>,
}

impl FakeMembers {
    fn insert(&self, token: &str) -> MemberId {
        let id = MemberId::new(uuid::Uuid::from_u128(u128::from(token.len() as u64) + 1));
        self.members
            .lock()
            .expect("lock")
            .insert(token.to_owned(), Ok(id));
        id
    }
}

#[async_trait]
impl MemberDirectory for FakeMembers {
    async fn member_id(&self, token: &str) -> Result<Result<MemberId, NoMember>, String> {
        let known = self.members.lock().expect("lock").get(token).copied();
        Ok(known.unwrap_or(Err(NoMember::NotJoined)))
    }
}

#[derive(Clone, Copy)]
enum DenyMode {
    Allowed,
    Denied,
    Error,
}

struct FakeDenylist {
    mode: DenyMode,
}

#[async_trait]
impl JtiDenylist for FakeDenylist {
    async fn is_denied(&self, _jti: &str) -> Result<bool, JtiError> {
        match self.mode {
            DenyMode::Allowed => Ok(false),
            DenyMode::Denied => Ok(true),
            DenyMode::Error => Err(JtiError::Store("unavailable".to_owned())),
        }
    }

    async fn deny(&self, _jti: &str, _ttl_sec: u64) -> Result<(), JtiError> {
        Ok(())
    }
}

fn state(members: FakeMembers) -> AuthState {
    AuthState {
        verifier: Arc::new(Verifier::Dev),
        members: Arc::new(members),
        jti_denylist: None,
        fail_closed_on_denylist_error: true,
    }
}

fn state_with_denylist(members: FakeMembers, mode: DenyMode, fail_closed: bool) -> AuthState {
    AuthState {
        verifier: Arc::new(Verifier::Dev),
        members: Arc::new(members),
        jti_denylist: Some(Arc::new(FakeDenylist { mode })),
        fail_closed_on_denylist_error: fail_closed,
    }
}

async fn current_member(Extension(auth): Extension<AuthenticatedUser>) -> String {
    format!("{} {}", auth.claims.sub, auth.member_id)
}

async fn call_app(state: AuthState, authorization: Option<&str>) -> (StatusCode, String) {
    let app = Router::new()
        .route("/", get(current_member))
        .route_layer(from_fn_with_state(state, auth_layer));
    let mut request = Request::builder().uri("/");
    if let Some(value) = authorization {
        request = request.header(AUTHORIZATION, value);
    }
    let response = app
        .oneshot(request.body(Body::empty()).expect("request body"))
        .await
        .expect("response");
    let status = response.status();
    let body = to_bytes(response.into_body(), 4096)
        .await
        .expect("response body");
    (
        status,
        String::from_utf8(body.to_vec()).expect("response body utf8"),
    )
}

#[tokio::test]
async fn auth_layer_rejects_missing_authorization_header() {
    let (status, body) = call_app(state(FakeMembers::default()), None).await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body.contains("AUTH_MISSING_TOKEN"));
}

#[tokio::test]
async fn auth_layer_rejects_invalid_authorization_format() {
    let (status, body) = call_app(state(FakeMembers::default()), Some("Basic abc")).await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body.contains("AUTH_INVALID_FORMAT"));
}

#[tokio::test]
async fn auth_layer_injects_an_existing_member() {
    let members = FakeMembers::default();
    let id = members.insert("DEV.existing-sub");

    let (status, body) = call_app(state(members.clone()), Some("Bearer DEV.existing-sub")).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, format!("existing-sub {id}"));
}

#[tokio::test]
async fn auth_layer_sends_one_who_is_no_member_to_sign_up() {
    let members = FakeMembers::default();

    let (status, body) = call_app(state(members.clone()), Some("Bearer DEV.new-sub")).await;

    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body.contains("AUTH_NOT_A_MEMBER"));
    assert!(
        members.members.lock().expect("lock").is_empty(),
        "no sign-up on the way"
    );
}

#[tokio::test]
async fn auth_layer_tells_a_suspended_member_and_one_who_left_apart() {
    for (none, code) in [
        (NoMember::Suspended, "AUTH_SUSPENDED"),
        (NoMember::Left, "AUTH_LEFT"),
    ] {
        let members = FakeMembers::default();
        members
            .members
            .lock()
            .expect("lock")
            .insert("DEV.stopped-sub".to_owned(), Err(none));

        let (status, body) = call_app(state(members), Some("Bearer DEV.stopped-sub")).await;

        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(body.contains(code), "{body}");
    }
}

#[tokio::test]
async fn auth_layer_rejects_denied_jti() {
    let members = FakeMembers::default();
    members.insert("DEV.denied-sub");

    let (status, body) = call_app(
        state_with_denylist(members, DenyMode::Denied, true),
        Some("Bearer DEV.denied-sub"),
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body.contains("AUTH_TOKEN_EXPIRED"));
}

#[tokio::test]
async fn auth_layer_fail_closed_rejects_denylist_errors() {
    let members = FakeMembers::default();
    members.insert("DEV.closed-sub");

    let (status, body) = call_app(
        state_with_denylist(members, DenyMode::Error, true),
        Some("Bearer DEV.closed-sub"),
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body.contains("AUTH_TOKEN_EXPIRED"));
}

#[tokio::test]
async fn auth_layer_fail_open_allows_denylist_errors_in_dev() {
    let members = FakeMembers::default();
    let id = members.insert("DEV.open-sub");

    let (status, body) = call_app(
        state_with_denylist(members, DenyMode::Error, false),
        Some("Bearer DEV.open-sub"),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, format!("open-sub {id}"));
}

#[tokio::test]
async fn denylist_allowed_path_continues_to_handler() {
    let members = FakeMembers::default();
    members.insert("DEV.allowed-sub");

    let (status, _) = call_app(
        state_with_denylist(members, DenyMode::Allowed, true),
        Some("Bearer DEV.allowed-sub"),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn dev_members_give_one_sub_one_id() {
    let first = DevMembers.member_id("DEV.a").await.expect("id");
    assert_eq!(first, DevMembers.member_id("DEV.a").await.expect("id"));
    assert_ne!(first, DevMembers.member_id("DEV.b").await.expect("id"));
}

#[test]
fn roles_are_the_project_role_keys_of_the_token() {
    let claims: Claims = serde_json::from_value(serde_json::json!({
        "sub": "s", "jti": "j", "exp": 1, "iss": "i", "aud": "a",
        "urn:zitadel:iam:org:project:roles": { "Operator": { "1": "d" }, "SomeoneElses": { "1": "d" } }
    }))
    .expect("claims");
    assert_eq!(
        claims.roles,
        vec![shared_kernel::member::UserRole::Operator]
    );
    let none: Claims = serde_json::from_value(serde_json::json!({
        "sub": "s", "jti": "j", "exp": 1, "iss": "i", "aud": "a"
    }))
    .expect("claims");
    assert!(none.roles.is_empty());
}
