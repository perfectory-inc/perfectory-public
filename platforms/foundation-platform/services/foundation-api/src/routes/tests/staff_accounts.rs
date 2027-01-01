//! Staff accounts over a login server made up here, and a record that does not answer.

use serde_json::{json, Value};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::staff_accounts::StaffAccounts;

/// A login server with one working operator and one working administrator, neither of whom `ListUsers` leaves out.
async fn login_server() -> MockServer {
    let person = |id: &str, name: &str| {
        json!({"userId": id, "state": "USER_STATE_ACTIVE", "human": {"profile": {"displayName": name},
            "email": {"email": format!("{id}@example.invalid")}, "passwordChanged": "2026-12-01T00:00:00Z"}})
    };
    let grant = |user: &str, project: &str, role: &str| {
        json!({"id": format!("{user}-{project}"), "user": {"id": user}, "project": {"id": project},
            "state": "STATE_ACTIVE", "roles": [{"key": role}]})
    };
    let server = MockServer::start().await;
    for (called, answer) in [
        (
            "/zitadel.user.v2.UserService/ListUsers",
            json!({"details": {"totalResult": "2"},
                "result": [person("11", "합성 직원"), person("12", "합성 관리자")]}),
        ),
        (
            "/zitadel.authorization.v2.AuthorizationService/ListAuthorizations",
            json!({"pagination": {"totalResult": "4"}, "authorizations": [
                grant("11", "3", "staff"), grant("11", "5", "Operator"),
                grant("12", "3", "staff"), grant("12", "5", "Admin")]}),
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

/// Asks as `token`, with `body` when it is a change.
async fn ask(
    login: &MockServer,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> anyhow::Result<(StatusCode, Value)> {
    let mut state = AppState::for_test()?;
    state.staff_accounts = Arc::new(StaffAccounts::for_test(&login.uri())?);
    let method = if body.is_some() {
        Method::POST
    } else {
        Method::GET
    };
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", uuid::Uuid::now_v7().to_string())
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))?;
    let response = app(&state)?.oneshot(request).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((status, serde_json::from_slice(&body)?))
}

#[tokio::test]
async fn only_a_working_administrator_reads_or_changes_staff_accounts() -> anyhow::Result<()> {
    let login = login_server().await;
    let accounts = "/identity/v1/staff-accounts";
    let (status, refusal) = ask(&login, accounts, "12:Operator", None).await?;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(refusal["code"], "role_missing");
    // The token still says so, and the login server no longer does.
    let (status, refusal) = ask(&login, accounts, "11:Admin", None).await?;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(refusal["code"], "forbidden");
    let (status, everybody) = ask(&login, accounts, "12:Admin", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(everybody["items"][0]["last_admin"], false);
    assert_eq!(everybody["items"][1]["last_admin"], true);
    // The record does not answer: nothing is changed without it.
    let invitation = json!({"email": "new@example.invalid", "name": "합성", "roles": ["Operator"], "reason": "시험"});
    let (status, refusal) = ask(&login, accounts, "12:Admin", Some(invitation)).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refusal["code"], "unavailable");
    let calls = login.received_requests().await.unwrap_or_default();
    assert!(calls.iter().all(|call| call.url.path().contains("/List")));
    Ok(())
}

#[tokio::test]
async fn staff_names_are_for_anybody_of_the_staff() -> anyhow::Result<()> {
    let login = login_server().await;
    for (ids, expected) in [
        ("12,34", StatusCode::OK),
        ("12,name", StatusCode::BAD_REQUEST),
        ("", StatusCode::BAD_REQUEST),
    ] {
        let uri = format!("/identity/v1/staff-names?ids={ids}");
        let (status, names) = ask(&login, &uri, "11:BrokerVerifier", None).await?;
        assert_eq!(status, expected, "{ids}");
        if status == StatusCode::OK {
            // The name an administrator gave, not the profile's.
            assert_eq!(names["items"][0]["name"], "지은 이름");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_staff_member_is_told_when_their_own_password_was_set() -> anyhow::Result<()> {
    let login = login_server().await;
    let (status, password) =
        ask(&login, "/identity/v1/staff/password", "11:Operator", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(password, json!({"changed_at": "2026-12-01T00:00:00Z"}));
    Ok(())
}
