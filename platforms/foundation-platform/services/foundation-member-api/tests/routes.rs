//! The whole router by address, on the migrated store with a stand-in token issuer: no route answers a caller who names
//! no one but the few the public reads, a route of our own services' takes the one service's secret alone, and a member
//! suspended or a staff member without the role is refused at the next request.

mod shared;

use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use anyhow::Context as _;
use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use foundation_disposable_database::{
    issuer::{issuer, token},
    login, run_in_production_database, TestResult,
};
use foundation_identity_token::IdentityTokenVerifier;
use foundation_member_api::{
    business::{Asked, BusinessRegistry, Registered},
    certificate::{Line, TextReader},
    erasure::{ErasureLedger, Record, Step},
    link::ZitadelLogins,
    openapi_document, paper_check,
    papers::{self, open, Area, PaperStore},
    roster::PgRealEstateBrokerRoster,
    router, schema,
    sign_in::{SignIn, ZitadelDirectory},
    vault::Vault,
    zitadel::Api,
    ActingMembers, AppState, MemberKind, NewContact, NewMember, Queries, GONGZZANG, LISTING,
};
use serde_json::{json, Value};
use service_shell::Identities;
use shared::{MemoryPapers, NoReader, Reads, Sheet};
use sqlx::{postgres::PgPoolOptions, PgPool};
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const MEMBERS: &str = "member-project";
const STAFF: &str = "staff-project";
const ORGANIZATION: &str = "members-organization";
const GONGZZANG_SECRET: &str = "a synthetic secret of the product's API";
const LISTING_SECRET: &str = "a synthetic secret of the listing service";

/// What answers a caller who names no one, and why. Every other route of the router refuses them.
const PUBLIC: [(&str, &str); 5] = [
    ("/healthz", "the load balancer's and the deployment's check"),
    ("/v1/brokerages/{brokerage_id}", "an office's public page"),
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

/// What these requests never reach: every one that does fails.
struct Unused;

#[async_trait]
impl Vault for Unused {
    async fn seal(&self, _: Uuid, _: &str, _: Uuid, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("unused")
    }
    async fn open(&self, _: Uuid, _: &str, _: Uuid, _: &[u8]) -> anyhow::Result<String> {
        anyhow::bail!("unused")
    }
    async fn lookup(&self, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("unused")
    }
    async fn identity(&self, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("unused")
    }
}

#[async_trait]
impl ErasureLedger for Unused {
    async fn newest(&self, _: Uuid) -> anyhow::Result<Option<Record>> {
        anyhow::bail!("unused")
    }
    async fn append(&self, _: Uuid, _: u32, _: Step) -> anyhow::Result<()> {
        anyhow::bail!("unused")
    }
}

/// What the service asks beyond its store (S3, KMS, Textract), each finding the pool's connection free: a request that
/// holds it while it waits for them keeps every other from the store.
#[derive(Clone)]
struct Beyond(PgPool, Arc<MemoryPapers>);

/// A photo like no other, `side` pixels each way.
fn photo(side: u32) -> TestResult<Vec<u8>> {
    Ok(open::jpeg(&image::RgbImage::new(side, side))?)
}

/// How many pixels each way the photo they fail on is.
const FAILS: u32 = 9;

fn fails(photo: &[u8]) -> bool {
    foundation_media_originals::dimensions(photo) == Some((FAILS, FAILS))
}

impl Beyond {
    async fn asked(&self) -> anyhow::Result<()> {
        tokio::time::timeout(Duration::from_secs(5), self.0.acquire())
            .await
            .context("the store's connection is held while others are waited for")??;
        Ok(())
    }
}

#[async_trait]
impl Vault for Beyond {
    async fn seal(&self, _: Uuid, _: &str, _: Uuid, value: &str) -> anyhow::Result<Vec<u8>> {
        self.asked().await?;
        Ok(value.as_bytes().to_vec())
    }
    async fn open(&self, _: Uuid, _: &str, _: Uuid, sealed: &[u8]) -> anyhow::Result<String> {
        self.asked().await?;
        Ok(String::from_utf8(sealed.to_vec())?)
    }
    async fn lookup(&self, phone: &str) -> anyhow::Result<Vec<u8>> {
        self.asked().await?;
        Ok(phone.as_bytes().to_vec())
    }
    async fn identity(&self, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("unused")
    }
}

#[async_trait]
impl PaperStore for Beyond {
    async fn put(&self, area: Area, member: Uuid, name: &str, body: Vec<u8>) -> anyhow::Result<()> {
        anyhow::ensure!(!fails(&body), "synthetic");
        self.asked().await?;
        self.1.put(area, member, name, body).await
    }
    async fn get(&self, area: Area, member: Uuid, name: &str) -> anyhow::Result<Option<Vec<u8>>> {
        self.asked().await?;
        self.1.get(area, member, name).await
    }
    async fn delete(&self, area: Area, member: Uuid, name: Option<&str>) -> anyhow::Result<()> {
        self.asked().await?;
        self.1.delete(area, member, name).await
    }
    async fn view_url(
        &self,
        area: Area,
        member: Uuid,
        name: &str,
        lasts: Duration,
    ) -> anyhow::Result<String> {
        self.asked().await?;
        self.1.view_url(area, member, name, lasts).await
    }
}

#[async_trait]
impl TextReader for Beyond {
    async fn lines(&self, page: &[u8]) -> anyhow::Result<Option<Vec<Line>>> {
        anyhow::ensure!(!fails(page), "synthetic");
        self.asked().await?;
        Ok(Some(Vec::new()))
    }
}

/// The service on `pool`: its tokens are `issuer`'s, its sign-in directory `zitadel`.
fn service(pool: PgPool, issuer: &str, zitadel: &str) -> TestResult<Router> {
    let (state, identities) = parts(pool, issuer, zitadel)?;
    Ok(router(&state, identities)?)
}

/// What [`service`] is made of.
fn parts(pool: PgPool, issuer: &str, zitadel: &str) -> TestResult<(AppState, Identities)> {
    let verifier = |audience: &str| {
        IdentityTokenVerifier::new(
            issuer,
            audience,
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .map_err(|error| error.to_string())
    };
    let api = || {
        Api::new(
            zitadel.to_owned(),
            "id.example.invalid".into(),
            "synthetic".into(),
        )
    };
    let roster = Arc::new(PgRealEstateBrokerRoster::new(pool.clone()));
    let queries = Arc::new(Queries::from_contract(&schema()?)?);
    let identities = Identities {
        member_tokens: Some(Arc::new(verifier(MEMBERS)?)),
        staff_tokens: Some(Arc::new(verifier(STAFF)?)),
        members: Some(Arc::new(ActingMembers {
            pool: pool.clone(),
            queries: queries.clone(),
        })),
        services: [
            (GONGZZANG, GONGZZANG_SECRET.to_owned()),
            (LISTING, LISTING_SECRET.to_owned()),
        ]
        .into(),
    };
    let state = AppState {
        pool: pool.clone(),
        queries,
        broker: VerifyRealEstateBroker::new(roster, None),
        identity: None,
        logins: Some(Arc::new(ZitadelLogins::new(api()?, ORGANIZATION.into()))),
        vault: Arc::new(Unused),
        ledger: Arc::new(Unused),
        registry: None,
        standing: None,
        papers: Arc::new(shared::papers(
            Arc::new(MemoryPapers::default()),
            Arc::new(NoReader),
        )),
        synthetic: Arc::default(),
        sign_in: Some(Arc::new(SignIn::new(
            Arc::new(ZitadelDirectory::new(api()?)),
            Arc::new(pool),
            ORGANIZATION.into(),
            Vec::new(),
            Vec::new(),
        ))),
        mailbox: None,
    };
    Ok((state, identities))
}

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
    let app = service(pool, &issuer.uri(), &issuer.uri())?;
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

/// The status and body `token`'s holder gets for `method` of `path`.
async fn ask(
    app: &Router,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> TestResult<(StatusCode, Value)> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))?;
    let answer = app.clone().oneshot(request).await?;
    let status = answer.status();
    let body = to_bytes(answer.into_body(), 1 << 20).await?;
    Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// A synthetic member who signs in as `sub`, left when `left`.
async fn member(pool: &PgPool, sub: &str, left: bool) -> TestResult<Uuid> {
    let member_id = Uuid::now_v7();
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, left_at) \
         VALUES ($1, 1, 'person', CASE WHEN $2 THEN now() END)",
    )
    .bind(member_id)
    .bind(left)
    .execute(pool)
    .await?;
    Ok(member_id)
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
        let app = service(pool.clone(), &issuer.uri(), &zitadel.uri())?;
        let member_id = member(&admin, "member-sub", false).await?;
        let left = member(&admin, "left-sub", true).await?;
        let theirs = token(&issuer.uri(), MEMBERS, "member-sub", &[])?;
        let staff = token(&issuer.uri(), STAFF, "staff-sub", &["Operator"])?;
        // The same staff member's token once the role was taken: Zitadel's next one names none.
        let former = token(&issuer.uri(), STAFF, "staff-sub", &[])?;
        let me = "/v1/members/me/id";
        let suspension = format!("/v1/staff/members/{member_id}/suspension");
        let decision = |suspended| Some(json!({ "suspended": suspended, "reason": "합성 까닭" }));

        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, StatusCode::OK);
        // No agency is set up here, and a screen hears so before anyone starts: signed up or not.
        for terms in ["/v1/consents/actions/membership", "/v1/members/me/consents/actions/membership"] {
            let (status, terms) = ask(&app, Method::GET, terms, &theirs, None).await?;
            assert_eq!((status, &terms["identity_ready"]), (StatusCode::OK, &json!(false)));
        }
        for refused in [&former, &theirs] {
            let (status, _) = ask(&app, Method::POST, &suspension, refused, decision(true)).await?;
            assert!(matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED), "{status}");
        }
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, StatusCode::OK);

        let (status, now) = ask(&app, Method::POST, &suspension, &staff, decision(true)).await?;
        assert_eq!((status, now), (StatusCode::OK, json!({ "member_id": member_id, "suspended": true })));
        for path in [me, "/v1/members/me", "/v1/members/me/brokerages", "/v1/members/me/businesses"] {
            assert_eq!(ask(&app, Method::GET, path, &theirs, None).await?.0, StatusCode::NOT_FOUND, "{path}");
        }

        assert_eq!(ask(&app, Method::POST, &suspension, &staff, decision(false)).await?.0, StatusCode::OK);
        assert_eq!(ask(&app, Method::POST, &suspension, &staff, decision(false)).await?.0, StatusCode::OK);
        assert_eq!(ask(&app, Method::GET, me, &theirs, None).await?.0, StatusCode::OK);
        let gone = format!("/v1/staff/members/{left}/suspension");
        assert_eq!(ask(&app, Method::POST, &gone, &staff, decision(true)).await?.0, StatusCode::NOT_FOUND);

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

/// `token`'s holder sends `photo` to `path`.
async fn send(
    app: &Router,
    path: &str,
    token: &str,
    photo: Vec<u8>,
) -> TestResult<(StatusCode, Value)> {
    let request = Request::post(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "image/png")
        .body(Body::from(photo))?;
    let answer = app.clone().oneshot(request).await?;
    let status = answer.status();
    let body = to_bytes(answer.into_body(), 1 << 20).await?;
    Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// `member_id`'s document of `kind` whose page `page` waits for staff: its id.
async fn waiting_paper(
    pool: &PgPool,
    store: &MemoryPapers,
    member_id: Uuid,
    kind: &str,
    page: Vec<u8>,
) -> TestResult<Uuid> {
    let document_id = Uuid::now_v7();
    let object = format!("business-documents/{document_id}");
    sqlx::query(
        "INSERT INTO member.broker_document (document_id, member_id, document_type, object_key, sha256, media_type, bytes) \
         VALUES ($1, $2, $3, $4, encode(sha256(convert_to($4, 'UTF8')), 'hex'), 'image/png', 1)",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(kind)
    .bind(&object)
    .execute(pool)
    .await?;
    sqlx::query("INSERT INTO member.paper_masking (masking_id, document_id, pages, waits_for) VALUES ($1, $1, 1, 'unread')")
        .bind(document_id)
        .execute(pool)
        .await?;
    store
        .put(Area::Waiting, member_id, &format!("{object}/1.jpg"), page)
        .await?;
    Ok(document_id)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_synthetic_papers_go_a_members_way_and_are_looked_at_again() -> TestResult {
    run_in_production_database("member_paper_check", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let issuer = issuer().await;
        let (mut state, _) = parts(pool.clone(), &issuer.uri(), &issuer.uri())?;
        state.papers = Arc::new(shared::papers(
            Arc::new(MemoryPapers::default()),
            // It refuses every page, so each paper waits for staff at once.
            Arc::new(Reads(Vec::new())),
        ));
        state.synthetic = Arc::new([("load-sub".to_owned(), "load".to_owned())].into());
        let painting = tokio::spawn(foundation_member_api::papers::mask_arrived(state.clone()));
        let reports = paper_check::check(&state).await?;
        painting.abort();
        let seen: Vec<_> = reports
            .iter()
            .map(|one| {
                (
                    one.pages,
                    one.waits_for.as_deref(),
                    one.pages_read_again,
                    one.original_left,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (1, Some("unread"), 0, false),
                (3, Some("unread"), 0, false),
                (1, Some("unread"), 0, false)
            ],
            "{reports:?}"
        );
        Ok(())
    })
    .await
}

/// A reader that finds a corporation's certificate on every page.
struct ReadsACertificate;

#[async_trait]
impl TextReader for ReadsACertificate {
    async fn lines(&self, _: &[u8]) -> anyhow::Result<Option<Vec<Line>>> {
        let line = |text: &str| Line {
            text: text.to_owned(),
            confidence: 99.0,
            ..Line::default()
        };
        Ok(Some(
            [
                "등록번호 : 000-00-00001",
                "법인명(단체명) : 주식회사합성",
                "대표자 : 합성대표",
                "개업연월일 : 2025년 03월 04일",
                "법인등록번호 : 110111-0123456",
                "사업장 소재지 : 예시도 예시시 예시로 1",
                "사업의 종류 : 업태 제조업 종목 합성부품",
            ]
            .map(line)
            .into(),
        ))
    }
}

/// A tax office that holds no business, or does not answer: how often it was asked, a call's rows as one.
#[derive(Default)]
struct HoldsNone {
    silent: AtomicBool,
    asked: AtomicUsize,
}

#[async_trait]
impl BusinessRegistry for HoldsNone {
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered> {
        let mut found = self.validate_each(std::slice::from_ref(asked)).await?;
        found.pop().ok_or_else(|| anyhow::anyhow!("no row"))
    }

    async fn validate_each(&self, rows: &[Asked<'_>]) -> anyhow::Result<Vec<Registered>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        anyhow::ensure!(!self.silent.load(Ordering::SeqCst), "synthetic");
        anyhow::ensure!(rows
            .iter()
            .all(|asked| (asked.business_no, asked.name) == ("0000000001", "합성대표")));
        anyhow::ensure!(rows.iter().any(|asked| asked.corp_no == "1101110123456"));
        Ok(rows.iter().map(|_| Registered::NoMatch).collect())
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_synthetic_claim_is_refused_by_the_tax_office_and_starts_do_not_add_up() -> TestResult {
    run_in_production_database("member_claim_check", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let issuer = issuer().await;
        let (mut state, _) = parts(pool.clone(), &issuer.uri(), &issuer.uri())?;
        let office = Arc::new(HoldsNone::default());
        state.papers = Arc::new(shared::papers(
            Arc::new(MemoryPapers::default()),
            Arc::new(ReadsACertificate),
        ));
        state.vault = Arc::new(Plain);
        state.registry = Some(office.clone());
        state.synthetic = Arc::new([("load-sub".to_owned(), "load".to_owned())].into());
        let none = Vec::<&str>::new();
        assert_eq!(paper_check::read_afresh(&state).await?, (none.clone(), none));
        office.silent.store(true, Ordering::SeqCst);
        assert_eq!(paper_check::claim(&state).await?, "tax_office_no_answer");
        office.silent.store(false, Ordering::SeqCst);
        let a_day = schema()?["x-member"]["claims"]["failures_per_day"]
            .as_i64()
            .ok_or("no limit")?;
        for _ in 0..a_day {
            assert_eq!(paper_check::claim(&state).await?, "no_match");
        }
        let asked = office.asked.load(Ordering::SeqCst);
        assert_eq!(paper_check::claim(&state).await?, "too_many_today");
        assert_eq!(office.asked.load(Ordering::SeqCst), asked, "it is asked no more that day");
        // One certificate however often the service starts, and no claim for staff to see.
        let kept: (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM member.business_certificate), (SELECT count(*) FROM member.business_claim)",
        )
        .fetch_one(&admin)
        .await?;
        assert_eq!(kept, (1, 0));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_paint_the_paper_left_to_them_and_until_then_nothing_is_decided_on_it() -> TestResult
{
    run_in_production_database("member_paper_review", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let issuer = issuer().await;
        let (mut state, identities) = parts(pool.clone(), &issuer.uri(), &issuer.uri())?;
        let store = Arc::new(MemoryPapers::default());
        state.papers = Arc::new(shared::papers(store.clone(), Arc::new(NoReader)));
        let app = router(&state, identities)?;
        let staff = token(&issuer.uri(), STAFF, "staff-sub", &["BrokerVerifier"])?;
        let member_id = member(&admin, "member-sub", false).await?;
        let left = member(&admin, "left-sub", true).await?;
        let page = Sheet::new(300, &["700101-1234567"]).photo()?;
        let deed = waiting_paper(&admin, &store, member_id, "title_deed", page.clone()).await?;
        let mut agents = Vec::new();
        for kind in ["power_of_attorney", "seal_certificate"] {
            agents.push(waiting_paper(&admin, &store, member_id, kind, page.clone()).await?);
        }
        let theirs = waiting_paper(&admin, &store, left, "title_deed", page).await?;
        let listing = Uuid::now_v7();
        sqlx::query("INSERT INTO member.listing_document (document_id, listing_id) VALUES ($1, $2)")
            .bind(deed)
            .bind(listing)
            .execute(&admin)
            .await?;
        let claim = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.business_claim (claim_id, member_id, business_no, trade_name, start_date, address, power_of_attorney, seal_certificate) \
             VALUES ($1, $2, '9999900001', '합성', '2020-01-01', '합성 주소', $3, $4)",
        )
        .bind(claim)
        .bind(member_id)
        .bind(agents[0])
        .bind(agents[1])
        .execute(&admin)
        .await?;
        sqlx::query("INSERT INTO member.business_claim_decision (claim_id, outcome) VALUES ($1, 'delegated')")
            .bind(claim)
            .execute(&admin)
            .await?;

        let (status, seen) = ask(&app, Method::GET, "/v1/staff/papers", &staff, None).await?;
        let ids: Vec<&Value> = seen.as_array().ok_or("no papers")?.iter().map(|one| &one["paper_id"]).collect();
        assert_eq!((status, ids), (StatusCode::OK, vec![&json!(deed), &json!(agents[0]), &json!(agents[1])]), "{seen}");
        assert_eq!((&seen[0]["masking"], &seen[0]["waits_for"]), (&json!("waiting"), &json!("unread")));

        let ours = format!("/v1/listings/{listing}/ownership/opened?since=2020-01-01T00:00:00Z");
        let decision = format!("/v1/staff/business-requests/{claim}/decision");
        let refuse = json!({ "approve": false, "evidence": "합성 메모" });
        assert_eq!(ask(&app, Method::GET, &ours, LISTING_SECRET, None).await?.1["unpainted"], true);
        let (status, told) = ask(&app, Method::POST, &decision, &staff, Some(refuse.clone())).await?;
        assert_eq!((status, &told["code"]), (StatusCode::CONFLICT, &json!("paper_unpainted")));

        let mask = |paper: Uuid| format!("/v1/staff/papers/{paper}/mask");
        let whole = json!({ "page": 1, "left": 0.0, "top": 0.0, "width": 0.5, "height": 1.0 });
        for (field, wrong) in [("page", json!(2)), ("page", json!(0)), ("left", json!(-0.1)), ("height", json!(0.0)), ("width", json!(1.5))] {
            let mut one = whole.clone();
            one[field] = wrong;
            let (status, told) = ask(&app, Method::POST, &mask(deed), &staff, Some(json!({ "boxes": [one] }))).await?;
            assert_eq!((status, &told["code"]), (StatusCode::UNPROCESSABLE_ENTITY, &json!("paper_boxes")), "{field}");
        }
        for nobodys in [theirs, Uuid::now_v7()] {
            let (status, _) = ask(&app, Method::POST, &mask(nobodys), &staff, Some(json!({ "boxes": [] }))).await?;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
        let (status, told) = ask(&app, Method::POST, &mask(deed), &staff, Some(json!({ "boxes": [whole] }))).await?;
        assert_eq!(status, StatusCode::NO_CONTENT, "{told}");
        // The painted page alone is kept, and a second painting is over the first.
        let name = format!("business-documents/{deed}/1.jpg");
        assert_eq!(store.get(Area::Waiting, member_id, &name).await?, None);
        let right = json!({ "page": 1, "left": 0.5, "top": 0.0, "width": 0.5, "height": 1.0 });
        for (boxes, black) in [(None, false), (Some(json!({ "boxes": [right] })), true)] {
            if let Some(boxes) = boxes {
                assert_eq!(ask(&app, Method::POST, &mask(deed), &staff, Some(boxes)).await?.0, StatusCode::NO_CONTENT);
            }
            let kept = open::pixels(&store.get(Area::Kept, member_id, &name).await?.ok_or("no page")?)?;
            assert!(kept.get_pixel(kept.width() / 4, 5).0[0] < 32);
            assert_eq!(kept.get_pixel(kept.width() * 3 / 4, 5).0[0] < 32, black);
        }
        assert_eq!(ask(&app, Method::GET, &ours, LISTING_SECRET, None).await?.1["unpainted"], false);
        // Nothing to paint is said with no box.
        for paper in agents {
            assert_eq!(ask(&app, Method::POST, &mask(paper), &staff, Some(json!({ "boxes": [] }))).await?.0, StatusCode::NO_CONTENT);
        }
        assert_eq!(ask(&app, Method::GET, "/v1/staff/papers", &staff, None).await?.1, json!([]));
        assert_eq!(store.names(Area::Waiting).len(), 1, "the paper of the one who left goes with them");
        assert_eq!(ask(&app, Method::POST, &decision, &staff, Some(refuse.clone())).await?.0, StatusCode::NO_CONTENT);
        Ok(())
    })
    .await
}

/// A vault whose sealed name is the name itself; one that is no text does not open.
struct Plain;

#[async_trait]
impl Vault for Plain {
    async fn seal(&self, _: Uuid, _: &str, _: Uuid, value: &str) -> anyhow::Result<Vec<u8>> {
        Ok(value.as_bytes().to_vec())
    }
    async fn open(&self, _: Uuid, _: &str, _: Uuid, sealed: &[u8]) -> anyhow::Result<String> {
        Ok(std::str::from_utf8(sealed)?.to_owned())
    }
    async fn lookup(&self, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("unused")
    }
    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>> {
        let mut hmac = vec![0_u8; 32];
        for (at, byte) in ci.bytes().enumerate() {
            hmac[at % 32] ^= byte;
        }
        Ok(hmac)
    }
}

/// A contact of `member_id` whose sealed name is `name`.
async fn named(pool: &PgPool, member_id: Uuid, name: &[u8]) -> TestResult {
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup) \
         VALUES ($1, 1, $1, $2, 'x', 'x', 'lookup:01000000000')",
    )
    .bind(member_id)
    .bind(name)
    .execute(pool)
    .await?;
    sqlx::query("INSERT INTO member.member_version (member_id, version, kind, contact_id) VALUES ($1, 2, 'person', $1)")
        .bind(member_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn staff_find_every_paper_one_no_request_uses_and_one_that_was_never_read() -> TestResult {
    run_in_production_database("member_staff_documents", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let issuer = issuer().await;
        let (mut state, identities) = parts(pool.clone(), &issuer.uri(), &issuer.uri())?;
        let store = Arc::new(MemoryPapers::default());
        state.papers = Arc::new(shared::papers(store.clone(), Arc::new(NoReader)));
        state.vault = Arc::new(Plain);
        let app = router(&state, identities)?;
        let staff = token(&issuer.uri(), STAFF, "staff-sub", &["BrokerVerifier"])?;
        let member_id = member(&admin, "member-sub", false).await?;
        named(&admin, member_id, "합성 회원".as_bytes()).await?;
        let unopened = member(&admin, "unopened-sub", false).await?;
        named(&admin, unopened, &[0xff]).await?;
        let left = member(&admin, "left-sub", true).await?;
        let page = Sheet::new(300, &["700101-1234567"]).photo()?;
        waiting_paper(&admin, &store, left, "title_deed", page.clone()).await?;
        let seal = waiting_paper(&admin, &store, unopened, "seal_certificate", page.clone()).await?;
        // A mandate whose numbers are painted: nothing else is read of it, so it asks for no look.
        let mandate = waiting_paper(&admin, &store, member_id, "power_of_attorney", page).await?;
        sqlx::query("UPDATE member.paper_masking SET waits_for = NULL WHERE masking_id = $1")
            .bind(mandate)
            .execute(&admin)
            .await?;
        // A certificate no request names, read whole; a deed no reading came to in its hour, and one just sent.
        let certificate = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.business_certificate (certificate_id, member_id, object_key, sha256, media_type, bytes, \
                 business_no, trade_name, start_date, address, evidence) \
             VALUES ($1, $2, 'certificates/x', repeat('a', 64), 'image/png', 1, '9999900001', '합성 상호', '2020-01-01', '합성 주소', $3)",
        )
        .bind(certificate)
        .bind(member_id)
        .bind(json!([{ "field": "trade_name", "text": "합성 상호", "confidence": 91.5, "page": 1, "left": 0.1, "top": 0.2, "width": 0.3, "height": 0.1 }]))
        .execute(&admin)
        .await?;
        let mut deeds = Vec::new();
        for hours in [2, 0] {
            let deed = Uuid::now_v7();
            deeds.push(deed);
            sqlx::query(
                "INSERT INTO member.broker_document (document_id, member_id, document_type, object_key, sha256, media_type, bytes, recorded_at) \
                 VALUES ($1, $2, 'title_deed', $3, encode(sha256(convert_to($3, 'UTF8')), 'hex'), 'image/png', 1, now() - $4 * interval '1 hour')",
            )
            .bind(deed)
            .bind(member_id)
            .bind(format!("business-documents/{deed}"))
            .bind(hours)
            .execute(&admin)
            .await?;
        }

        let list = "/v1/staff/documents";
        let (status, seen) = ask(&app, Method::GET, &format!("{list}?show=all"), &staff, None).await?;
        let rows = seen["items"].as_array().ok_or("no papers")?;
        let told: Vec<Value> = rows
            .iter()
            .map(|row| json!([row["document_id"], row["member_name"], row["state"], row["reason"], row["masking"]]))
            .collect();
        let name = "합성 회원";
        assert_eq!(
            (status, told),
            (
                StatusCode::OK,
                vec![
                    json!([deeds[1], name, "waiting", null, "running"]),
                    json!([deeds[0], name, "failed", "no_answer", "running"]),
                    json!([certificate, name, "read", null, "running"]),
                    json!([mandate, name, "read", null, "done"]),
                    json!([seal, null, "failed", "refused", "waiting"]),
                ]
            ),
            "{seen}"
        );
        assert!(!seen.to_string().contains("합성 상호"), "no value read of a paper is in the list");
        assert_eq!((&seen["attention"], &seen["next_page_token"]), (&json!(2), &json!(null)));

        // The count is of the very rows staff are to look at, a page at a time.
        let (_, first) = ask(&app, Method::GET, &format!("{list}?page_size=1"), &staff, None).await?;
        assert_eq!((&first["attention"], &first["items"][0]["document_id"]), (&json!(2), &json!(deeds[0])));
        let next = first["next_page_token"].as_str().ok_or("no next page")?;
        let (_, second) = ask(&app, Method::GET, &format!("{list}?page_size=1&page_token={next}"), &staff, None).await?;
        assert_eq!((&second["items"][0]["document_id"], &second["next_page_token"]), (&json!(seal), &json!(null)));
        assert_eq!((&second["attention"], &second["last_30_days"]), (&json!(null), &json!(null)));

        let (status, one) = ask(&app, Method::GET, &format!("{list}/{certificate}"), &staff, None).await?;
        assert_eq!((status, &one["member_name"], &one["pages"]), (StatusCode::OK, &json!(name), &json!([])), "{one}");
        let fields = one["fields"].as_array().ok_or("no fields")?;
        assert_eq!(fields[1]["text"], "합성 상호");
        assert_eq!(fields[1]["region"]["page"], 1);
        assert_eq!((&fields[0]["field"], &fields[0]["read"]), (&json!("registration_number"), &json!(false)));
        let (status, _) = ask(&app, Method::GET, &format!("{list}/{}", Uuid::now_v7()), &staff, None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let nobody = token(&issuer.uri(), STAFF, "other-sub", &[])?;
        assert_eq!(ask(&app, Method::GET, list, &nobody, None).await?.0, StatusCode::FORBIDDEN);

        let looks: Vec<(String, String)> = sqlx::query_as(
            "SELECT action, object_id FROM member.audit_event WHERE action LIKE 'staff.document%' ORDER BY event_id",
        )
        .fetch_all(&admin)
        .await?;
        let list = ("staff.documents_read".to_owned(), "documents".to_owned());
        let view = ("staff.document_view".to_owned(), member_id.to_string());
        assert_eq!(looks, [list.clone(), list.clone(), list, view]);
        Ok(())
    })
    .await
}

// One member's papers over one connection, in order.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn no_request_holds_the_stores_connection_while_it_waits_for_others() -> TestResult {
    run_in_production_database("member_waits", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        // One connection: `Beyond` finds it free, or the request fails.
        let one = PgPoolOptions::new()
            .max_connections(1)
            .connect_with((*pool.connect_options()).clone())
            .await?;
        let issuer = issuer().await;
        let (mut state, identities) = parts(one.clone(), &issuer.uri(), &issuer.uri())?;
        let store = Arc::new(MemoryPapers::default());
        let beyond = Arc::new(Beyond(one.clone(), store.clone()));
        state.vault = beyond.clone();
        state.papers = Arc::new(shared::papers(beyond.clone(), beyond));
        let app = router(&state, identities)?;
        let theirs = token(&issuer.uri(), MEMBERS, "member-sub", &[])?;
        let staff = token(&issuer.uri(), STAFF, "staff-sub", &["BrokerVerifier"])?;

        let contact = NewContact {
            name: Some("합성 회원".to_owned()),
            email: Some("member@example.invalid".to_owned()),
            phone: Some("01000000000".to_owned()),
        };
        let new = NewMember {
            kind: MemberKind::Person,
            contact,
            identity_token: String::new(),
            consents: Vec::new(),
        };
        let joined = state
            .queries
            .sign_up(&one, state.vault.as_ref(), "member-sub", &new, None)
            .await?
            .ok_or("no member")?;
        let member_id = joined["member_id"].as_str().ok_or("no member id")?.to_owned();
        assert_eq!(joined["contact"]["phone"], "01000000000");
        let (status, me) = ask(&app, Method::GET, "/v1/members/me", &theirs, None).await?;
        assert_eq!((status, &me["contact"]["phone"]), (StatusCode::OK, &json!("01000000000")));

        let office = Uuid::now_v7();
        sqlx::query("INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, '99999', '99999-2099-00001')")
            .bind(office)
            .execute(&admin)
            .await?;
        sqlx::query(
            "INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active) \
             VALUES ($1, $2::uuid, 1, 'representative', true)",
        )
        .bind(office)
        .bind(&member_id)
        .execute(&admin)
        .await?;
        let people = format!("/v1/members/me/brokerages/{office}/members");
        let (status, people) = ask(&app, Method::GET, &people, &theirs, None).await?;
        assert_eq!((status, people.as_array().map(Vec::len)), (StatusCode::OK, Some(1)), "{people}");

        let certificates = "/v1/members/me/business-certificates";
        let (status, told) = send(&app, certificates, &theirs, photo(8)?).await?;
        assert_eq!(status, StatusCode::CREATED, "{told}");
        let read_once = told;
        // The day's documents are counted apart from certificates, and one file is one document however often sent.
        let documents = "/v1/members/me/business-documents?kind=power_of_attorney";
        let per_day = schema()?["x-member"]["business_documents"]["per_day"]
            .as_u64()
            .ok_or("no daily limit")?;
        // A failure that is not the member's takes nothing from their day.
        let failing = photo(FAILS)?;
        for _ in 0..per_day {
            for photos in [certificates, documents] {
                let (status, told) = send(&app, photos, &theirs, failing.clone()).await?;
                assert!(status.is_server_error(), "{status} {told}");
            }
        }
        let mut kept = Vec::new();
        let sides = 100..100 + u32::try_from(per_day)?;
        for side in sides {
            let (status, told) = send(&app, documents, &theirs, photo(side)?).await?;
            assert_eq!(status, StatusCode::CREATED, "{told}");
            kept.push(told);
        }
        let (status, told) = send(&app, documents, &theirs, photo(99)?).await?;
        assert_eq!((status, &told["code"]), (StatusCode::TOO_MANY_REQUESTS, &json!("too_many_uploads")));
        let again = send(&app, documents, &theirs, photo(100)?).await?;
        assert_eq!(again, (StatusCode::CREATED, kept[0].clone()));

        // The same certificate is what was read of it before, until other rules read; another is read.
        let rows = "SELECT count(*) FROM member.business_certificate";
        let taken = "SELECT count(*) FROM member.business_certificate_attempt WHERE kind = 'certificate'";
        let before: i64 = sqlx::query_scalar(taken).fetch_one(&admin).await?;
        let again = send(&app, certificates, &theirs, photo(8)?).await?;
        assert_eq!(again, (StatusCode::CREATED, read_once.clone()));
        assert_eq!(sqlx::query_scalar::<_, i64>(rows).fetch_one(&admin).await?, 1);
        assert_eq!(sqlx::query_scalar::<_, i64>(taken).fetch_one(&admin).await?, before);
        sqlx::query("UPDATE member.business_certificate SET read_rules = NULL")
            .execute(&admin)
            .await?;
        let (status, told) = send(&app, certificates, &theirs, photo(8)?).await?;
        assert_eq!(status, StatusCode::CREATED, "{told}");
        assert_ne!(told["certificate_id"], read_once["certificate_id"]);
        // Once the day's reading is used up, theirs or everyone's, a certificate is kept unread, and an upload waits for the next.
        let pages = "UPDATE member.paper_masking SET pages = $1";
        for limit in ["read_pages_per_member", "read_pages_per_day"] {
            let spent = schema()?["x-member"]["papers"][limit].as_i64().ok_or("no limit")?;
            sqlx::query(pages).bind(i16::try_from(spent)?).execute(&admin).await?;
            let (status, told) = send(&app, certificates, &theirs, photo(98)?).await?;
            assert_eq!((status, &told["unread_reason"]), (StatusCode::CREATED, &json!("no_text")));
            assert!(papers::mask_waiting(&state).await?);
        }
        assert_eq!(store.names(Area::Arriving).len(), kept.len());
        // What went to staff unread is none of the day's reading, which has room then for every document.
        for held in [false, true] {
            sqlx::query("UPDATE member.paper_masking SET held = $1").bind(held).execute(&admin).await?;
            let spent = papers::reading_is_spent(&admin, member_id.parse()?, state.queries.days_reading).await?;
            assert_eq!(spent, !held);
        }
        sqlx::query(pages).bind(1_i16).execute(&admin).await?;
        // An uploaded document is painted apart from its upload, and only what is painted is kept.
        let photos = kept.len();
        for (masking, pages, at) in [("running", 0, (photos, 0)), ("waiting", 1, (0, photos))] {
            let arrived = store.names(Area::Arriving).len();
            let waiting = store.names(Area::Waiting).iter().filter(|name| name.1.starts_with("business-documents/")).count();
            assert_eq!((arrived, waiting), at);
            let list = format!("/v1/staff/members/{member_id}/business-documents");
            let (status, seen) = ask(&app, Method::GET, &list, &staff, None).await?;
            assert_eq!((status, seen.as_array().map(Vec::len)), (StatusCode::OK, Some(photos)), "{seen}");
            assert_eq!((&seen[0]["masking"], seen[0]["pages"].as_array().map(Vec::len)), (&json!(masking), Some(pages)));
            papers::mask_waiting(&state).await?;
        }
        let list = format!("/v1/staff/members/{member_id}/business-certificates");
        let (status, seen) = ask(&app, Method::GET, &list, &staff, None).await?;
        assert_eq!((status, seen.as_array().map(Vec::len)), (StatusCode::OK, Some(4)), "{seen}");
        // What does not open is the member's to send again.
        let (status, told) = send(&app, certificates, &theirs, b"synthetic".to_vec()).await?;
        assert_eq!((status, &told["code"]), (StatusCode::UNPROCESSABLE_ENTITY, &json!("unreadable")));
        Ok(())
    })
    .await
}
