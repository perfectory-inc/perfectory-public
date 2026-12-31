//! The whole router by address, on the migrated store with a stand-in token issuer: no route answers a caller who names
//! no one but the few the public reads, a route of our own services' takes the one service alone, a member
//! suspended or a staff member without the role is refused at the next request, and one who left comes back alone.

mod shared;

use std::{collections::BTreeSet, sync::Arc};

use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use foundation_disposable_database::{
    issuer::{issuer, role_token, token},
    login, run_in_production_database, TestResult,
};
use foundation_member_api::{
    identity::{IdentityError, IdentityVerifier, Started, VerifiedPerson},
    openapi_document, router,
};
use serde_json::{json, Value};
use shared::{
    service::{
        ask, member, parts, person, unverified, verified, NoLogins, GONGZZANG_ROLE,
        GONGZZANG_SECRET, ITSELF, LISTING_ROLE, MEMBERS, STAFF,
    },
    MemoryLedger,
};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::MockServer;

/// What answers a caller who names no one, and why. Every other route of the router refuses them.
const PUBLIC: [(&str, &str); 7] = [
    ("/healthz", "the load balancer's and the deployment's check"),
    (
        "/v1/terms/actions/{action}",
        "the terms a sign-up shows before there is a member",
    ),
    (
        "/v1/deal-notice",
        "the fee and the brokerage, read before anyone asks for help buying",
    ),
    ("/v1/terms", "the terms in force, published by law"),
    (
        "/v1/terms/versions",
        "the terms' earlier versions, published by law",
    ),
    (
        "/v1/terms/versions/{terms_id}",
        "one of the terms' versions, published by law",
    ),
    (
        "/v1/organizations/{organization_id}/notice",
        "what an advertisement says of its brokerage by law",
    ),
];

/// The paths `router` serves, read from the router itself: a route added is in here with no list to keep.
fn paths(router: &Router) -> BTreeSet<String> {
    let printed = format!("{router:?}");
    // `Node { paths: {RouteId(0): "/healthz", …} } }, fallback_router: …`, the last being axum's own answer to the rest.
    printed
        .split("fallback_router")
        .next()
        .unwrap_or_default()
        .split("RouteId(")
        .filter_map(|entry| entry.split_once("): \"/"))
        .filter(|(id, _)| id.bytes().all(|byte| byte.is_ascii_digit()))
        .filter_map(|(_, rest)| rest.split_once('"'))
        .map(|(path, _)| format!("/{path}"))
        .collect()
}

/// A value `schema` (of `document`) takes: what a caller who read the document would send.
fn sample(document: &Value, schema: &Value) -> Value {
    if let Some(at) = schema["$ref"].as_str() {
        return document
            .pointer(at.trim_start_matches('#'))
            .map_or(Value::Null, |schema| sample(document, schema));
    }
    if let Some(value) = schema["enum"].get(0) {
        return value.clone();
    }
    let kind = schema["type"]
        .as_str()
        .or_else(|| schema["type"][0].as_str());
    match kind {
        Some("object") => schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|name| {
                let value = sample(document, &schema["properties"][name]);
                (name.to_owned(), value)
            })
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Some("array") => json!([]),
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(true),
        _ if schema["format"] == "uuid" => json!(Uuid::nil()),
        _ => json!("x"),
    }
}

/// `method` of `path` as `document` describes it, sent with no token.
fn unsigned(document: &Value, method: &Method, path: &str) -> TestResult<Request<Body>> {
    let operation = &document["paths"][path][method.as_str().to_lowercase()];
    let uri: String = path
        .split('/')
        .map(|part| match part.strip_prefix('{') {
            Some(name) if !name.contains("_id") => "x".to_owned(),
            Some(_) => Uuid::nil().to_string(),
            None => part.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("/");
    let query: Vec<String> = operation["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|parameter| parameter["in"] == "query" && parameter["required"] == true)
        .map(|parameter| {
            let value = sample(document, &parameter["schema"]);
            let value = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            format!("{}={value}", parameter["name"].as_str().unwrap_or_default())
        })
        .collect();
    let request = Request::builder()
        .method(method)
        .uri(format!("{uri}?{}", query.join("&")));
    let content = operation["requestBody"]["content"]
        .as_object()
        .and_then(|content| content.iter().next());
    Ok(match content {
        Some((media_type, body)) => request
            .header(header::CONTENT_TYPE, media_type)
            .body(Body::from(sample(document, &body["schema"]).to_string()))?,
        None => request.body(Body::empty())?,
    })
}

#[tokio::test]
async fn every_route_but_the_few_public_ones_refuses_a_caller_who_names_no_one() -> TestResult {
    let issuer = issuer().await;
    // No request here reads the store: one that would is a caller let in, and fails.
    let pool = PgPool::connect_lazy("postgres://nobody@127.0.0.1:1/none")?;
    let (state, identities) = parts(pool, &issuer.uri(), &issuer.uri())?;
    let app = router(&state, identities)?;
    let document = openapi_document()?;
    let served = paths(&app);
    let described: BTreeSet<String> = document["paths"]
        .as_object()
        .ok_or("no paths")?
        .keys()
        .cloned()
        .chain(["/healthz".to_owned()])
        .collect();
    let beyond: Vec<&String> = described.difference(&served).collect();
    assert!(beyond.is_empty(), "described and not served: {beyond:?}");

    let open: BTreeSet<&str> = PUBLIC.iter().map(|(path, _)| *path).collect();
    let mut wrong = Vec::new();
    for path in &described {
        for method in [
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ] {
            let operation = &document["paths"][path][method.as_str().to_lowercase()];
            if open.contains(path.as_str()) && method == Method::GET {
                if path != "/healthz" && operation["security"] != json!([{}]) {
                    wrong.push(format!(
                        "{method} {path} is public here and not in the document"
                    ));
                }
                continue;
            }
            let expected = if operation.is_null() {
                StatusCode::METHOD_NOT_ALLOWED
            } else {
                StatusCode::UNAUTHORIZED
            };
            let answered = app
                .clone()
                .oneshot(unsigned(&document, &method, path)?)
                .await?
                .status();
            if answered != expected {
                wrong.push(format!(
                    "{method} {path} answered {answered}, not {expected}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // The routes only the listing service asks are in no public document. They take its role and nobody else's.
    // What Zitadel tells comes in by its signature instead (`hosted_sign_in.rs`).
    let ours: Vec<&String> = (served.difference(&described))
        .filter(|path| *path != "/internal/hosted-sign-in")
        .collect();
    assert!(!ours.is_empty(), "the listing service's routes are served");
    let member = token(&issuer.uri(), MEMBERS, "member-sub", &[])?;
    let staff = token(&issuer.uri(), STAFF, "staff-sub", &["Admin"])?;
    let web = role_token(&issuer.uri(), ITSELF, GONGZZANG_ROLE, 300)?;
    let listing = role_token(&issuer.uri(), ITSELF, LISTING_ROLE, 300)?;
    for path in ours {
        for (named, comes_in) in [
            (None, false),
            (Some(&*member), false),
            (Some(&*staff), false),
            (Some(GONGZZANG_SECRET), false),
            (Some(&*web), false),
            (Some(&*listing), true),
        ] {
            let mut request = unsigned(&document, &Method::GET, path)?;
            if let Some(named) = named {
                request
                    .headers_mut()
                    .insert(header::AUTHORIZATION, format!("Bearer {named}").parse()?);
            }
            let answered = app.clone().oneshot(request).await?.status();
            assert_eq!(answered != StatusCode::UNAUTHORIZED, comes_in, "{path}");
        }
    }
    Ok(())
}

/// What the staff of the member API may be.
const ROLES: [&str; 4] = ["Admin", "BrokerVerifier", "DealAgent", "Operator"];

#[tokio::test]
async fn every_route_refuses_whoever_it_is_not_for() -> TestResult {
    let issuer = issuer().await;
    // No request here reads the store: one that would is a caller let in, and fails.
    let pool = PgPool::connect_lazy("postgres://nobody@127.0.0.1:1/none")?;
    let (state, identities) = parts(pool, &issuer.uri(), &issuer.uri())?;
    let app = router(&state, identities)?;
    let document = openapi_document()?;
    let member = token(&issuer.uri(), MEMBERS, "member-sub", &[])?;
    let administrator = token(&issuer.uri(), STAFF, "staff-sub", &["Admin"])?;
    let mut wrong = Vec::new();
    for (path, operations) in document["paths"].as_object().ok_or("no paths")? {
        for (method, operation) in operations.as_object().ok_or("no operations")? {
            let door = operation["security"][0].as_object().ok_or("no door")?;
            let (unknown, forbidden) = (StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN);
            let callers = match door.iter().next() {
                None => continue,
                Some((kind, _)) if kind == "memberToken" => vec![(administrator.clone(), unknown)],
                Some((kind, roles)) if kind == "staffToken" => {
                    let others: Vec<&str> = (ROLES.into_iter())
                        .filter(|role| {
                            !roles.as_array().is_some_and(|of| of.contains(&json!(role)))
                        })
                        .collect();
                    let named = roles.as_array().map_or(0, Vec::len);
                    assert_eq!(others.len() + named, ROLES.len(), "{roles}");
                    let without = token(&issuer.uri(), STAFF, "staff-sub", &others)?;
                    // A door that names no role is any staff member's: it refuses only who is none.
                    let refused = (named > 0).then_some((without, forbidden));
                    std::iter::once((member.clone(), unknown))
                        .chain(refused)
                        .collect()
                }
                Some(_) => vec![(member.clone(), unknown), (administrator.clone(), unknown)],
            };
            let method: Method = method.to_uppercase().parse()?;
            for (named, expected) in callers {
                let mut request = unsigned(&document, &method, path)?;
                request
                    .headers_mut()
                    .insert(header::AUTHORIZATION, format!("Bearer {named}").parse()?);
                let answered = app.clone().oneshot(request).await?.status();
                if answered != expected {
                    wrong.push(format!(
                        "{method} {path} answered {answered}, not {expected}"
                    ));
                }
            }
        }
    }
    // With the keys held no request above waits, and the stand-in issuer's end blocks for good in a task that has used up
    // its turn (tokio's cooperative budget).
    tokio::task::yield_now().await;
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

/// An agency whose token is the CI of the person it names.
struct Agency;

#[async_trait]
impl IdentityVerifier for Agency {
    async fn start(&self, _: &str, _: &str) -> Result<Started, IdentityError> {
        Err(IdentityError::Refused)
    }
    async fn verify(&self, _: &str, token: &str) -> Result<VerifiedPerson, IdentityError> {
        Ok(person(token, "합성 회원"))
    }
}

/// The service, its ledger in memory, with a member who signs in as `member-sub`.
async fn service(
    admin: &PgPool,
    issuer: &MockServer,
    agency: Option<Arc<dyn IdentityVerifier>>,
) -> TestResult<(Router, Uuid, String)> {
    let pool = login(admin, "foundation_member").await?;
    let (mut state, identities) = parts(pool, &issuer.uri(), &issuer.uri())?;
    state.logins = Some(Arc::new(NoLogins));
    state.identity = agency;
    state.ledger = Arc::new(MemoryLedger::default());
    let member_id = member(admin, "member-sub", "합성 회원").await?;
    let theirs = token(&issuer.uri(), MEMBERS, "member-sub", &[])?;
    Ok((router(&state, identities)?, member_id, theirs))
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_is_suspended_from_the_next_request_until_the_day_and_sees_why() -> TestResult {
    run_in_production_database("member_suspended", |admin| async move {
        let issuer = issuer().await;
        let (app, member_id, theirs) = service(&admin, &issuer, None).await?;
        let staff = token(&issuer.uri(), STAFF, "staff-sub", &["Operator"])?;
        // The same staff member's token once the role was taken: Zitadel's next one names none.
        let former = token(&issuer.uri(), STAFF, "staff-sub", &[])?;
        let (me, standing) = ("/v1/me/interests", "/v1/me/standing");
        let suspension = format!("/v1/staff/members/{member_id}/suspension");
        let end = format!("{suspension}/end");
        let until = "2126-01-01T00:00:00Z";
        let why = |until: Option<&str>| Some(json!({ "until": until, "rule": "fraud", "note": "합성 메모" }));
        let note = || Some(json!({ "note": "합성 메모" }));

        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 200);
        // No agency is set up here, and a screen hears so before anyone starts: signed up or not.
        for terms in ["/v1/terms/actions/membership", "/v1/me/consents/actions/membership"] {
            let (status, terms) = ask(&app, Method::GET, terms, &theirs, None).await?;
            assert_eq!((status, &terms["identity_ready"]), (200, &json!(false)));
        }
        for refused in [&former, &theirs] {
            for (path, body) in [(&suspension, why(None)), (&end, note())] {
                let (status, _) = ask(&app, Method::POST, path, refused, body).await?;
                assert!(matches!(status, 401 | 403), "{status}");
            }
        }
        let (status, over) = ask(&app, Method::POST, &suspension, &staff, why(Some("2020-01-01T00:00:00Z"))).await?;
        assert_eq!((status, &over["code"]), (422, &json!("suspension_over")));
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 200);

        let (status, now) = ask(&app, Method::POST, &suspension, &staff, why(Some(until))).await?;
        let theirs_now = json!({ "until": until, "rule": "fraud" });
        assert_eq!((status, &now), (200, &theirs_now));
        let office = token(&issuer.uri(), STAFF, "staff-sub", &["BrokerVerifier"])?;
        let memberships = format!("/v1/staff/members/{member_id}/memberships");
        for either in [&office, &staff] {
            let (_, seen) = ask(&app, Method::GET, &memberships, either, None).await?;
            assert_eq!(seen["suspension"], theirs_now, "staff see it on the member's page");
        }
        for path in [me, "/v1/me/memberships", "/v1/me/claims", "/v1/me/notifications/unread"] {
            let (status, refused) = ask(&app, Method::GET, path, &theirs, None).await?;
            assert_eq!((status, &refused["code"]), (403, &json!("suspended")), "{path}");
        }
        // They see why and until when, never the note, and what is theirs to see and to end.
        let (_, hears) = ask(&app, Method::GET, standing, &theirs, None).await?;
        assert_eq!((&hears["state"], &hears["ask_first"]), (&json!("suspended"), &Value::Null));
        assert_eq!((&hears["suspension"], &hears["may_return_until"]), (&theirs_now, &Value::Null));
        for path in ["/v1/me", "/v1/me/consents"] {
            assert_eq!(ask(&app, Method::GET, path, &theirs, None).await?.0, 200, "{path}");
        }

        // The day is past: nothing runs, and they act again.
        sqlx::query(
            "INSERT INTO member.member_suspension (member_id, version, suspended, suspended_until, rule, staff_subject, reason) \
             VALUES ($1, 2, true, now() - interval '1 second', 'false_listing', 'staff-sub', '합성 메모')",
        )
        .bind(member_id)
        .execute(&admin)
        .await?;
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 200);
        // With no end until staff end it, once.
        let (_, now) = ask(&app, Method::POST, &suspension, &staff, why(None)).await?;
        assert_eq!(now["until"], Value::Null);
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 403);
        for _ in 0..2 {
            assert_eq!(ask(&app, Method::POST, &end, &staff, note()).await?.0, 204);
        }
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 200);

        // Every decision is kept, one a change; the audit names the version, never the note.
        let kept: Vec<(i32, bool)> =
            sqlx::query_as("SELECT version, suspended FROM member.member_suspension ORDER BY version")
                .fetch_all(&admin)
                .await?;
        assert_eq!(kept, [(1, true), (2, true), (3, true), (4, false)]);
        let audited: Vec<(String, String)> = sqlx::query_as(
            "SELECT actor_subject, after::text FROM audit.event WHERE action LIKE 'member.staff_%' ORDER BY event_id",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(audited.len(), 3);
        assert!(audited.iter().all(|(actor, after)| actor == "staff-sub" && !after.contains("합성")));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn who_left_signs_in_hears_until_when_and_comes_back_as_the_same_person_alone() -> TestResult
{
    run_in_production_database("member_returns", |admin| async move {
        let issuer = issuer().await;
        let (app, member_id, theirs) = service(&admin, &issuer, Some(Arc::new(Agency))).await?;
        verified(&admin, member_id, None).await?;
        let stranger = token(&issuer.uri(), MEMBERS, "stranger-sub", &[])?;
        let (me, standing) = ("/v1/me", "/v1/me/standing");
        let state = |who: String| {
            let app = app.clone();
            async move {
                let (_, now) = ask(&app, Method::GET, standing, &who, None).await?;
                assert_eq!(
                    now["return_within_days"], 30,
                    "what they read before they leave"
                );
                TestResult::Ok((now["state"].clone(), now["may_return_until"].is_string()))
            }
        };
        let back = |who: String, ci: String| {
            let app = app.clone();
            async move {
                let body = Some(json!({ "identity_token": ci }));
                let (status, body) = ask(&app, Method::POST, "/v1/me/return", &who, body).await?;
                TestResult::Ok((status, body["code"].clone()))
            }
        };
        let own = member_id.to_string();
        assert_eq!(state(stranger.clone()).await?, (json!("none"), false));
        assert_eq!(state(theirs.clone()).await?, (json!("member"), false));
        assert_eq!(
            back(stranger, own.clone()).await?,
            (404, json!("not_a_member"))
        );
        assert_eq!(
            back(theirs.clone(), own.clone()).await?,
            (409, json!("already_member"))
        );

        assert_eq!(ask(&app, Method::DELETE, me, &theirs, None).await?.0, 202);
        assert_eq!(state(theirs.clone()).await?, (json!("left"), true));
        for path in [me, "/v1/me/interests"] {
            let (status, refused) = ask(&app, Method::GET, path, &theirs, None).await?;
            assert_eq!((status, &refused["code"]), (403, &json!("left")), "{path}");
        }
        assert_eq!(
            back(theirs.clone(), "another-person".to_owned()).await?,
            (422, json!("identity_mismatch"))
        );
        assert_eq!(state(theirs.clone()).await?, (json!("left"), true));
        assert_eq!(back(theirs.clone(), own).await?, (204, Value::Null));
        assert_eq!(state(theirs.clone()).await?, (json!("member"), false));
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 200);
        Ok(())
    })
    .await
}

/// What a member who has yet to verify who they are may do: what verifies them, what they agree to, and leaving.
const BEFORE_VERIFIED: [(&str, &str); 10] = [
    ("GET", "/v1/me/standing"),
    ("POST", "/v1/me/return"),
    ("POST", "/v1/me"),
    ("GET", "/v1/me"),
    ("DELETE", "/v1/me"),
    ("POST", "/v1/me/identity-verifications"),
    ("POST", "/v1/me/identity"),
    ("GET", "/v1/me/consents"),
    ("POST", "/v1/me/consents"),
    ("GET", "/v1/me/consents/actions/{action}"),
];

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_verifies_who_they_are_before_any_route_of_a_members_work_opens() -> TestResult {
    run_in_production_database("member_unverified", |admin| async move {
        let issuer = issuer().await;
        let (app, _, _) = service(&admin, &issuer, Some(Arc::new(Agency))).await?;
        unverified(&admin, "unproven-sub", "합성 옛 회원").await?;
        let theirs = token(&issuer.uri(), MEMBERS, "unproven-sub", &[])?;
        let document = openapi_document()?;
        let (mut open, mut wrong) = (BTreeSet::new(), Vec::new());
        for (path, operations) in document["paths"].as_object().ok_or("no paths")? {
            for (method, operation) in operations.as_object().ok_or("no operations")? {
                if !operation["security"][0]["memberToken"].is_array() {
                    continue;
                }
                let method: Method = method.to_uppercase().parse()?;
                if BEFORE_VERIFIED.contains(&(method.as_str(), path)) {
                    open.insert((method.to_string(), path.clone()));
                    continue;
                }
                let mut request = unsigned(&document, &method, path)?;
                request
                    .headers_mut()
                    .insert(header::AUTHORIZATION, format!("Bearer {theirs}").parse()?);
                let response = app.clone().oneshot(request).await?;
                let status = response.status();
                let body = to_bytes(response.into_body(), 1 << 20).await?;
                let refused: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                if (status, &refused["code"]) != (StatusCode::FORBIDDEN, &json!("not_verified")) {
                    wrong.push(format!("{method} {path} answered {status} {refused}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert_eq!(
            open.len(),
            BEFORE_VERIFIED.len(),
            "all are served: {open:?}"
        );

        // The one answer that says what to ask first, before and after.
        let (me, standing, work) = ("/v1/me", "/v1/me/standing", "/v1/me/interests");
        for path in [me, "/v1/me/consents"] {
            assert_eq!(
                ask(&app, Method::GET, path, &theirs, None).await?.0,
                200,
                "{path}"
            );
        }
        let (_, now) = ask(&app, Method::GET, standing, &theirs, None).await?;
        assert_eq!(
            (&now["state"], &now["ask_first"]),
            (&json!("member"), &json!("identity"))
        );
        let proof = Some(json!({ "identity_token": "ci-unproven" }));
        assert_eq!(
            ask(&app, Method::POST, "/v1/me/identity", &theirs, proof)
                .await?
                .0,
            204
        );
        assert_eq!(ask(&app, Method::GET, work, &theirs, None).await?.0, 200);
        let (_, now) = ask(&app, Method::GET, standing, &theirs, None).await?;
        assert_eq!(now["ask_first"], Value::Null, "no terms are published here");
        assert_eq!(ask(&app, Method::DELETE, me, &theirs, None).await?.0, 202);
        let (_, now) = ask(&app, Method::GET, standing, &theirs, None).await?;
        assert_eq!(now["ask_first"], "come_back");
        let stranger = token(&issuer.uri(), MEMBERS, "stranger-sub", &[])?;
        let (_, now) = ask(&app, Method::GET, standing, &stranger, None).await?;
        assert_eq!(now["ask_first"], "sign_up");
        Ok(())
    })
    .await
}
