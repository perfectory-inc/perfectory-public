//! The whole router by address, on the migrated store with a stand-in token issuer: no route answers a caller who names
//! no one but the few the public reads, a route of our own services' takes the one service's secret alone, and a member
//! suspended or a staff member without the role is refused at the next request.

mod shared;

use std::collections::BTreeSet;

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
    Router,
};
use foundation_disposable_database::{
    issuer::{issuer, token},
    login, run_in_production_database, TestResult,
};
use foundation_member_api::{openapi_document, router};
use serde_json::{json, Value};
use shared::service::{ask, left, member, parts, GONGZZANG_SECRET, MEMBERS, ORGANIZATION, STAFF};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

/// What answers a caller who names no one, and why. Every other route of the router refuses them.
const PUBLIC: [(&str, &str); 4] = [
    ("/healthz", "the load balancer's and the deployment's check"),
    (
        "/v1/consents/actions/{action}",
        "the terms a sign-up shows before there is a member",
    ),
    ("/v1/consents/terms", "the terms in force, published by law"),
    (
        "/v1/consents/terms/versions",
        "the terms' earlier versions, published by law",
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

    // The routes only the listing service asks are in no public document. They take its secret and nobody else's.
    let ours: Vec<&String> = served.difference(&described).collect();
    assert!(!ours.is_empty(), "the listing service's routes are served");
    let member = token(&issuer.uri(), MEMBERS, "member-sub", &[])?;
    let staff = token(&issuer.uri(), STAFF, "staff-sub", &["Admin"])?;
    for path in ours {
        for named in [None, Some(&*member), Some(&*staff), Some(GONGZZANG_SECRET)] {
            let mut request = unsigned(&document, &Method::GET, path)?;
            if let Some(named) = named {
                request
                    .headers_mut()
                    .insert(header::AUTHORIZATION, format!("Bearer {named}").parse()?);
            }
            let answered = app.clone().oneshot(request).await?.status();
            assert_eq!(answered, StatusCode::UNAUTHORIZED, "{path}");
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_suspended_member_and_a_staff_member_without_the_role_are_refused_at_the_next_request(
) -> TestResult {
    run_in_production_database("member_routes", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let (issuer, zitadel) = (issuer().await, MockServer::start().await);
        Mock::given(method("GET"))
            .and(path("/v2/users/member-sub"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "user": {
                "state": "USER_STATE_ACTIVE", "details": { "resourceOwner": ORGANIZATION } } })))
            .mount(&zitadel)
            .await;
        // Asked once: the second decision finds nothing to change here, and the directory does.
        Mock::given(method("POST"))
            .and(path("/v2/users/member-sub/deactivate"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(1)
            .mount(&zitadel)
            .await;
        let (state, identities) = parts(pool, &issuer.uri(), &zitadel.uri())?;
        let app = router(&state, identities)?;
        let member_id = member(&admin, "member-sub", "합성 회원").await?;
        let gone = member(&admin, "left-sub", "합성 회원").await?;
        left(&admin, gone).await?;
        let theirs = token(&issuer.uri(), MEMBERS, "member-sub", &[])?;
        let staff = token(&issuer.uri(), STAFF, "staff-sub", &["Operator"])?;
        // The same staff member's token once the role was taken: Zitadel's next one names none.
        let former = token(&issuer.uri(), STAFF, "staff-sub", &[])?;
        let me = "/v1/members/me/id";
        let suspension = format!("/v1/staff/members/{member_id}/suspension");
        let decision = |suspended| Some(json!({ "suspended": suspended, "reason": "합성 까닭" }));

        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 200);
        // No agency is set up here, and a screen hears so before anyone starts: signed up or not.
        for terms in ["/v1/consents/actions/membership", "/v1/members/me/consents/actions/membership"] {
            let (status, terms) = ask(&app, Method::GET, terms, &theirs, None).await?;
            assert_eq!((status, &terms["identity_ready"]), (200, &json!(false)));
        }
        for refused in [&former, &theirs] {
            let (status, _) = ask(&app, Method::POST, &suspension, refused, decision(true)).await?;
            assert!(matches!(status, 401 | 403), "{status}");
        }
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 200);

        let (status, now) = ask(&app, Method::POST, &suspension, &staff, decision(true)).await?;
        assert_eq!((status, now), (200, json!({ "member_id": member_id, "suspended": true })));
        for path in [me, "/v1/members/me", "/v1/me/memberships", "/v1/me/claims", "/v1/members/me/interests"] {
            assert_eq!(ask(&app, Method::GET, path, &theirs, None).await?.0, 404, "{path}");
        }

        assert_eq!(ask(&app, Method::POST, &suspension, &staff, decision(false)).await?.0, 200);
        assert_eq!(ask(&app, Method::POST, &suspension, &staff, decision(false)).await?.0, 200);
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, 200);
        let gone = format!("/v1/staff/members/{gone}/suspension");
        assert_eq!(ask(&app, Method::POST, &gone, &staff, decision(true)).await?.0, 404);

        // Every decision is kept, one a change; the audit names the version, never the reason.
        let kept: Vec<(i32, bool, String, String)> = sqlx::query_as(
            "SELECT version, suspended, staff_subject, reason FROM member.member_suspension ORDER BY version",
        )
        .fetch_all(&admin)
        .await?;
        let row = |version, suspended| (version, suspended, "staff-sub".to_owned(), "합성 까닭".to_owned());
        assert_eq!(kept, [row(1, true), row(2, false)]);
        let audited: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT action, actor_subject, after::text FROM member.audit_event ORDER BY event_id",
        )
        .fetch_all(&admin)
        .await?;
        let actions: Vec<&str> = audited.iter().map(|(action, _, _)| action.as_str()).collect();
        assert_eq!(actions, ["member.staff_suspend", "member.staff_restore"]);
        assert!(audited.iter().all(|(_, actor, after)| actor == "staff:staff-sub" && !after.contains("합성")));
        Ok(())
    })
    .await
}
