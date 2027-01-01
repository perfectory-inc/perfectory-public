//! What is typed on Zitadel's own pages, as Zitadel tells it: two copies of the service on one store, and a stand-in
//! Zitadel that knows one staff member, two browsers and when the password was last set.

mod shared;

use std::sync::{Arc, Mutex, PoisonError};

use aws_lc_rs::hmac;
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use chrono::Utc;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{
    erasure, hosted_sign_in::HostedSignIn, router, sign_in::ZitadelDirectory, zitadel::Api,
};
use futures_util::future::try_join_all;
use serde_json::{json, Value};
use shared::{service::parts, MemoryPapers};
use tower::ServiceExt as _;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const KEY: &str = "synthetic-key";
/// The members' login client, whose sign-ins the service counts itself.
const OURS: &str = "the-login-client";
/// The sessions of the browser the staff member came in by, and of one they did not.
const MINE: &str = "session-mine";
const THEIRS: &str = "session-theirs";

/// A Zitadel whose one person set their password at `set_at`.
async fn zitadel(set_at: Arc<Mutex<String>>) -> MockServer {
    let server = MockServer::start().await;
    for session in [MINE, THEIRS] {
        let body = json!({ "session": {
            "factors": { "user": { "id": "staff-1" } },
            "userAgent": { "fingerprintId": format!("browser of {session}") },
        } });
        Mock::given(method("GET"))
            .and(path(format!("/v2/sessions/{session}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/v2/users/staff-1"))
        .respond_with(move |_: &wiremock::Request| {
            let set_at = (set_at.lock())
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let human = json!({ "passwordChanged": set_at });
            ResponseTemplate::new(200).set_body_json(json!({ "user": { "human": human } }))
        })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/users"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "result": [{ "userId": "staff-1" }] })),
        )
        .mount(&server)
        .await;
    for (gone, code) in [
        ("/v2/sessions/session-gone", 5),
        ("/v2/users/no-one", 5),
        ("/v2/sessions/not-told", 7),
    ] {
        let status = if code == 5 { 404 } else { 403 };
        Mock::given(method("GET"))
            .and(path(gone))
            .respond_with(ResponseTemplate::new(status).set_body_json(json!({ "code": code })))
            .mount(&server)
            .await;
    }
    server
}

/// `app`'s answer to what Zitadel, signing by `key`, tells of `method`.
async fn told(app: &Router, key: &str, method: &str, call: &Value) -> TestResult<StatusCode> {
    let mut call = call.clone();
    call["fullMethod"] = json!(format!("/zitadel.a.v2.Service/{method}"));
    let (body, at) = (call.to_string(), Utc::now().timestamp());
    let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    let signed = hmac::sign(&key, format!("{at}.{body}").as_bytes());
    let signed: Vec<String> = (signed.as_ref().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let request = Request::builder()
        .method(Method::POST)
        .uri("/internal/hosted-sign-in")
        .header(
            "zitadel-signature",
            format!("t={at},v1={}", signed.concat()),
        )
        .body(Body::from(body))?;
    Ok(app.clone().oneshot(request).await?.status())
}

/// A password typed in the browser of `session`.
fn typed(session: &str) -> Value {
    json!({ "userID": "the-login-page", "request": { "sessionId": session, "checks": { "password": { "password": "hapseong" } } } })
}

/// The same, which Zitadel found right.
fn right(session: &str) -> Value {
    let mut call = typed(session);
    call["response"] = json!({});
    call
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn twenty_are_looked_at_a_minute_and_a_browser_someone_came_in_by_is_counted_alone(
) -> TestResult {
    run_in_production_database("member_hosted_sign_in", |admin| async move {
        let set_at = Arc::new(Mutex::new("2027-01-01T00:00:00Z".to_owned()));
        let zitadel = zitadel(set_at.clone()).await;
        let copy = |pool: sqlx::PgPool| -> TestResult<Router> {
            let api = Api::new(
                zitadel.uri(),
                "id.example.invalid".into(),
                "synthetic".into(),
            )?;
            let (mut state, identities) = parts(pool.clone(), &zitadel.uri(), &zitadel.uri())?;
            let directory = ZitadelDirectory::new(api);
            let hosted = HostedSignIn::new(directory, pool, KEY, OURS.to_owned());
            state.hosted_sign_in = Some(Arc::new(hosted));
            Ok(router(&state, identities)?)
        };
        let copies = [
            copy(login(&admin, "foundation_member").await?)?,
            copy(login(&admin, "foundation_member").await?)?,
        ];
        let [app, _] = &copies;
        let (looked, rests) = (StatusCode::NO_CONTENT, StatusCode::TOO_MANY_REQUESTS);

        // No one else's word is taken, and none of it counts.
        let forged = told(app, "another-key", "SetSession", &typed(THEIRS)).await?;
        assert_eq!(forged, StatusCode::FORBIDDEN);

        // A whole sign-in makes the browser theirs; what was right is not counted, however often.
        let whole = json!({ "request": { "session": { "sessionId": MINE } }, "response": {} });
        assert_eq!(told(app, KEY, "CreateCallback", &whole).await?, looked);
        for _ in 0..22 {
            assert_eq!(told(app, KEY, "SetSession", &typed(MINE)).await?, looked);
            assert_eq!(told(app, KEY, "SetSession", &right(MINE)).await?, looked);
        }

        // Thirty at once, by both copies, in a browser they never came in by: twenty are looked at.
        let one = typed(THEIRS);
        let at_once = (0..30).map(|at| told(&copies[at % 2], KEY, "SetSession", &one));
        let answers = try_join_all(at_once).await?;
        let count = |wanted| answers.iter().filter(|answer| **answer == wanted).count();
        assert_eq!((count(looked), count(rests)), (20, 10), "{answers:?}");

        // So for every browser no one came in by, by whichever name the person is asked for.
        let new = |user: Value, browser: &str| {
            let checks = json!({ "user": user, "password": { "password": "hapseong" } });
            json!({ "request": { "checks": checks, "userAgent": { "fingerprintId": browser } } })
        };
        for call in [
            new(json!({ "userId": "staff-1" }), "another"),
            new(json!({ "loginName": "staff@example.invalid" }), ""),
        ] {
            assert_eq!(told(app, KEY, "CreateSession", &call).await?, rests);
        }
        // Nor is one looked at whose owner Zitadel does not tell.
        let untold = told(app, KEY, "SetSession", &typed("not-told")).await?;
        assert_eq!(untold, StatusCode::SERVICE_UNAVAILABLE);
        // A session that has no user yet is of whom it is asked for.
        let mut names = typed("session-gone");
        names["request"]["checks"]["user"] = json!({ "userId": "staff-1" });
        assert_eq!(told(app, KEY, "SetSession", &names).await?, rests);
        // Not for their own, nor for who is no one's, a look at no password, or what this service counted already.
        let mut ours = typed(THEIRS);
        ours["userID"] = json!(OURS);
        let asks_who = json!({ "request": { "checks": { "user": { "userId": "staff-1" } } } });
        for (method, call) in [
            ("SetSession", typed(MINE)),
            ("SetSession", ours),
            ("SetSession", typed("session-gone")),
            ("CreateSession", new(json!({ "userId": "no-one" }), "")),
            ("CreateSession", asks_who),
        ] {
            assert_eq!(told(app, KEY, method, &call).await?, looked, "{call}");
        }

        // A day later the count is gone, and the browser is still theirs.
        sqlx::query("UPDATE member.password_try SET day_from = day_from - interval '2 days'")
            .execute(&admin)
            .await?;
        let keep = [
            ("consent_record", 1095),
            ("rejoin_check", 365),
            ("ownership_document", 30),
            ("access_record", 730),
            ("dispute_record", 1095),
        ]
        .map(|(kind, days)| (kind.to_owned(), days));
        let eraser = login(&admin, "foundation_member_erase").await?;
        erasure::end_past(&eraser, &MemoryPapers::default(), &keep).await?;
        let counts = "SELECT came_in_at IS NOT NULL FROM member.password_try";
        let kept: Vec<bool> = sqlx::query_scalar(counts).fetch_all(&admin).await?;
        assert_eq!(kept, [true]);
        for _ in 0..20 {
            assert_eq!(told(app, KEY, "SetSession", &typed(THEIRS)).await?, looked);
        }
        assert_eq!(told(app, KEY, "SetSession", &typed(THEIRS)).await?, rests);

        // Who set a new password signs in at once.
        "2027-01-02T00:00:00Z"
            .clone_into(&mut set_at.lock().unwrap_or_else(PoisonError::into_inner));
        assert_eq!(told(app, KEY, "SetSession", &typed(THEIRS)).await?, looked);
        Ok(())
    })
    .await
}
