//! What a caller sees of the shell: who is let in, what a refusal looks like, and that the limits hold.

use std::{
    collections::BTreeSet,
    io::{BufRead as _, BufReader, Write as _},
    net::TcpListener,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    body::Body,
    extract::{FromRef, State},
    http::{header::CONTENT_TYPE, HeaderValue, Request, StatusCode},
    response::Response,
    Router,
};
use foundation_identity_token::{IdentityTokenVerificationError, VerifiedMember};
use foundation_shared_kernel::staff_address::noted;
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{
    access::{ActingMember, PassHolder},
    audit::{Look, Looks},
    once::{Kept, Row},
    request::met,
    routes, Answers, Api, At, Behind, Caller, GuestOrMember, Identities, Joined, Json, Limits,
    Member, MemberEvenSuspended, Members, Passes, Path, Problem, Public, Query, RequestId, Service,
    Services, SignedIn, Staff, Standing, Tokens, WithPass,
};
use tower::ServiceExt as _;
use uuid::Uuid;

const MEMBER: Uuid = Uuid::from_u128(7);
const SECRET: &str = "synthetic-secret-of-32-characters";
/// The role the calling service runs as.
const ROLE: &str = "arn:aws:iam::000000000000:role/the-web";

struct TestTokens;

#[async_trait]
impl Tokens for TestTokens {
    async fn verify(&self, token: &str) -> Result<VerifiedMember, IdentityTokenVerificationError> {
        let roles = match token {
            "member" | "unverified" | "suspended" | "left" | "stranger" | ROLE => BTreeSet::new(),
            "reviewer" => BTreeSet::from(["reviewer".to_owned()]),
            "keys-gone" => return Err(IdentityTokenVerificationError::Infrastructure),
            _ => return Err(IdentityTokenVerificationError::Unauthorized),
        };
        Ok(VerifiedMember {
            subject: token.to_owned(),
            roles,
            staff_name: None,
        })
    }
}

struct TestMembers;

#[async_trait]
impl Members for TestMembers {
    async fn known(&self, subject: &str) -> anyhow::Result<Option<(Uuid, Standing)>> {
        let standing = match subject {
            "member" => Standing::Acting,
            "unverified" => Standing::Unverified,
            "suspended" => Standing::Suspended,
            "left" => Standing::Left,
            _ => return Ok(None),
        };
        Ok(Some((MEMBER, standing)))
    }
}

struct TestPasses;

#[async_trait]
impl Passes for TestPasses {
    async fn holder(&self, pass: &str) -> anyhow::Result<Option<PassHolder>> {
        Ok((pass == "pass").then(|| PassHolder {
            member: ActingMember {
                member_id: MEMBER,
                subject: "member".to_owned(),
            },
            pass: Vec::new(),
        }))
    }
}

/// Keeps staff's looks, or none.
struct TestLooks(Option<Arc<Mutex<Vec<Look>>>>);

#[async_trait]
impl Looks for TestLooks {
    async fn keep(&self, look: &Look) -> anyhow::Result<()> {
        let kept = self.0.as_ref();
        let kept = kept.ok_or_else(|| anyhow::anyhow!("the synthetic log is shut"))?;
        kept.lock()
            .map_err(|_| anyhow::anyhow!("a test failed"))?
            .push(look.clone());
        Ok(())
    }
}

#[derive(Clone)]
struct App {
    word: &'static str,
}

impl<D> FromRef<Behind<D, Self>> for App {
    fn from_ref(behind: &Behind<D, Self>) -> Self {
        behind.state.clone()
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
struct Thing {
    #[allow(dead_code)]
    inner: Inner,
}

#[derive(Deserialize, utoipa::ToSchema)]
struct Inner {
    #[allow(dead_code)]
    count: u32,
}

#[derive(Deserialize)]
struct Page {
    #[allow(dead_code)]
    limit: u32,
}

#[utoipa::path(get, path = "/v1/word", responses((status = 200)))]
async fn word(State(app): State<App>, id: RequestId) -> String {
    format!("{} {}", app.word, id.header().to_str().unwrap_or_default())
}

#[utoipa::path(post, path = "/v1/word", responses((status = 200)))]
async fn set_word(Query(_page): Query<Page>, Json(_thing): Json<Thing>) -> &'static str {
    "set"
}

#[utoipa::path(get, path = "/v1/login", responses((status = 200)))]
async fn login(caller: Caller<SignedIn>) -> String {
    caller.subject.clone()
}

#[utoipa::path(get, path = "/v1/me", responses((status = 200)))]
async fn me(caller: Caller<Member>) -> String {
    caller.member_id.to_string()
}

#[utoipa::path(get, path = "/v1/me/own", responses((status = 200)))]
async fn own(caller: Caller<MemberEvenSuspended>) -> String {
    caller.member_id.to_string()
}

#[utoipa::path(get, path = "/v1/news", responses((status = 200)))]
async fn news(caller: Caller<WithPass>) -> String {
    caller.member.member_id.to_string()
}

#[utoipa::path(get, path = "/v1/me/proof", responses((status = 200)))]
async fn proof(caller: Caller<Joined>) -> String {
    caller.member_id.to_string()
}

#[utoipa::path(get, path = "/v1/me/leaving", responses((status = 200)))]
async fn leaving(caller: Caller<Joined>) -> String {
    caller.member_id.to_string()
}

#[utoipa::path(get, path = "/v1/goods", responses((status = 200)))]
async fn goods(caller: Caller<GuestOrMember>) -> String {
    caller
        .member
        .as_ref()
        .map_or_else(|| "guest".to_owned(), |member| member.member_id.to_string())
}

#[utoipa::path(get, path = "/v1/reviews", responses((status = 200)))]
async fn reviews(caller: Caller<Staff>) -> String {
    caller.staff_id.clone()
}

#[utoipa::path(get, path = "/v1/inside", responses((status = 200)))]
async fn inside(caller: Caller<Service>) -> &'static str {
    caller.0
}

#[utoipa::path(get, path = "/v1/broken", responses((status = 200)))]
async fn broken() -> Result<String, Problem> {
    Err(anyhow::anyhow!("the synthetic cause").into())
}

#[utoipa::path(get, path = "/v1/panics", responses((status = 200)))]
#[allow(clippy::panic)] // it is what the test is about
async fn panics() -> &'static str {
    panic!("the synthetic panic")
}

#[utoipa::path(get, path = "/v1/slow", responses((status = 200)))]
async fn slow() -> &'static str {
    tokio::time::sleep(Duration::from_secs(60)).await;
    "late"
}

#[utoipa::path(get, path = "/v1/beside", responses((status = 200)))]
async fn beside() -> &'static str {
    "beside"
}

const ANYONE: Public = Public {
    because: "a test's route",
};

fn api() -> Api<App> {
    Api::new()
        .route(ANYONE, routes!(word, set_word))
        .route(SignedIn, routes!(login))
        .route(Member, routes!(me))
        .route(MemberEvenSuspended, routes!(own))
        .route(WithPass, routes!(news))
        .route(
            Joined {
                even_suspended: false,
            },
            routes!(proof),
        )
        .route(
            Joined {
                even_suspended: true,
            },
            routes!(leaving),
        )
        .route(GuestOrMember, routes!(goods))
        .route(Staff::any_of(["reviewer"]), routes!(reviews))
        .route(Service("web"), routes!(inside))
        .route(ANYONE, routes!(broken))
        .route(ANYONE, routes!(panics))
        .route_within(Duration::from_millis(50), ANYONE, routes!(slow))
}

/// Where no answer is found: what is kept, and given again, is in `once.rs`.
struct NoAnswers;

#[async_trait]
impl Kept for NoAnswers {
    async fn row(&self, _: &[u8]) -> sqlx::Result<Option<Row>> {
        Ok(None)
    }

    async fn keep(&self, _: &[u8], _: &[u8], _: &[u8]) -> sqlx::Result<()> {
        Ok(())
    }
}

fn identities() -> Identities {
    identities_of("web", SECRET)
}

fn identities_of(service: &str, secret: &str) -> Identities {
    Identities {
        member_tokens: Some(Arc::new(TestTokens)),
        staff_tokens: Some(Arc::new(TestTokens)),
        members: Some(Arc::new(TestMembers)),
        passes: Some(Arc::new(TestPasses)),
        services: Some(Arc::new(Services {
            tokens: Arc::new(TestTokens),
            roles: [(service.to_owned(), ROLE.to_owned())].into(),
            secrets: [(service.to_owned(), secret.to_owned())].into(),
        })),
        looks: Some(Arc::new(TestLooks(Some(Arc::default())))),
        answers: Some(Answers {
            store: Arc::new(NoAnswers),
            seal: None,
        }),
    }
}

fn service(limits: Limits) -> anyhow::Result<Router> {
    api().router(&App { word: "hello" }, identities(), limits)
}

async fn ask(service: &Router, request: Request<Body>) -> anyhow::Result<Response> {
    Ok(service.clone().oneshot(request).await?)
}

async fn get(service: &Router, path: &str, token: Option<&str>) -> anyhow::Result<Response> {
    let mut request = Request::get(path);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    ask(service, request.body(Body::empty())?).await
}

async fn text(response: Response) -> anyhow::Result<String> {
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await?;
    Ok(String::from_utf8(bytes.to_vec())?)
}

/// The problem `response` is, its media type and status checked.
async fn problem(response: Response, status: u16) -> anyhow::Result<Value> {
    assert_eq!(response.status().as_u16(), status);
    assert_eq!(
        response
            .headers()
            .get(CONTENT_TYPE)
            .map(HeaderValue::as_bytes),
        Some(&b"application/problem+json"[..])
    );
    let body: Value = serde_json::from_str(&text(response).await?)?;
    assert_eq!(body["status"], status);
    Ok(body)
}

#[tokio::test]
async fn each_door_lets_in_its_own_callers_alone() -> anyhow::Result<()> {
    let service = service(Limits::default())?;
    let member = MEMBER.to_string();
    for (path, token, answer) in [
        ("/v1/login", "member", "member"),
        // A suspended member still signs in and sees what is theirs; one who left may come back.
        ("/v1/login", "suspended", "suspended"),
        ("/v1/login", "left", "left"),
        ("/v1/me/own", "suspended", member.as_str()),
        ("/v1/me/own", "member", member.as_str()),
        ("/v1/me", "member", member.as_str()),
        ("/v1/news", "pass", member.as_str()),
        ("/v1/goods", "member", member.as_str()),
        // One who is not verified yet comes to what verifies them, and may leave.
        ("/v1/me/proof", "unverified", member.as_str()),
        ("/v1/me/proof", "member", member.as_str()),
        ("/v1/me/leaving", "unverified", member.as_str()),
        ("/v1/me/leaving", "suspended", member.as_str()),
        // Whoever signed in and may not act as a member sees what anyone does.
        ("/v1/goods", "unverified", "guest"),
        ("/v1/goods", "suspended", "guest"),
        ("/v1/goods", "left", "guest"),
        ("/v1/goods", "stranger", "guest"),
        ("/v1/reviews", "reviewer", "reviewer"),
        ("/v1/inside", ROLE, "web"),
        ("/v1/inside", SECRET, "web"),
    ] {
        let response = get(&service, path, Some(token)).await?;
        assert_eq!(response.status(), StatusCode::OK, "{path} {token}");
        assert_eq!(text(response).await?, answer);
    }
    assert_eq!(
        text(get(&service, "/v1/goods", None).await?).await?,
        "guest"
    );
    for (path, token, status, code) in [
        ("/v1/goods", Some("forged"), 401, "signed_out"),
        ("/v1/login", None, 401, "signed_out"),
        ("/v1/login", Some("forged"), 401, "signed_out"),
        ("/v1/login", Some("keys-gone"), 503, "sign_in_unavailable"),
        // A token is no pass, and a pass is no token.
        ("/v1/news", None, 401, "signed_out"),
        ("/v1/news", Some("member"), 401, "signed_out"),
        ("/v1/me", Some("pass"), 401, "signed_out"),
        ("/v1/me", None, 401, "signed_out"),
        ("/v1/me", Some("unverified"), 403, "not_verified"),
        ("/v1/me/own", Some("unverified"), 403, "not_verified"),
        ("/v1/me/proof", Some("suspended"), 403, "suspended"),
        ("/v1/me/proof", Some("left"), 403, "left"),
        ("/v1/me/leaving", Some("left"), 403, "left"),
        ("/v1/me", Some("suspended"), 403, "suspended"),
        ("/v1/me", Some("left"), 403, "left"),
        ("/v1/me", Some("stranger"), 404, "not_a_member"),
        ("/v1/me/own", None, 401, "signed_out"),
        ("/v1/me/own", Some("left"), 403, "left"),
        ("/v1/me/own", Some("stranger"), 404, "not_a_member"),
        ("/v1/reviews", None, 401, "signed_out"),
        ("/v1/reviews", Some("member"), 403, "role_missing"),
        ("/v1/inside", None, 401, "signed_out"),
        ("/v1/inside", Some("member"), 401, "signed_out"),
        ("/v1/inside", Some("forged"), 401, "signed_out"),
        ("/v1/inside", Some("keys-gone"), 503, "sign_in_unavailable"),
    ] {
        let response = get(&service, path, token).await?;
        assert_eq!(
            response.headers().contains_key("www-authenticate"),
            status == 401
        );
        assert_eq!(
            problem(response, status).await?["code"],
            code,
            "{path} {token:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_service_does_not_start_without_what_its_doors_ask() -> anyhow::Result<()> {
    let app = App { word: "hello" };
    let without = |change: fn(&mut Identities)| {
        let mut identities = identities();
        change(&mut identities);
        api().router(&app, identities, Limits::default()).is_err()
    };
    assert!(without(|known| known.member_tokens = None));
    assert!(without(|known| known.staff_tokens = None));
    assert!(without(|known| known.members = None));
    assert!(without(|known| known.passes = None));
    assert!(without(|known| known.services = None));
    assert!(without(|known| known.looks = None));
    assert!(without(|known| known.answers = None));
    assert!(without(|known| *known = identities_of("another", SECRET)));
    assert!(without(|known| *known = identities_of("web", "short")));
    // A door that keeps no look says why.
    let mut silent = identities();
    silent.looks = None;
    let unrecorded = |because| Api::new().route(Staff::any().unrecorded(because), routes!(reviews));
    assert!(unrecorded("a test's route")
        .router(&app, silent.clone(), Limits::default())
        .is_ok());
    assert!(unrecorded(" ")
        .router(&app, silent, Limits::default())
        .is_err());
    // Two paths in one `routes!`.
    assert!(Api::new()
        .route(ANYONE, routes!(broken, set_word))
        .router(&app, identities(), Limits::default())
        .is_err());
    Ok(())
}

#[utoipa::path(get, path = "/v1/cases", responses((status = 200)))]
async fn cases(_: Caller<Staff>) -> Json<Value> {
    met(MEMBER);
    let rows = json!([{ "case_id": "b", "note": "synthetic" }, { "case": { "case_id": "a" }, "of": { "case_id": "c" } }]);
    Json(json!({ "items": rows, "more": false }))
}

#[utoipa::path(get, path = "/v1/cases/{case_id}", responses((status = 200)))]
async fn case(_: Caller<Staff>, Path(case_id): Path<String>) -> Result<Json<Value>, Problem> {
    met(MEMBER);
    if case_id == "gone" {
        return Err(anyhow::anyhow!("the synthetic cause").into());
    }
    Ok(Json(json!({ "case_id": case_id, "note": "synthetic" })))
}

/// Writes its own event, as `noted` tells, and opens a member's values for `shown`.
#[utoipa::path(post, path = "/v1/cases/{case_id}/end", responses((status = 200)))]
async fn end_case(_: Caller<Staff>, Path(case_id): Path<String>) -> &'static str {
    let _ = noted(&json!({}));
    if case_id == "shown" {
        met(MEMBER);
    }
    "ended"
}

#[utoipa::path(get, path = "/v1/counts", responses((status = 200)))]
async fn counts(_: Caller<Staff>) -> &'static str {
    "2"
}

/// Whatever staff are answered is on record once: by the handler that says more of it, or by the door.
#[tokio::test]
// A route's own path.
#[allow(clippy::literal_string_with_formatting_args)]
async fn staff_are_answered_once_it_is_on_record() -> anyhow::Result<()> {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let service = |log: Option<Arc<Mutex<Vec<Look>>>>| {
        let mut identities = identities();
        identities.looks = Some(Arc::new(TestLooks(log)));
        Api::new()
            .route(Staff::any(), routes!(cases))
            .route(Staff::any(), routes!(case))
            .route(Staff::any(), routes!(end_case))
            .route(Staff::any().unrecorded("a number alone"), routes!(counts))
            .router(&App { word: "hello" }, identities, Limits::default())
    };
    let open = service(Some(kept.clone()))?;
    for (path, status) in [
        ("/v1/cases", 200),
        ("/v1/cases/one", 200),
        ("/v1/cases/gone", 500),
        ("/v1/counts", 200),
    ] {
        let answer = get(&open, path, Some("reviewer")).await?;
        assert_eq!(answer.status().as_u16(), status, "{path}");
        if path == "/v1/cases/one" {
            let answer: Value = serde_json::from_str(&text(answer).await?)?;
            assert_eq!(answer, json!({ "case_id": "one", "note": "synthetic" }));
        }
    }
    for case_id in ["one", "shown"] {
        let end = Request::post(format!("/v1/cases/{case_id}/end"))
            .header("authorization", "Bearer reviewer")
            .header("idempotency-key", Uuid::now_v7().to_string());
        let ended = ask(&open, end.body(Body::empty())?).await?;
        assert_eq!(ended.status(), StatusCode::OK);
    }
    let unnamed = Request::post("/v1/cases/one/end").header("authorization", "Bearer reviewer");
    let unnamed = ask(&open, unnamed.body(Body::empty())?).await?;
    assert_eq!(
        problem(unnamed, 400).await?["code"],
        "bad_idempotency_key",
        "a person's write names itself"
    );
    assert_eq!(get(&open, "/v1/cases", None).await?.status(), 401);

    let said: Vec<Value> = kept
        .lock()
        .map_err(|_| anyhow::anyhow!("a test failed"))?
        .iter()
        .map(|look| {
            assert_eq!(look.members, BTreeSet::from([MEMBER]));
            json!([look.staff, look.route, look.path, look.seen, look.listed()])
        })
        .collect();
    assert_eq!(
        said,
        [
            json!(["reviewer", "GET /v1/cases", [], { "case_id": ["a", "b"] }, true]),
            json!([
                "reviewer",
                "GET /v1/cases/{case_id}",
                [["case_id", "one"]],
                {},
                false
            ]),
            json!([
                "reviewer",
                "POST /v1/cases/{case_id}/end",
                [["case_id", "shown"]],
                {},
                false
            ]),
        ]
    );

    // What cannot be put on record is not shown.
    let shut = get(&service(None)?, "/v1/cases", Some("reviewer")).await?;
    assert_eq!(problem(shut, 500).await?["code"], "internal");
    Ok(())
}

#[tokio::test]
async fn every_failure_is_a_problem_that_does_not_say_why() -> anyhow::Result<()> {
    let service = service(Limits::default())?;
    for (path, status, code) in [
        ("/v1/broken", 500, "internal"),
        ("/v1/panics", 500, "internal"),
        ("/v1/slow", 504, "timeout"),
        ("/v1/nowhere", 404, "no_such_path"),
    ] {
        let body = problem(get(&service, path, None).await?, status).await?;
        assert_eq!(body["code"], code);
        assert!(!body.to_string().contains("synthetic"));
    }
    let wrong_method = Request::delete("/v1/word").body(Body::empty())?;
    let body = problem(ask(&service, wrong_method).await?, 405).await?;
    assert_eq!(body["code"], "no_such_method");
    Ok(())
}

#[tokio::test]
async fn what_does_not_read_names_the_field_and_never_the_value() -> anyhow::Result<()> {
    let service = service(Limits {
        body_bytes: 100,
        ..Limits::default()
    })?;
    let post = |query: &str, body: &str| {
        Request::post(format!("/v1/word?{query}"))
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
    };
    let secret = r#"{"inner":{"count":"010-synthetic"}}"#;
    let body = problem(ask(&service, post("limit=1", secret)?).await?, 422).await?;
    assert_eq!(body["code"], "bad_body");
    assert_eq!(body["violations"][0]["field"], "inner.count");
    assert!(!body.to_string().contains("010"));

    let body = problem(ask(&service, post("limit=1", "{")?).await?, 400).await?;
    assert_eq!(body["code"], "bad_body");
    assert_eq!(body.get("violations"), None);

    let long = format!(r#"{{"inner":{{"count":1}},"more":"{}"}}"#, "x".repeat(100));
    let body = problem(ask(&service, post("limit=1", &long)?).await?, 413).await?;
    assert_eq!(body["code"], "bad_body");

    let body = problem(ask(&service, post("limit=many", "{}")?).await?, 400).await?;
    assert_eq!(body["code"], "bad_query");
    assert!(!body.to_string().contains("many"));
    Ok(())
}

#[tokio::test]
async fn one_more_request_than_the_limit_is_turned_away() -> anyhow::Result<()> {
    let service = service(Limits {
        at_once: 1,
        ..Limits::default()
    })?;
    let (first, second) = tokio::join!(
        get(&service, "/v1/slow", None),
        get(&service, "/v1/word", None)
    );
    assert_eq!(first?.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(problem(second?, 503).await?["code"], "busy");
    assert_eq!(
        get(&service, "/v1/word", None).await?.status(),
        StatusCode::OK
    );
    let full = service_full()?;
    assert_eq!(get(&full, "/healthz", None).await?.status(), StatusCode::OK);
    Ok(())
}

fn service_full() -> anyhow::Result<Router> {
    service(Limits {
        at_once: 0,
        ..Limits::default()
    })
}

#[tokio::test]
async fn the_edges_number_is_believed_before_a_callers() -> anyhow::Result<()> {
    let service = service(Limits::default())?;
    let numbered = |headers: &[(&str, &str)]| {
        let mut request = Request::get("/v1/word");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.body(Body::empty())
    };
    for (headers, number) in [
        (
            &[("x-request-id", "mine"), ("cf-ray", "ray-ICN")][..],
            "ray-ICN",
        ),
        (
            &[("x-request-id", "mine"), ("x-amz-cf-id", "cf_1==")][..],
            "cf_1==",
        ),
        (&[("x-request-id", "mine")][..], "mine"),
    ] {
        let response = ask(&service, numbered(headers)?).await?;
        assert_eq!(response.headers()["x-request-id"], number);
        assert_eq!(text(response).await?, format!("hello {number}"));
    }
    for made_up in ["has a space", &"x".repeat(65)] {
        let response = ask(&service, numbered(&[("x-request-id", made_up)])?).await?;
        Uuid::parse_str(response.headers()["x-request-id"].to_str()?)?;
    }
    Ok(())
}

#[test]
fn the_document_says_who_may_call_and_what_a_refusal_is() -> anyhow::Result<()> {
    let document = serde_json::to_value(api().openapi(At::Edge))?;
    assert_eq!(document["servers"][0]["url"], "https://api.perfectory.io");
    let operation = |path: &str| &document["paths"][path]["get"];
    assert_eq!(operation("/v1/word")["security"], json!([{}]));
    assert_eq!(operation("/v1/word")["x-public-because"], "a test's route");
    assert_eq!(
        operation("/v1/me")["security"],
        json!([{"memberToken": []}])
    );
    assert_eq!(
        operation("/v1/goods")["security"],
        json!([{}, {"memberToken": []}])
    );
    assert_eq!(
        operation("/v1/reviews")["security"],
        json!([{"staffToken": ["reviewer"]}])
    );
    let silent =
        Api::<App>::new().route(Staff::any().unrecorded("a number alone"), routes!(counts));
    let silent = serde_json::to_value(silent.openapi(At::Edge))?;
    assert_eq!(
        silent["paths"]["/v1/counts"]["get"]["x-unrecorded-because"],
        "a number alone"
    );
    assert_eq!(
        operation("/v1/inside")["security"],
        json!([{"serviceSecret": ["web"]}])
    );
    assert_eq!(
        operation("/v1/me")["responses"]["default"]["content"]["application/problem+json"]
            ["schema"]["$ref"],
        "#/components/schemas/Problem"
    );
    assert!(document["components"]["schemas"]["Violation"].is_object());
    Ok(())
}

/// A service publishes one document an area and serves them all: the routes come together, the documents stay apart.
#[tokio::test]
async fn routes_beside_others_are_served_and_stay_out_of_their_document() -> anyhow::Result<()> {
    let both = Api::<App>::new()
        .route(ANYONE, routes!(slow))
        .beside(Api::new().route(ANYONE, routes!(panics)));
    let document = serde_json::to_value(both.openapi(At::Console))?;
    assert!(document["paths"]["/v1/slow"].is_object());
    assert!(document["paths"]["/v1/panics"].is_null());
    let both = api().beside(Api::new().route(Member, routes!(beside)));
    let service = both.router(&App { word: "hello" }, identities(), Limits::default())?;
    assert_eq!(
        get(&service, "/v1/login", Some("member")).await?.status(),
        StatusCode::OK
    );
    assert_eq!(
        get(&service, "/v1/beside", Some("member")).await?.status(),
        StatusCode::OK
    );
    // Its own door came with it.
    let refused = get(&service, "/v1/beside", None).await?;
    assert_eq!(problem(refused, 401).await?["code"], "signed_out");
    Ok(())
}

#[test]
fn a_health_check_asks_the_process_alone_and_takes_only_200() -> anyhow::Result<()> {
    for (status, expected) in [("200 OK", true), ("503 Service Unavailable", false)] {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let server = std::thread::spawn(move || -> std::io::Result<String> {
            let (stream, _) = listener.accept()?;
            let mut lines = BufReader::new(&stream).lines();
            let asked = lines.next().transpose()?.unwrap_or_default();
            while lines
                .next()
                .transpose()?
                .is_some_and(|line| !line.is_empty())
            {}
            write!(&stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n")?;
            Ok(asked)
        });
        // A service that listens on every address is asked on its loopback.
        let healthy = service_shell::healthy(&format!("0.0.0.0:{port}"));
        let asked = server
            .join()
            .map_err(|_| anyhow::anyhow!("the server panicked"))??;
        assert_eq!(asked, "GET /healthz HTTP/1.0");
        assert_eq!(healthy.is_ok(), expected, "{status}: {healthy:?}");
    }
    Ok(())
}
