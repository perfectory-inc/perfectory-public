//! HTTP composition and published-contract tests using explicit fake ports.

mod shared;

use std::error::Error;

use axum::http::{Method, StatusCode};
use identity_api::openapi_document;
use identity_contracts::{
    PolicyDecisionResponse, PrincipalId, ResourceAction, StaffExternalAccountResponse,
    StaffRoleResponse, VerifyStaffSessionResponse,
};
use serde_json::{json, Value};
use shared::{
    assert_opaque_internal_error, bearer, count_event, event_snapshot, harness, login_server,
    policy_body, publish_keys, real_verifier_harness, replace_principal_kind_without_resigning,
    send, send_raw, signed_token, staff_accounts, staff_accounts_in, test_harness,
    test_harness_with_readiness, ACTOR_ID, AUDIT_READER, COLLISION_SUBJECT, EXPIRES_AT, SERVICE_ID,
    TARGET_ID,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Executor, PgPool};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Whom an address lets in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum For {
    /// Anybody of the staff.
    Staff,
    /// Them, and a service that asks for itself.
    StaffAndServices,
    /// A working administrator.
    Administrators,
    /// Who gives the data roles.
    Masters,
    /// The audit chain, by its secret.
    AuditChain,
}

/// An address of the document that asks who calls, and a request it takes.
struct Operation {
    method: Method,
    uri: String,
    whose: For,
    body: Option<Value>,
}

/// Every address of the document but the two of the health checks. A new one says here whose it is.
fn operations() -> Result<Vec<Operation>, Box<dyn Error>> {
    let document = serde_json::to_value(openapi_document())?;
    let mut found = Vec::new();
    for (path, methods) in document["paths"].as_object().ok_or("paths")? {
        for (method, operation) in methods.as_object().ok_or("methods")? {
            if operation["security"].is_null() {
                assert!(["/healthz", "/readyz"].contains(&path.as_str()), "{path}");
                continue;
            }
            let (whose, body) = match (method.as_str(), path.trim_start_matches("/identity/v1/")) {
                ("post", "staff/sessions/verify" | "staff/sessions/revoke")
                | ("get", "staff-names" | "staff/password") => (For::Staff, None),
                ("post", "policy/decisions") => (For::StaffAndServices, Some(policy_body())),
                ("get", "staff-audit-events") => (For::AuditChain, None),
                ("post", "staff/{staff_id}/roles") => {
                    (For::Masters, Some(json!({"role_code": "CATALOG_ADMIN"})))
                }
                ("post", "staff/{staff_id}/external-accounts") => (
                    For::Masters,
                    Some(json!({"change": "link", "provider": "github", "external_id": "1"})),
                ),
                ("get", "staff-accounts") => (For::Administrators, None),
                ("post", "staff-accounts") => (
                    For::Administrators,
                    Some(
                        json!({"email": "new@example.invalid", "name": "합성", "roles": ["Operator"], "reason": "시험"}),
                    ),
                ),
                ("put", "staff-accounts/{user_id}/roles") => (
                    For::Administrators,
                    Some(json!({"roles": ["Admin"], "revision": "1", "reason": "시험"})),
                ),
                ("put", "staff-accounts/{user_id}/name") => (
                    For::Administrators,
                    Some(json!({"name": "합성", "reason": "시험"})),
                ),
                (
                    "post",
                    "staff-accounts/{user_id}/deactivate"
                    | "staff-accounts/{user_id}/password-link",
                ) => (For::Administrators, Some(json!({"reason": "시험"}))),
                _ => return Err(format!("{method} {path}: say here whose this is").into()),
            };
            let asks = match path.as_str() {
                "/identity/v1/staff-names" => "?ids=7",
                "/identity/v1/staff-audit-events" => "?since=2027-01-01T00:00:00Z",
                _ => "",
            };
            let named = path
                .replace("{staff_id}", &TARGET_ID.to_string())
                .replace("{user_id}", "staff-user");
            found.push(Operation {
                method: method.to_uppercase().parse()?,
                uri: format!("{named}{asks}"),
                whose,
                body,
            });
        }
    }
    Ok(found)
}

#[tokio::test]
async fn protected_routes_require_a_well_formed_bearer_header() -> Result<(), Box<dyn Error>> {
    let app = test_harness(true).app;
    for asked in operations()? {
        for authorization in [None, Some("Basic abc"), Some("Bearer"), Some("Bearer a b")] {
            let authorization = authorization.map(str::to_owned);
            let (method, body) = (asked.method.clone(), asked.body.clone());
            let response = send(&app, method, &asked.uri, authorization, body, &[]).await?;
            assert_eq!(response.status, StatusCode::UNAUTHORIZED, "{}", asked.uri);
        }
    }
    Ok(())
}

#[tokio::test]
async fn every_route_refuses_whoever_it_is_not_for() -> Result<(), Box<dyn Error>> {
    let zitadel = login_server().await;
    publish_keys(&zitadel).await;
    let issuer = zitadel.uri();
    let harness = real_verifier_harness(&issuer, staff_accounts(&issuer));
    let token = |audience, kind, subject| signed_token(&issuer, audience, kind, subject);
    let staff = |subject| token("identity-api", "staff", subject);
    // Each with what it is let into; one let into nothing of the staff's is unknown here, not forbidden.
    let callers = [
        (
            "a member",
            token("member-api", "staff", "staff-admin")?,
            vec![],
        ),
        (
            "one who says so",
            token("identity-api", "member", "staff-admin")?,
            vec![],
        ),
        ("a stranger", staff("stranger")?, vec![]),
        (
            "a service",
            token("identity-api", "service", COLLISION_SUBJECT)?,
            vec![For::StaffAndServices],
        ),
        (
            "the audit chain",
            AUDIT_READER.to_owned(),
            vec![For::AuditChain],
        ),
        (
            "staff",
            staff("staff-user")?,
            vec![For::Staff, For::StaffAndServices],
        ),
        (
            "an administrator who gives no data role",
            staff("staff-manager")?,
            vec![For::Staff, For::StaffAndServices, For::Administrators],
        ),
        (
            "a master who is no administrator",
            staff(COLLISION_SUBJECT)?,
            vec![For::Staff, For::StaffAndServices, For::Masters],
        ),
    ];
    let mut wrong = Vec::new();
    // Whoever is refused first, so that nothing they asked for is mistaken for what the others did.
    for let_in in [false, true] {
        for asked in operations()? {
            for (who, token, into) in &callers {
                if into.contains(&asked.whose) != let_in {
                    continue;
                }
                let (method, body) = (asked.method.clone(), asked.body.clone());
                let named = Some(format!("Bearer {token}"));
                let status = send(&harness.app, method, &asked.uri, named, body, &[])
                    .await?
                    .status;
                let known = into.contains(&For::Staff) && asked.whose != For::AuditChain;
                let right = match (let_in, known) {
                    // The record answers nobody here, which only one let in finds out.
                    (true, _) => ![401, 403].contains(&status.as_u16()),
                    (false, true) => status == StatusCode::FORBIDDEN,
                    (false, false) => status == StatusCode::UNAUTHORIZED,
                };
                if !right {
                    wrong.push(format!(
                        "{} {} answered {who} {status}",
                        asked.method, asked.uri
                    ));
                }
            }
        }
        if !let_in {
            for change in [
                "role.assign",
                "account.link",
                "account.unlink",
                "session.revoke",
            ] {
                assert_eq!(count_event(&harness.events, change), 0, "{change}");
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let calls = zitadel.received_requests().await.unwrap_or_default();
    let changed = |path: &str| path.contains("/zitadel.") && !path.contains("/List");
    assert!(calls.iter().all(|call| !changed(call.url.path())));
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with database creation privileges"]
async fn an_account_with_data_roles_is_opened_by_who_gives_them_and_one_at_a_time_across_copies(
) -> Result<(), Box<dyn Error>> {
    let server: PgConnectOptions =
        std::env::var("IDENTITY_ROLE_GRANT_TEST_DATABASE_URL")?.parse()?;
    let name = format!("identity_api_{}", Uuid::new_v4().simple());
    let admin = PgPool::connect_with(server.clone()).await?;
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await?;
    let checked = data_roles_and_copies(server.database(&name)).await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await?;
    checked
}

async fn data_roles_and_copies(record: PgConnectOptions) -> Result<(), Box<dyn Error>> {
    let zitadel = login_server().await;
    publish_keys(&zitadel).await;
    for (called, answer) in [
        ("SetUserMetadata", json!({})),
        ("CreateInviteCode", json!({"inviteCode": "synthetic"})),
        ("PasswordReset", json!({"verificationCode": "synthetic"})),
    ] {
        let slow = ResponseTemplate::new(200)
            .set_body_json(answer)
            .set_delay(std::time::Duration::from_millis(300));
        Mock::given(method("POST"))
            .and(path(format!("/zitadel.user.v2.UserService/{called}")))
            .respond_with(slow)
            .mount(&zitadel)
            .await;
    }
    let issuer = zitadel.uri();
    // Two copies of the service, each with its own connections, as many as the platform gives one.
    let mut copies = Vec::new();
    for _ in 0..2 {
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect_with(record.clone())
            .await?;
        copies.push((
            real_verifier_harness(&issuer, staff_accounts_in(&issuer, pool.clone())).app,
            pool,
        ));
    }
    let [(app, pool), (other, _)] = copies.as_slice() else {
        return Err("two copies".into());
    };
    sqlx::migrate!("../../migrations").run(pool).await?;
    for (subject, role) in [
        ("staff-admin", "MASTER_ADMIN"),
        ("staff-user", "CATALOG_ADMIN"),
        ("staff-invited", "CATALOG_ADMIN"),
    ] {
        sqlx::query(
            "WITH made AS (INSERT INTO identity.staff (id, zitadel_subject, email, display_name)
                           VALUES ($1, $2, $2 || '@example.invalid', $2) RETURNING id)
             INSERT INTO identity.staff_role (staff_id, role_code, granted_by) SELECT id, $3, id FROM made",
        )
        .bind(Uuid::now_v7())
        .bind(subject)
        .bind(role)
        .execute(pool)
        .await?;
    }

    let bearer = |subject| {
        signed_token(&issuer, "identity-api", "staff", subject)
            .map(|token| Some(format!("Bearer {token}")))
    };
    let link = "/identity/v1/staff-accounts/staff-user/password-link";
    let again = json!({"email": "staff-invited@example.invalid", "name": "지은 이름", "roles": ["Operator"],
        "reason": "시험"});
    let asks = [
        (link, json!({"reason": "시험"}), "link"),
        ("/identity/v1/staff-accounts", again, "invite_link"),
    ];
    for (uri, body, _) in &asks {
        let who = bearer("staff-manager")?;
        let refused = send(app, Method::POST, uri, who, Some(body.clone()), &[]).await?;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{uri}");
    }
    for (uri, body, named) in &asks {
        let who = bearer("staff-admin")?;
        let done = send(app, Method::POST, uri, who, Some(body.clone()), &[]).await?;
        let answer: Value = serde_json::from_slice(&done.body)?;
        assert_eq!(done.status, StatusCode::OK, "{uri}: {answer}");
        assert!(answer[*named].is_string(), "{uri}: {answer}");
    }

    // Asked of both copies at once, one change ends before the other begins.
    let who = bearer("staff-admin")?;
    let ask = |app| {
        let (who, body) = (who.clone(), Some(json!({"reason": "두 대"})));
        async move {
            let answer = send(app, Method::POST, link, who, body, &[]).await;
            answer
                .map(|answer| answer.status)
                .map_err(|error| error.to_string())
        }
    };
    let (one, two) = tokio::try_join!(ask(app), ask(other))?;
    assert_eq!((one, two), (StatusCode::OK, StatusCode::OK));
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT change_id, result FROM identity.audit_event WHERE reason = '두 대' ORDER BY occurred_at",
    )
    .fetch_all(pool)
    .await?;
    let results: Vec<&str> = rows.iter().map(|(_, result)| result.as_str()).collect();
    assert_eq!(
        results,
        ["requested", "succeeded", "requested", "succeeded"]
    );
    assert!(rows[0].0 == rows[1].0 && rows[2].0 == rows[3].0, "{rows:?}");
    Ok(())
}

#[tokio::test]
async fn verify_session_invokes_the_use_case_once_and_maps_the_full_response(
) -> Result<(), Box<dyn Error>> {
    let harness = test_harness(true);

    let response = send(
        &harness.app,
        Method::POST,
        "/identity/v1/staff/sessions/verify",
        Some(bearer(Some("staff"), "staff-admin")),
        None,
        &[],
    )
    .await?;

    assert_eq!(response.status, StatusCode::OK);
    let body: VerifyStaffSessionResponse = serde_json::from_slice(&response.body)?;
    assert_eq!(body.principal_id, PrincipalId::new(ACTOR_ID));
    assert_eq!(body.email, "admin@example.test");
    assert_eq!(body.display_name, "Admin");
    assert_eq!(body.roles, vec!["CATALOG_ADMIN", "MASTER_ADMIN"]);
    assert_eq!(body.expires_at.timestamp(), EXPIRES_AT);
    assert_eq!(count_event(&harness.events, "staff.verify"), 1);
    assert!(!String::from_utf8(response.body)?.contains("staff-admin"));
    Ok(())
}

#[tokio::test]
async fn revoke_route_verifies_the_current_session_before_recording_logout(
) -> Result<(), Box<dyn Error>> {
    let harness = test_harness(true);
    let response = send(
        &harness.app,
        Method::POST,
        "/identity/v1/staff/sessions/revoke",
        Some(bearer(Some("staff"), "staff-admin")),
        None,
        &[],
    )
    .await?;

    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert_eq!(
        event_snapshot(&harness.events),
        vec!["staff.verify", "session.persist", "session.revoke"]
    );
    Ok(())
}

#[tokio::test]
async fn credential_failures_are_unauthorized_and_never_echo_credentials(
) -> Result<(), Box<dyn Error>> {
    for token in ["invalid-secret", "expired-secret", "revoked-secret"] {
        let response = send(
            &test_harness(true).app,
            Method::POST,
            "/identity/v1/staff/sessions/verify",
            Some(bearer(Some("staff"), token)),
            None,
            &[],
        )
        .await?;
        assert_eq!(response.status, StatusCode::UNAUTHORIZED);
        assert!(!String::from_utf8(response.body)?.contains(token));
    }
    Ok(())
}

#[tokio::test]
async fn role_assignment_verifies_first_and_uses_only_trusted_actor_context(
) -> Result<(), Box<dyn Error>> {
    let harness = test_harness(true);
    let response = send(
        &harness.app,
        Method::POST,
        "/identity/v1/staff/00000000-0000-0000-0000-000000000002/roles",
        Some(bearer(Some("staff"), "staff-admin")),
        Some(json!({"role_code": "CATALOG_ADMIN"})),
        &[("x-actor-id", "00000000-0000-0000-0000-000000000099")],
    )
    .await?;

    assert_eq!(response.status, StatusCode::OK);
    let body: StaffRoleResponse = serde_json::from_slice(&response.body)?;
    assert_eq!(body.principal_id, PrincipalId::new(TARGET_ID));
    assert_eq!(body.granted_by, PrincipalId::new(ACTOR_ID));
    assert_eq!(
        event_snapshot(&harness.events),
        vec!["staff.verify", "session.persist", "role.assign"]
    );
    Ok(())
}

#[tokio::test]
async fn role_assignment_maps_denied_duplicate_and_infrastructure_failures(
) -> Result<(), Box<dyn Error>> {
    let denied = send(
        &test_harness(true).app,
        Method::POST,
        "/identity/v1/staff/00000000-0000-0000-0000-000000000002/roles",
        Some(bearer(Some("staff"), "staff-user")),
        Some(json!({"role_code": "CATALOG_ADMIN"})),
        &[],
    )
    .await?;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    let duplicate = send(
        &test_harness(true).app,
        Method::POST,
        "/identity/v1/staff/00000000-0000-0000-0000-000000000002/roles",
        Some(bearer(Some("staff"), "staff-admin")),
        Some(json!({"role_code": "DUPLICATE"})),
        &[],
    )
    .await?;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);

    let infrastructure = send(
        &test_harness(true).app,
        Method::POST,
        "/identity/v1/staff/00000000-0000-0000-0000-000000000002/roles",
        Some(bearer(Some("staff"), "staff-admin")),
        Some(json!({"role_code": "INFRA"})),
        &[],
    )
    .await?;
    assert_opaque_internal_error(&infrastructure, &["database-detail", "staff-admin"])?;
    Ok(())
}

#[tokio::test]
async fn policy_uses_server_owned_staff_or_service_path_and_returns_typed_decisions(
) -> Result<(), Box<dyn Error>> {
    let staff = test_harness(true);
    let staff_response = send(
        &staff.app,
        Method::POST,
        "/identity/v1/policy/decisions",
        Some(bearer(Some("staff"), "staff-admin")),
        Some(policy_body()),
        &[("x-principal-type", "service")],
    )
    .await?;
    assert_eq!(staff_response.status, StatusCode::OK);
    let staff_body: PolicyDecisionResponse = serde_json::from_slice(&staff_response.body)?;
    assert_eq!(staff_body.principal_id, PrincipalId::new(ACTOR_ID));
    assert_eq!(staff_body.decision, ResourceAction::Allow);
    assert_eq!(count_event(&staff.events, "service.verify"), 0);

    let service = test_harness(true);
    let service_response = send(
        &service.app,
        Method::POST,
        "/identity/v1/policy/decisions",
        Some(bearer(Some("service"), "service-deny")),
        Some(policy_body()),
        &[("x-principal-type", "staff")],
    )
    .await?;
    assert_eq!(service_response.status, StatusCode::OK);
    let service_body: PolicyDecisionResponse = serde_json::from_slice(&service_response.body)?;
    assert_eq!(service_body.principal_id, PrincipalId::new(SERVICE_ID));
    assert_eq!(service_body.decision, ResourceAction::Deny);
    assert_eq!(service_body.reason_code, "missing_service_capability");
    assert_eq!(
        event_snapshot(&service.events),
        vec!["service.verify", "service.audit"]
    );
    Ok(())
}

#[tokio::test]
async fn policy_fails_closed_on_staff_infrastructure_failure_without_service_fallback(
) -> Result<(), Box<dyn Error>> {
    let harness = test_harness(true);
    let response = send(
        &harness.app,
        Method::POST,
        "/identity/v1/policy/decisions",
        Some(bearer(Some("staff"), "staff-infra")),
        Some(policy_body()),
        &[],
    )
    .await?;

    assert_opaque_internal_error(&response, &["database-detail", "staff-infra"])?;
    assert_eq!(count_event(&harness.events, "service.verify"), 0);
    Ok(())
}

#[tokio::test]
async fn policy_rejects_missing_and_unknown_principal_kind_without_invoking_a_verifier(
) -> Result<(), Box<dyn Error>> {
    for kind in [None, Some("unknown")] {
        let harness = test_harness(true);
        let response = send(
            &harness.app,
            Method::POST,
            "/identity/v1/policy/decisions",
            Some(bearer(kind, "collision-subject")),
            Some(policy_body()),
            &[],
        )
        .await?;

        assert_eq!(response.status, StatusCode::UNAUTHORIZED);
        assert!(event_snapshot(&harness.events).is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn signed_kind_routing_keeps_a_colliding_subject_on_its_declared_principal_path(
) -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    publish_keys(&server).await;
    let harness = real_verifier_harness(&server.uri(), staff_accounts("http://identity.invalid"));

    let staff_token = signed_token(&server.uri(), "identity-api", "staff", COLLISION_SUBJECT)?;
    let staff_response = send(
        &harness.app,
        Method::POST,
        "/identity/v1/policy/decisions",
        Some(format!("Bearer {staff_token}")),
        Some(policy_body()),
        &[],
    )
    .await?;
    assert_eq!(staff_response.status, StatusCode::OK);
    let staff_body: PolicyDecisionResponse = serde_json::from_slice(&staff_response.body)?;
    assert_eq!(staff_body.principal_id, PrincipalId::new(ACTOR_ID));
    assert_eq!(staff_body.decision, ResourceAction::Allow);

    let service_token = signed_token(&server.uri(), "identity-api", "service", COLLISION_SUBJECT)?;
    let service_response = send(
        &harness.app,
        Method::POST,
        "/identity/v1/policy/decisions",
        Some(format!("Bearer {service_token}")),
        Some(policy_body()),
        &[],
    )
    .await?;
    assert_eq!(service_response.status, StatusCode::OK);
    let service_body: PolicyDecisionResponse = serde_json::from_slice(&service_response.body)?;
    assert_eq!(service_body.principal_id, PrincipalId::new(SERVICE_ID));
    assert_eq!(service_body.decision, ResourceAction::Deny);

    let tampered = replace_principal_kind_without_resigning(&staff_token, "service")?;
    let tampered_response = send(
        &harness.app,
        Method::POST,
        "/identity/v1/policy/decisions",
        Some(format!("Bearer {tampered}")),
        Some(policy_body()),
        &[],
    )
    .await?;
    assert_eq!(tampered_response.status, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test]
async fn selected_verifier_infrastructure_and_timeout_failures_are_opaque_500s(
) -> Result<(), Box<dyn Error>> {
    for (kind, subject, expected_event, forbidden) in [
        ("staff", "staff-infra", "staff.verify", "database-detail"),
        (
            "service",
            "service-timeout",
            "service.verify",
            "zitadel-timeout-detail",
        ),
    ] {
        let harness = test_harness(true);
        let response = send(
            &harness.app,
            Method::POST,
            "/identity/v1/policy/decisions",
            Some(bearer(Some(kind), subject)),
            Some(policy_body()),
            &[],
        )
        .await?;

        assert_opaque_internal_error(&response, &[forbidden, subject])?;
        assert_eq!(event_snapshot(&harness.events), vec![expected_event]);
    }
    Ok(())
}

#[tokio::test]
async fn body_credentials_are_ignored_without_authorization_header() -> Result<(), Box<dyn Error>> {
    let response = send(
        &test_harness(true).app,
        Method::POST,
        "/identity/v1/staff/sessions/verify",
        None,
        Some(json!({"token": "body-secret"})),
        &[],
    )
    .await?;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    assert!(!String::from_utf8(response.body)?.contains("body-secret"));
    Ok(())
}

#[tokio::test]
async fn malformed_and_wrong_content_type_json_use_the_documented_error_envelope(
) -> Result<(), Box<dyn Error>> {
    for (uri, content_type, body) in [
        (
            "/identity/v1/policy/decisions",
            "application/json",
            "{not-json",
        ),
        (
            "/identity/v1/staff/00000000-0000-0000-0000-000000000002/roles",
            "text/plain",
            r#"{"role_code":"CATALOG_ADMIN"}"#,
        ),
    ] {
        let response = send_raw(
            &test_harness(true).app,
            uri,
            bearer(Some("staff"), "staff-admin"),
            content_type,
            body,
        )
        .await?;

        assert_eq!(response.status, StatusCode::BAD_REQUEST);
        assert_eq!(response.content_type.as_deref(), Some("application/json"));
        let envelope: Value = serde_json::from_slice(&response.body)?;
        assert_eq!(envelope["code"], "invalid_request");
        assert!(envelope["correlation_id"].is_null());
    }
    Ok(())
}

#[tokio::test]
async fn liveness_and_readiness_report_only_safe_wiring_state() -> Result<(), Box<dyn Error>> {
    let live = send(
        &test_harness(true).app,
        Method::GET,
        "/healthz",
        None,
        None,
        &[],
    )
    .await?;
    assert_eq!(live.status, StatusCode::OK);

    let ready = send(
        &test_harness(true).app,
        Method::GET,
        "/readyz",
        None,
        None,
        &[],
    )
    .await?;
    assert_eq!(ready.status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&ready.body)?["status"],
        "ready"
    );
    let ready_body: Value = serde_json::from_slice(&ready.body)?;
    assert_eq!(ready_body["verifier_configuration"], "valid");
    assert!(ready_body["verifier_wiring"].is_null());

    let unavailable = send(
        &test_harness(false).app,
        Method::GET,
        "/readyz",
        None,
        None,
        &[],
    )
    .await?;
    assert_eq!(unavailable.status, StatusCode::SERVICE_UNAVAILABLE);
    let text = String::from_utf8(unavailable.body)?;
    assert!(!text.contains("DATABASE_URL"));
    assert!(!text.contains("secret"));

    // An issuer this process cannot reach fails every token check — the state a recreated
    // identity-api with a stale loopback sidecar was in (2026-09-30). It is reported, not hidden,
    // but it does not make the process unready: an issuer outage must not cascade.
    let issuer_down = send(
        &test_harness_with_readiness(true, false).app,
        Method::GET,
        "/readyz",
        None,
        None,
        &[],
    )
    .await?;
    assert_eq!(issuer_down.status, StatusCode::OK);
    let issuer_body: Value = serde_json::from_slice(&issuer_down.body)?;
    assert_eq!(issuer_body["status"], "degraded");
    assert_eq!(issuer_body["issuer"], "unreachable");
    assert_eq!(issuer_body["database"], "ok");

    Ok(())
}

#[tokio::test]
async fn router_exposes_exact_routes_and_no_http_bootstrap_route() -> Result<(), Box<dyn Error>> {
    for uri in [
        "/bootstrap",
        "/identity/v1/bootstrap",
        "/health",
        "/ready",
        "/health/live",
        "/health/ready",
    ] {
        let response = send(&test_harness(true).app, Method::POST, uri, None, None, &[]).await?;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
    }
    Ok(())
}

#[test]
fn openapi_declares_header_bearer_security_without_credential_request_fields(
) -> Result<(), Box<dyn Error>> {
    let document = serde_json::to_value(openapi_document())?;
    let paths = document["paths"].as_object().ok_or("paths")?;
    assert_eq!(
        paths.keys().cloned().collect::<Vec<_>>(),
        vec![
            "/healthz",
            "/identity/v1/policy/decisions",
            "/identity/v1/staff-accounts",
            "/identity/v1/staff-accounts/{user_id}/deactivate",
            "/identity/v1/staff-accounts/{user_id}/name",
            "/identity/v1/staff-accounts/{user_id}/password-link",
            "/identity/v1/staff-accounts/{user_id}/roles",
            "/identity/v1/staff-audit-events",
            "/identity/v1/staff-names",
            "/identity/v1/staff/password",
            "/identity/v1/staff/sessions/revoke",
            "/identity/v1/staff/sessions/verify",
            "/identity/v1/staff/{staff_id}/external-accounts",
            "/identity/v1/staff/{staff_id}/roles",
            "/readyz",
        ]
    );
    assert!(document["components"]["securitySchemes"]["bearerAuth"].is_object());
    let schemas = &document["components"]["schemas"];
    let schemas_text = serde_json::to_string(schemas)?;
    for forbidden in ["bearer_token", "id_token", "access_token", "token"] {
        assert!(
            !schemas_text.contains(forbidden),
            "{forbidden} leaked into schemas"
        );
    }
    assert!(
        document["paths"]["/identity/v1/staff/sessions/verify"]["post"]["requestBody"].is_null()
    );
    assert!(document["paths"]["/identity/v1/bootstrap"].is_null());
    for path in [
        "/identity/v1/policy/decisions",
        "/identity/v1/staff/{staff_id}/roles",
    ] {
        assert!(document["paths"][path]["post"]["responses"]["400"].is_object());
    }
    Ok(())
}

#[tokio::test]
async fn only_a_working_administrator_reads_or_changes_staff_accounts() -> Result<(), Box<dyn Error>>
{
    let zitadel = login_server().await;
    let app = harness(true, true, staff_accounts(&zitadel.uri())).app;
    let ask = |who: &'static str, body: Option<Value>| {
        let method = if body.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        send(
            &app,
            method,
            "/identity/v1/staff-accounts",
            Some(bearer(Some("staff"), who)),
            body,
            &[],
        )
    };
    let listed = ask("staff-user", None).await?;
    assert_eq!(listed.status, StatusCode::FORBIDDEN);
    // An administrator gets as far as the record, which does not answer: nothing is changed without it.
    let listed = ask("staff-admin", None).await?;
    assert_eq!(listed.status, StatusCode::SERVICE_UNAVAILABLE);
    let invited = ask(
        "staff-admin",
        Some(json!({"email": "new@example.invalid", "name": "합성", "roles": ["Operator"], "reason": "시험"})),
    )
    .await?;
    assert_eq!(invited.status, StatusCode::SERVICE_UNAVAILABLE);
    let calls = zitadel.received_requests().await.unwrap_or_default();
    assert!(calls.iter().all(|call| call.url.path().contains("/List")));
    Ok(())
}

#[tokio::test]
async fn the_record_of_rights_is_for_the_audit_chain_alone() -> Result<(), Box<dyn Error>> {
    let app = test_harness(true).app;
    let record = "/identity/v1/staff-audit-events";
    for (uri, authorization, status) in [
        (
            format!("{record}?since=2027-01-01T00:00:00Z"),
            bearer(Some("staff"), "staff-user"),
            StatusCode::UNAUTHORIZED,
        ),
        (
            record.to_owned(),
            format!("Bearer {AUDIT_READER}"),
            StatusCode::BAD_REQUEST,
        ),
        // It is let in, and the record does not answer here.
        (
            format!("{record}?since=2027-01-01T00:00:00Z"),
            format!("Bearer {AUDIT_READER}"),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    ] {
        let answer = send(&app, Method::GET, &uri, Some(authorization), None, &[]).await?;
        assert_eq!(answer.status, status, "{uri}");
    }
    Ok(())
}

#[tokio::test]
async fn staff_names_are_for_anybody_of_the_staff() -> Result<(), Box<dyn Error>> {
    let zitadel = login_server().await;
    let app = harness(true, true, staff_accounts(&zitadel.uri())).app;
    for (ids, status) in [
        ("12,34", StatusCode::OK),
        ("12,name", StatusCode::BAD_REQUEST),
        ("", StatusCode::BAD_REQUEST),
    ] {
        let answer = send(
            &app,
            Method::GET,
            &format!("/identity/v1/staff-names?ids={ids}"),
            Some(bearer(Some("staff"), "staff-user")),
            None,
            &[],
        )
        .await?;
        assert_eq!(answer.status, status, "{ids}");
        if status == StatusCode::OK {
            // The name an administrator gave, not the profile's.
            assert_eq!(
                serde_json::from_slice::<Value>(&answer.body)?["items"][0]["name"],
                "지은 이름"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_staff_member_is_told_when_their_own_password_was_set() -> Result<(), Box<dyn Error>> {
    let zitadel = login_server().await;
    let app = harness(true, true, staff_accounts(&zitadel.uri())).app;
    let answer = send(
        &app,
        Method::GET,
        "/identity/v1/staff/password",
        Some(bearer(Some("staff"), "staff-user")),
        None,
        &[],
    )
    .await?;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&answer.body)?,
        json!({"changed_at": "2026-12-01T00:00:00Z"})
    );
    Ok(())
}

#[tokio::test]
async fn an_external_account_is_linked_and_unlinked_only_by_master_admin(
) -> Result<(), Box<dyn Error>> {
    let uri = "/identity/v1/staff/00000000-0000-0000-0000-000000000002/external-accounts";
    let harness = test_harness(true);
    let linked = send(
        &harness.app,
        Method::POST,
        uri,
        Some(bearer(Some("staff"), "staff-admin")),
        Some(json!({"change": "link", "provider": "github", "external_id": "583231"})),
        &[],
    )
    .await?;
    assert_eq!(linked.status, StatusCode::OK);
    let body: StaffExternalAccountResponse = serde_json::from_slice(&linked.body)?;
    assert_eq!(body.principal_id, PrincipalId::new(TARGET_ID));
    assert_eq!(body.linked_by, PrincipalId::new(ACTOR_ID));
    assert_eq!(
        (
            body.provider.as_str(),
            body.external_id.as_str(),
            body.valid_to
        ),
        ("github", "583231", None)
    );
    assert_eq!(
        event_snapshot(&harness.events),
        vec!["staff.verify", "session.persist", "account.link"]
    );

    let unlinked = send(
        &harness.app,
        Method::POST,
        uri,
        Some(bearer(Some("staff"), "staff-admin")),
        Some(json!({"change": "unlink", "provider": "unix", "external_id": "1000@ai-server"})),
        &[],
    )
    .await?;
    assert_eq!(unlinked.status, StatusCode::OK);
    let body: StaffExternalAccountResponse = serde_json::from_slice(&unlinked.body)?;
    assert!(body.valid_to.is_some());

    for (authorization, request, status) in [
        (
            "staff-user",
            json!({"change": "link", "provider": "github", "external_id": "1"}),
            StatusCode::FORBIDDEN,
        ),
        (
            "staff-admin",
            json!({"change": "link", "provider": "github", "external_id": "octocat"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            "staff-admin",
            json!({"change": "link", "provider": "github", "external_id": "1",
                   "valid_from": "2999-01-01T00:00:00Z"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            "staff-admin",
            json!({"change": "link", "provider": "github", "external_id": "409"}),
            StatusCode::CONFLICT,
        ),
        (
            "staff-admin",
            json!({"change": "unlink", "provider": "github", "external_id": "404"}),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let response = send(
            &test_harness(true).app,
            Method::POST,
            uri,
            Some(bearer(Some("staff"), authorization)),
            Some(request.clone()),
            &[],
        )
        .await?;
        assert_eq!(response.status, status, "{request}");
    }
    Ok(())
}
