//! A listing's writes through the router on the migrated store (slice 4), with a stand-in token
//! issuer and member service: a member creates a draft and owns it; a stranger sees none of it; a write names the
//! version it changes; the owner submits, a reviewer finds it waiting and publishes and only then the public reads
//! it; a member of its office edits it while the published version stays shown; and every write is one audit event in
//! its transaction. The erasure run closes a leaving member's open listings once, audited by ids alone.

use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use foundation_disposable_database::{
    issuer::{self, issuer},
    run_in_disposable_database, TestResult,
};
use foundation_identity_token::IdentityTokenVerifier;
use foundation_listing_api::{
    append_in,
    erase::{erase_owners, photos_past_retention, Erased, EXPIRES, REPORTS_EXPIRE},
    filter::Queryables,
    hold::{hold, listers, Holding, Listers},
    newest,
    photo::shown_photos,
    placing::{reask, Lookup, Placing},
    router, schema,
    write::{Lifecycle, Members, Writes},
    AppState, Contract, Writer,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::{
    matchers::{header as with_header, method, path, path_regex, query_param},
    Mock, MockServer, ResponseTemplate,
};

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// The writer of a version a test seeds straight into the store.
const SEEDED: Writer<'static> = Writer {
    member: None,
    part: "system",
    action: "seed",
};

const AUDIENCE: &str = "platform-project";

/// A sign-in token of `subject` holding `roles`.
fn token(issuer: &str, subject: &str, roles: &[&str]) -> TestResult<String> {
    issuer::token(issuer, AUDIENCE, subject, roles)
}

/// The member service: each token's member, the office's members, and every title deed opened by staff; every other ask
/// is 404.
async fn members(tokens: &[(&str, Uuid)], office: Uuid, brokers: &[Uuid]) -> MockServer {
    let server = MockServer::start().await;
    title_deeds(&server, true, 5).await;
    for (token, member) in tokens {
        Mock::given(method("GET"))
            .and(path("/v1/members/me/id"))
            .and(with_header(
                "authorization",
                format!("Bearer {token}").as_str(),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "member_id": member })))
            .mount(&server)
            .await;
    }
    for broker in brokers {
        Mock::given(method("GET"))
            .and(path(format!("/v1/brokerages/{office}/members/{broker}")))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "brokerage_id": office })),
            )
            .mount(&server)
            .await;
    }
    server
}

/// The member service's answer whether staff opened a listing's title deed, at wiremock's `priority` (1 before 5).
async fn title_deeds(server: &MockServer, opened: bool, priority: u8) {
    Mock::given(method("GET"))
        .and(path_regex("^/v1/listings/[0-9a-f-]{36}/ownership/opened$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "title_deed": opened })))
        .with_priority(priority)
        .mount(server)
        .await;
}

/// The member service's answer that `member` represents `business` (`GET /v1/businesses/{b}/members/{m}`).
async fn represents(server: &MockServer, business: Uuid, member: Uuid) {
    Mock::given(method("GET"))
        .and(path(format!("/v1/businesses/{business}/members/{member}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "business_id": business })))
        .mount(server)
        .await;
}

/// Signs `member` up in the store, and into `office` when one is named: whose listings the public sees.
async fn acts(pool: &PgPool, member: Uuid, office: Option<Uuid>) -> TestResult<()> {
    for sql in [
        "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $1::text)",
        "INSERT INTO member.member_version (member_id, version, kind) VALUES ($1, 1, 'person')",
    ] {
        sqlx::query(sql).bind(member).execute(pool).await?;
    }
    if let Some(office) = office {
        sqlx::query("INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, '99999', $1::text)")
            .bind(office)
            .execute(pool)
            .await?;
        sqlx::query("INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active) VALUES ($1, $2, 1, 'broker', true)")
            .bind(office)
            .bind(member)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Staff's decision number `version` on `member`.
async fn suspend(pool: &PgPool, member: Uuid, version: i32, suspended: bool) -> TestResult<()> {
    sqlx::query("INSERT INTO member.member_suspension (member_id, version, suspended, staff_subject, reason) VALUES ($1, $2, $3, 'staff-sub', 'a test')")
        .bind(member)
        .bind(version)
        .bind(suspended)
        .execute(pool)
        .await?;
    Ok(())
}

fn fields() -> Value {
    json!({
        "primary_pnu": "9999910100100010000",
        "asset_type": "land",
        "transaction_method": "direct",
        "deal_type": "sale",
        "visibility": "public",
        "sale_price_krw": 1_000_000_000,
        "assets": [{ "asset_type": "land", "is_primary": true, "order_number": 1, "pnu": "9999910100100010000" }]
    })
}

/// The data API's answer that `pnu` is `place`'s code (`GET /v1/places:lookup` → 303 to the place).
async fn placed(server: &MockServer, pnu: &str, place: &str) {
    Mock::given(method("GET"))
        .and(path("/v1/places:lookup"))
        .and(query_param("pnu", pnu))
        .respond_with(
            ResponseTemplate::new(303)
                .insert_header("location", format!("/v1/places/{place}").as_str()),
        )
        .mount(server)
        .await;
}

/// One request: its status, its `ETag` and its body.
async fn ask(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    if_match: Option<&str>,
    body: Option<&Value>,
) -> TestResult<(StatusCode, Option<String>, Value)> {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(tag) = if_match {
        request = request.header(header::IF_MATCH, tag);
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let response = app
        .clone()
        .oneshot(
            request
                .header(header::CONTENT_TYPE, "application/json")
                .body(body)?,
        )
        .await?;
    let status = response.status();
    let tag = response
        .headers()
        .get(header::ETAG)
        .and_then(|tag| tag.to_str().ok())
        .map(str::to_owned);
    let bytes = to_bytes(response.into_body(), 1 << 20).await?;
    Ok((
        status,
        tag,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    ))
}

fn app(pool: PgPool, issuer: &MockServer, members: &MockServer) -> TestResult<Router> {
    Ok(router(AppState {
        pool,
        places: None,
        queryables: Arc::new(Queryables::from_contract(&schema()?)?),
        writes: Some(Arc::new(Writes {
            contract: Contract::load()?,
            lifecycle: Lifecycle::from_contract(&schema()?)?,
            verifier: IdentityTokenVerifier::new(
                issuer.uri(),
                AUDIENCE,
                std::time::Duration::from_secs(2),
                std::time::Duration::from_secs(5),
            )
            .map_err(|error| error.to_string())?,
            members: Members::new(&members.uri())?,
            // The data API's place lookup is mocked on the member service's server: an unmounted PNU is 404.
            lookup: Some(Lookup::new(&members.uri())?),
        })),
        photos: None,
    }))
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_suspended_or_departed_members_listings_are_shown_to_no_one_from_the_next_read(
) -> TestResult<()> {
    run_in_disposable_database("listing_hidden", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let contract = Contract::load()?;
        let (owner, broker, colleague) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let (office, shared) = (Uuid::now_v7(), Uuid::now_v7());
        acts(&pool, owner, None).await?;
        acts(&pool, broker, Some(office)).await?;
        acts(&pool, colleague, Some(shared)).await?;
        sqlx::query("INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active) VALUES ($1, $2, 1, 'broker', true)")
            .bind(shared)
            .bind(broker)
            .execute(&pool)
            .await?;
        // The owner's own, one of an office of the broker alone, one of an office they share, and one no member holds.
        let mut ids = Vec::new();
        for (by, brokerage) in [
            (Some(owner), None),
            (Some(broker), Some(office)),
            (Some(broker), Some(shared)),
            (None, None),
        ] {
            let id = Uuid::now_v7();
            let now = json!(chrono::Utc::now());
            let mut listing = fields();
            listing["listing_id"] = json!(id);
            listing["version"] = json!(1);
            listing["status"] = json!("published");
            listing["updated_at"] = now.clone();
            listing["published_at"] = now;
            listing["photos"] = json!([format!("media/listing-photo/sha256/{:064}.webp", ids.len())]);
            assert!(append_in(&mut *pool.acquire().await?, &contract, &listing, by, brokerage, None, None, false, &SEEDED).await?);
            ids.push(id.to_string());
        }
        // No member service stands here: who may act is read in the listings' own statement, so while that service is
        // down the lists are neither empty nor show a suspended member's.
        let app = app_without_writes(pool.clone())?;
        // The list, the one read and the photos answer alike.
        let shown = || async {
            let (_, _, list) = ask(&app, Method::GET, "/v1/listings", None, None, None).await?;
            let photos = shown_photos(&pool, None).await?;
            let mut shown = Vec::new();
            for (at, id) in ids.iter().enumerate() {
                let (one, _, _) = ask(&app, Method::GET, &format!("/v1/listings/{id}"), None, None, None).await?;
                let listed = list["listings"].as_array().is_some_and(|all| all.iter().any(|each| each["listing_id"] == json!(id)));
                let photo = photos.contains(&format!("media/listing-photo/sha256/{at:064}.webp"));
                assert_eq!((one == StatusCode::OK, photo), (listed, listed), "listing {at}");
                if listed {
                    shown.push(at);
                }
            }
            TestResult::Ok(shown)
        };
        assert_eq!(shown().await?, [0, 1, 2, 3]);
        suspend(&pool, owner, 1, true).await?;
        assert_eq!(shown().await?, [1, 2, 3]);
        suspend(&pool, broker, 1, true).await?;
        assert_eq!(shown().await?, [2, 3], "an office with someone else to act for it keeps its listings");
        for member in [owner, broker] {
            suspend(&pool, member, 2, false).await?;
        }
        assert_eq!(shown().await?, [0, 1, 2, 3], "lifted, they are shown again");
        sqlx::query("INSERT INTO member.member_version (member_id, version, kind, left_at) VALUES ($1, 2, 'person', now())")
            .bind(owner)
            .execute(&pool)
            .await?;
        assert_eq!(shown().await?, [1, 2, 3]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_suspended_between_two_writes_is_refused_the_second() -> TestResult<()> {
    run_in_disposable_database("listing_suspended", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (broker, office) = (Uuid::now_v7(), Uuid::now_v7());
        let token = token(&issuer.uri(), "suspended-sub", &["Broker"])?;
        // The member service names them once; from then on they are suspended, no member there.
        let members = members(&[], office, &[broker]).await;
        Mock::given(method("GET"))
            .and(path("/v1/members/me/id"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "member_id": broker })))
            .up_to_n_times(1)
            .mount(&members)
            .await;
        let app = app(pool, &issuer, &members)?;
        let uri = format!("/v1/listings?brokerage_id={office}");
        let fields = fields();
        let write = || ask(&app, Method::POST, &uri, Some(token.as_str()), None, Some(&fields));
        assert_eq!(write().await?.0, StatusCode::CREATED);
        assert_eq!(write().await?.0, StatusCode::FORBIDDEN);
        Ok(())
    })
    .await
}

// One story, read top to bottom: each step stands on the one before.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_is_drafted_by_its_owner_published_by_a_reviewer_and_every_write_is_audited(
) -> TestResult<()> {
    run_in_disposable_database("listing_writes", |pool| async move {
        MIGRATOR.run(&pool).await?;
        // The test's login writes the listing service's audit source here, as foundation_listing does on AWS
        // (its audit_writer rows, as audit.source holds the chain's).
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (owner, stranger, broker, colleague, office) =
            (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let tokens = (
            token(&issuer.uri(), "owner-sub", &[])?,
            token(&issuer.uri(), "stranger-sub", &[])?,
            token(&issuer.uri(), "broker-sub", &["Broker"])?,
            token(&issuer.uri(), "reviewer-sub", &["Operator"])?,
            token(&issuer.uri(), "colleague-sub", &["Broker"])?,
        );
        let members = members(
            &[
                (tokens.0.as_str(), owner),
                (tokens.1.as_str(), stranger),
                (tokens.2.as_str(), broker),
                (tokens.4.as_str(), colleague),
            ],
            office,
            &[broker, colleague],
        )
        .await;
        let firm = Uuid::now_v7();
        represents(&members, firm, owner).await;
        acts(&pool, owner, None).await?;
        acts(&pool, broker, Some(office)).await?;
        let app = app(pool.clone(), &issuer, &members)?;
        let (owner_t, stranger_t, broker_t, reviewer_t, colleague_t) = (
            Some(tokens.0.as_str()),
            Some(tokens.1.as_str()),
            Some(tokens.2.as_str()),
            Some(tokens.3.as_str()),
            Some(tokens.4.as_str()),
        );

        // No token, no write; a non-member reviewer lists nothing; an office the caller is no member of is refused.
        assert_eq!(ask(&app, Method::POST, "/v1/listings", None, None, Some(&fields())).await?.0, StatusCode::UNAUTHORIZED);
        assert_eq!(ask(&app, Method::POST, "/v1/listings", reviewer_t, None, Some(&fields())).await?.0, StatusCode::FORBIDDEN);
        let foreign = format!("/v1/listings?brokerage_id={office}");
        assert_eq!(ask(&app, Method::POST, &foreign, owner_t, None, Some(&fields())).await?.0, StatusCode::FORBIDDEN);
        // A member lists by one office or one business they are of (직거래), never by neither or both.
        let direct = format!("/v1/listings?business_id={firm}");
        let both = format!("/v1/listings?brokerage_id={office}&business_id={firm}");
        for uri in ["/v1/listings", both.as_str()] {
            assert_eq!(ask(&app, Method::POST, uri, owner_t, None, Some(&fields())).await?.0, StatusCode::UNPROCESSABLE_ENTITY);
        }
        assert_eq!(ask(&app, Method::POST, &direct, stranger_t, None, Some(&fields())).await?.0, StatusCode::FORBIDDEN);
        // A business the tax office holds suspended (휴업) lists nothing new.
        let resting = Uuid::now_v7();
        Mock::given(method("GET"))
            .and(path(format!("/v1/businesses/{resting}/members/{owner}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "business_id": resting, "suspended": true })))
            .mount(&members)
            .await;
        let resting = format!("/v1/listings?business_id={resting}");
        assert_eq!(ask(&app, Method::POST, &resting, owner_t, None, Some(&fields())).await?.0, StatusCode::FORBIDDEN);
        // A business the daily run last held open but the tax office, asked as it lists, holds closed lists nothing.
        let shut = Uuid::now_v7();
        represents(&members, shut, owner).await;
        Mock::given(method("GET"))
            .and(path(format!("/v1/businesses/{shut}/standing")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "standing": "closed" })))
            .mount(&members)
            .await;
        let shut = format!("/v1/listings?business_id={shut}");
        assert_eq!(ask(&app, Method::POST, &shut, owner_t, None, Some(&fields())).await?.0, StatusCode::FORBIDDEN);

        // A broker drafts it, listed by their office, and owns it; its PNU is placed as it is written.
        placed(&members, "9999910100100010000", "place-one").await;
        let (created, tag, draft) = ask(&app, Method::POST, &foreign, broker_t, None, Some(&fields())).await?;
        assert_eq!((created, tag.as_deref()), (StatusCode::CREATED, Some("\"1\"")));
        assert_eq!(
            (draft["place_id"].as_str(), draft["assets"][0]["place_id"].as_str(), &draft["place_unresolved_reason"]),
            (Some("place-one"), Some("place-one"), &Value::Null)
        );
        assert_eq!((draft["status"].as_str(), draft["version"].as_i64()), (Some("draft"), Some(1)));
        assert_eq!(draft["transaction_method"].as_str(), Some("brokerage"), "an office's listing is brokered");
        let id = draft["listing_id"].as_str().ok_or("no id")?.to_owned();
        let (held_by, held_office): (Option<Uuid>, Option<Uuid>) =
            sqlx::query_as("SELECT owner_member_id, brokerage_id FROM listing.listing_current WHERE listing_id = $1::uuid")
                .bind(&id)
                .fetch_one(&pool)
                .await?;
        assert_eq!((held_by, held_office), (Some(broker), Some(office)));
        let one = format!("/v1/listings/{id}");
        assert_eq!(ask(&app, Method::GET, &one, None, None, None).await?.0, StatusCode::NOT_FOUND);

        // The second listing: drafted by the owner alone, no office.
        let (_, _, mine) = ask(&app, Method::POST, &direct, owner_t, None, Some(&fields())).await?;
        assert_eq!(mine["transaction_method"].as_str(), Some("direct"), "a business's listing is direct");
        let mine = format!("/v1/listings/{}", mine["listing_id"].as_str().ok_or("no id")?);
        // A stranger sees none of it; a write names its version, and only the newest.
        assert_eq!(ask(&app, Method::PUT, &mine, stranger_t, Some("\"1\""), Some(&fields())).await?.0, StatusCode::NOT_FOUND);
        assert_eq!(ask(&app, Method::PUT, &mine, owner_t, None, Some(&fields())).await?.0, StatusCode::PRECONDITION_REQUIRED);
        let (stale, newest, _) = ask(&app, Method::PUT, &mine, owner_t, Some("\"9\""), Some(&fields())).await?;
        assert_eq!((stale, newest.as_deref()), (StatusCode::PRECONDITION_FAILED, Some("\"1\"")));
        let mut cheaper = fields();
        cheaper["sale_price_krw"] = json!(900_000_000);
        let (edited, tag, _) = ask(&app, Method::PUT, &mine, owner_t, Some("\"1\""), Some(&cheaper)).await?;
        assert_eq!((edited, tag.as_deref()), (StatusCode::OK, Some("\"2\"")));
        // A listing in draft is not reviewed; the owner submits it, and cannot publish it.
        let submit = format!("{mine}:submit");
        let publish = format!("{mine}:publish");
        assert_eq!(ask(&app, Method::POST, &publish, reviewer_t, Some("\"2\""), None).await?.0, StatusCode::CONFLICT);
        assert_eq!(ask(&app, Method::POST, &submit, owner_t, Some("\"2\""), None).await?.0, StatusCode::OK);
        assert_eq!(ask(&app, Method::POST, &publish, owner_t, Some("\"3\""), None).await?.0, StatusCode::FORBIDDEN);
        // A reviewer finds it waiting, at the version a publish names; the owner reads no review list.
        let mine_id = mine.trim_start_matches("/v1/listings/");
        assert_eq!(ask(&app, Method::GET, "/v1/review/listings", owner_t, None, None).await?.0, StatusCode::FORBIDDEN);
        assert_eq!(ask(&app, Method::GET, "/v1/review/listings?cursor=x", reviewer_t, None, None).await?.0, StatusCode::BAD_REQUEST);
        let (listed, _, waiting) = ask(&app, Method::GET, "/v1/review/listings?limit=1", reviewer_t, None, None).await?;
        assert_eq!(listed, StatusCode::OK);
        assert_eq!(waiting["listings"].as_array().map(Vec::len), Some(1));
        assert_eq!((waiting["listings"][0]["listing_id"].as_str(), &waiting["next_cursor"]), (Some(mine_id), &Value::Null));
        let (_, _, waits) = ask(&app, Method::GET, &format!("/v1/review/listings/{mine_id}"), reviewer_t, None, None).await?;
        assert_eq!((waits["listing"]["status"].as_str(), waits["listing"]["version"].as_i64()), (Some("in_review"), Some(3)));
        assert_eq!(waits["business_id"].as_str(), Some(firm.to_string().as_str()), "the reviewer sees whose papers to match");
        assert_eq!(
            ask(&app, Method::POST, &format!("{mine}:reject"), reviewer_t, Some("\"3\""), None).await?.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let (published, _, shown) = ask(&app, Method::POST, &publish, reviewer_t, Some("\"3\""), None).await?;
        assert_eq!((published, shown["status"].as_str()), (StatusCode::OK, Some("published")));
        let (public, _, read) = ask(&app, Method::GET, &mine, None, None, None).await?;
        assert_eq!((public, read["sale_price_krw"].as_i64()), (StatusCode::OK, Some(900_000_000)));
        assert_eq!(read["real_ownership_verified"], json!(true), "staff opened the title deed in the review");

        // The list reads the store: the published listing is listed at once, with no point while its place is unresolved.
        let (_, _, listed) = ask(&app, Method::GET, "/v1/listings?f=geojson", None, None, None).await?;
        let feature = listed["features"].as_array().into_iter().flatten().find(|feature| feature["id"] == read["listing_id"]);
        assert_eq!(feature.map(|feature| &feature["geometry"]), Some(&Value::Null), "listed at once, no point yet");

        // An approved direct listing's price changes at once, still published and still checked; moved to another
        // parcel, it goes back to review, unchecked until a reviewer publishes it again.
        let first_published = read["published_at"].clone();
        let mut cheapest = fields();
        cheapest["sale_price_krw"] = json!(850_000_000);
        let (repriced, tag, _) = ask(&app, Method::PUT, &mine, owner_t, Some("\"4\""), Some(&cheapest)).await?;
        assert_eq!((repriced, tag.as_deref()), (StatusCode::OK, Some("\"5\"")));
        let (_, _, read) = ask(&app, Method::GET, &mine, None, None, None).await?;
        assert_eq!(
            (read["status"].as_str(), read["sale_price_krw"].as_i64(), &read["real_ownership_verified"]),
            (Some("published"), Some(850_000_000), &json!(true))
        );
        assert_eq!(read["published_at"], first_published, "an edit is not a new publication");
        let mut moved = cheapest.clone();
        moved["primary_pnu"] = json!("9999910100100020000");
        moved["assets"][0]["pnu"] = json!("9999910100100020000");
        let (_, _, waiting) = ask(&app, Method::PUT, &mine, owner_t, Some("\"5\""), Some(&moved)).await?;
        assert_eq!((waiting["status"].as_str(), waiting.get("real_ownership_verified")), (Some("in_review"), None));
        assert_eq!((&waiting["place_id"], waiting["place_unresolved_reason"].as_str()), (&Value::Null, Some("no_place_id")));
        // The public keeps seeing the approved version until a reviewer publishes the move (`shown`).
        let (_, _, public) = ask(&app, Method::GET, &mine, None, None, None).await?;
        assert_eq!(
            (public["version"].as_i64(), &public["primary_pnu"]),
            (Some(5), &cheapest["primary_pnu"]),
            "in review, the approved version is still shown"
        );

        // The office's broker publishes its listing at once, no review (the law holds the broker to it); another member
        // of the office edits it, and the edit is shown at once.
        assert_eq!(ask(&app, Method::POST, &format!("{one}:submit"), broker_t, Some("\"1\""), None).await?.0, StatusCode::CONFLICT);
        assert_eq!(ask(&app, Method::POST, &format!("{one}:publish"), reviewer_t, Some("\"1\""), None).await?.0, StatusCode::FORBIDDEN);
        assert_eq!(ask(&app, Method::POST, &format!("{one}:publish"), broker_t, Some("\"1\""), None).await?.0, StatusCode::OK);
        let mut revised = fields();
        revised["sale_price_krw"] = json!(800_000_000);
        let (revision, tag, _) = ask(&app, Method::PUT, &one, colleague_t, Some("\"2\""), Some(&revised)).await?;
        assert_eq!((revision, tag.as_deref()), (StatusCode::OK, Some("\"3\"")));
        let (_, _, still) = ask(&app, Method::GET, &one, None, None, None).await?;
        assert_eq!((still["version"].as_i64(), still["sale_price_krw"].as_i64()), (Some(3), Some(800_000_000)));
        assert_eq!(still.get("real_ownership_verified"), None, "no review, no ownership check");

        // Every write is one audit event of its action, actor and listing, and one outbox event.
        let actions: Vec<(String, String)> =
            sqlx::query_as("SELECT action, actor_subject FROM listing.audit_event WHERE source = 'listing' ORDER BY event_id")
                .fetch_all(&pool)
                .await?;
        let expected = [
            ("listing.create", "broker-sub"),
            ("listing.create", "owner-sub"),
            ("listing.edit", "owner-sub"),
            ("listing.submit", "owner-sub"),
            ("listing.publish", "reviewer-sub"),
            ("listing.edit", "owner-sub"),
            ("listing.edit", "owner-sub"),
            ("listing.publish", "broker-sub"),
            ("listing.edit", "colleague-sub"),
        ];
        assert_eq!(
            actions,
            expected.map(|(action, actor)| (action.to_owned(), actor.to_owned())).to_vec()
        );
        let events: i64 = sqlx::query_scalar("SELECT count(*) FROM listing.outbox_event WHERE type = $1")
            .bind(foundation_listing_api::VERSION_APPENDED)
            .fetch_one(&pool)
            .await?;
        assert_eq!(events, 9);
        Ok(())
    })
    .await
}

// One story, read top to bottom.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_is_seen_by_its_visibility_and_by_its_parties_whatever_it_is() -> TestResult<()> {
    run_in_disposable_database("listing_visibility", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (owner, outsider, verified, firm, office) =
            (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let tokens = (
            token(&issuer.uri(), "owner-sub", &[])?,
            token(&issuer.uri(), "outsider-sub", &[])?,
            token(&issuer.uri(), "verified-sub", &[])?,
            token(&issuer.uri(), "reviewer-sub", &["Operator"])?,
        );
        let members = members(
            &[(tokens.0.as_str(), owner), (tokens.1.as_str(), outsider), (tokens.2.as_str(), verified)],
            office,
            &[outsider],
        )
        .await;
        represents(&members, firm, owner).await;
        acts(&pool, owner, None).await?;
        // The outsider is a broker of an office: that alone is no verified business.
        offices(&members, &tokens.1, &[office]).await;
        businesses(&members, &tokens.2, &[Uuid::now_v7()]).await;
        let app = app(pool.clone(), &issuer, &members)?;
        let (owner_t, outsider_t, verified_t, reviewer_t) =
            (Some(tokens.0.as_str()), Some(tokens.1.as_str()), Some(tokens.2.as_str()), Some(tokens.3.as_str()));

        // The owner's business lists it for verified businesses alone, and a reviewer publishes it.
        let mut fields = fields();
        fields["visibility"] = json!("verified_business");
        let (_, _, draft) = ask(&app, Method::POST, &format!("/v1/listings?business_id={firm}"), owner_t, None, Some(&fields)).await?;
        let one = format!("/v1/listings/{}", draft["listing_id"].as_str().ok_or("no id")?);
        assert_eq!(ask(&app, Method::POST, &format!("{one}:submit"), owner_t, Some("\"1\""), None).await?.0, StatusCode::OK);
        assert_eq!(ask(&app, Method::POST, &format!("{one}:publish"), reviewer_t, Some("\"2\""), None).await?.0, StatusCode::OK);

        // Anyone and a broker of another office see none of it; a verified business, its owner and a reviewer do.
        for who in [None, outsider_t] {
            assert_eq!(ask(&app, Method::GET, &one, who, None, None).await?.0, StatusCode::NOT_FOUND);
            assert_eq!(ask(&app, Method::GET, &format!("{one}/photos"), who, None, None).await?.0, StatusCode::NOT_FOUND);
        }
        for who in [verified_t, owner_t, reviewer_t] {
            let (status, _, read) = ask(&app, Method::GET, &one, who, None, None).await?;
            assert_eq!((status, read["visibility"].as_str()), (StatusCode::OK, Some("verified_business")));
            let (status, _, photos) = ask(&app, Method::GET, &format!("{one}/photos"), who, None, None).await?;
            assert_eq!((status, photos["photos"].clone()), (StatusCode::OK, json!([])));
        }
        assert_eq!(ask(&app, Method::GET, &one, Some("not-a-token"), None, None).await?.0, StatusCode::UNAUTHORIZED);

        // Made public, anyone sees it at once (its place, which review checked, is the same), and its photos are the
        // edge's.
        fields["visibility"] = json!("public");
        assert_eq!(ask(&app, Method::PUT, &one, owner_t, Some("\"3\""), Some(&fields)).await?.0, StatusCode::OK);
        assert_eq!(ask(&app, Method::GET, &one, None, None, None).await?.0, StatusCode::OK);
        assert_eq!(ask(&app, Method::GET, &format!("{one}/photos"), owner_t, None, None).await?.0, StatusCode::NOT_FOUND);
        Ok(())
    })
    .await
}

/// The member service's answer to `token`'s own offices (`GET /v1/members/me/brokerages`).
async fn offices(server: &MockServer, token: &str, held: &[Uuid]) {
    let held: Vec<Value> = held
        .iter()
        .map(|office| json!({ "brokerage_id": office }))
        .collect();
    Mock::given(method("GET"))
        .and(path("/v1/members/me/brokerages"))
        .and(with_header(
            "authorization",
            format!("Bearer {token}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(held))
        .mount(server)
        .await;
}

/// The member service's answer to `token`'s own businesses (`GET /v1/members/me/businesses`).
async fn businesses(server: &MockServer, token: &str, held: &[Uuid]) {
    let held: Vec<Value> = held
        .iter()
        .map(|business| json!({ "business_id": business }))
        .collect();
    Mock::given(method("GET"))
        .and(path("/v1/members/me/businesses"))
        .and(with_header(
            "authorization",
            format!("Bearer {token}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(held))
        .mount(server)
        .await;
}

/// The listing ids of a list's page, in its order, and its next cursor.
fn page(body: &Value) -> (Vec<String>, Option<String>) {
    let ids = body["listings"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["listing"]["listing_id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    (ids, body["next_cursor"].as_str().map(str::to_owned))
}

// One story, read top to bottom: a member's list in pages, an office's list, and a rejection's reason.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_members_list_pages_reads_only_their_offices_and_keeps_a_rejection_until_resubmitted(
) -> TestResult<()> {
    run_in_disposable_database("listing_mine", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (owner, colleague, outsider, office, other) =
            (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let leaver = Uuid::now_v7();
        let leaver_t = token(&issuer.uri(), "leaver-sub", &["Broker"])?;
        let (owner_t, colleague_t, outsider_t, reviewer_t) = (
            token(&issuer.uri(), "owner-sub", &["Broker"])?,
            token(&issuer.uri(), "colleague-sub", &["Broker"])?,
            token(&issuer.uri(), "outsider-sub", &["Broker"])?,
            token(&issuer.uri(), "reviewer-sub", &["Operator"])?,
        );
        let members = members(
            &[
                (owner_t.as_str(), owner),
                (colleague_t.as_str(), colleague),
                (outsider_t.as_str(), outsider),
                (leaver_t.as_str(), leaver),
            ],
            office,
            &[owner, colleague],
        )
        .await;
        Mock::given(method("GET"))
            .and(path(format!("/v1/brokerages/{other}/members/{outsider}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "brokerage_id": other })))
            .mount(&members)
            .await;
        offices(&members, &owner_t, &[office]).await;
        let firm = Uuid::now_v7();
        represents(&members, firm, owner).await;
        businesses(&members, &owner_t, &[firm]).await;
        offices(&members, &colleague_t, &[office]).await;
        offices(&members, &outsider_t, &[other]).await;
        offices(&members, &leaver_t, &[]).await;
        businesses(&members, &leaver_t, &[]).await;
        let app = app(pool.clone(), &issuer, &members)?;
        let (owner_t, colleague_t, outsider_t, reviewer_t) =
            (Some(owner_t.as_str()), Some(colleague_t.as_str()), Some(outsider_t.as_str()), Some(reviewer_t.as_str()));
        let id = |body: &Value| body["listing_id"].as_str().map(str::to_owned).ok_or("no id");

        // The owner lists one listing by the office and two of their own; the outsider one by another office.
        let (_, _, by_office) =
            ask(&app, Method::POST, &format!("/v1/listings?brokerage_id={office}"), owner_t, None, Some(&fields())).await?;
        let direct = format!("/v1/listings?business_id={firm}");
        let (_, _, first) = ask(&app, Method::POST, &direct, owner_t, None, Some(&fields())).await?;
        let (_, _, second) = ask(&app, Method::POST, &direct, owner_t, None, Some(&fields())).await?;
        let (_, _, foreign) =
            ask(&app, Method::POST, &format!("/v1/listings?brokerage_id={other}"), outsider_t, None, Some(&fields())).await?;
        let (by_office, first, second, foreign) = (id(&by_office)?, id(&first)?, id(&second)?, id(&foreign)?);

        // A member's own list, the latest written first, in pages: a page of exactly what is left has no next one.
        let (listed, _, body) = ask(&app, Method::GET, "/v1/listings/mine?limit=2", owner_t, None, None).await?;
        assert_eq!(listed, StatusCode::OK);
        let (ids, cursor) = page(&body);
        assert_eq!(ids, vec![second.clone(), first.clone()]);
        let cursor = cursor.ok_or("a full page has a next cursor")?;
        let (_, _, body) =
            ask(&app, Method::GET, &format!("/v1/listings/mine?limit=2&cursor={cursor}"), owner_t, None, None).await?;
        assert_eq!(page(&body), (vec![by_office.clone()], None));
        let (_, _, body) = ask(&app, Method::GET, "/v1/listings/mine?limit=3", owner_t, None, None).await?;
        assert_eq!(page(&body), (vec![second.clone(), first.clone(), by_office.clone()], None));
        for bad in ["limit=0", "limit=201", "cursor=x", "scope=everyone"] {
            let uri = format!("/v1/listings/mine?{bad}");
            assert_eq!(ask(&app, Method::GET, &uri, owner_t, None, None).await?.0, StatusCode::BAD_REQUEST, "{bad}");
        }
        assert_eq!(ask(&app, Method::GET, "/v1/listings/mine", None, None, None).await?.0, StatusCode::UNAUTHORIZED);
        assert_eq!(ask(&app, Method::GET, "/v1/listings/mine", reviewer_t, None, None).await?.0, StatusCode::FORBIDDEN);

        // An office's list holds its listings alone: not a member's own, not another office's.
        let (_, _, body) = ask(&app, Method::GET, "/v1/listings/mine?scope=office", colleague_t, None, None).await?;
        assert_eq!(page(&body), (vec![by_office.clone()], None));
        let (_, _, body) = ask(&app, Method::GET, "/v1/listings/mine?scope=office", outsider_t, None, None).await?;
        assert_eq!(page(&body), (vec![foreign.clone()], None));
        // The business's listings are its representatives' too.
        let (_, _, body) = ask(&app, Method::GET, "/v1/listings/mine?scope=office", owner_t, None, None).await?;
        assert_eq!(page(&body), (vec![second.clone(), first.clone(), by_office.clone()], None));
        // A colleague edits the office's listing; no one edits a listing they are no party to.
        let (edited, _, _) =
            ask(&app, Method::PUT, &format!("/v1/listings/{by_office}"), colleague_t, Some("\"1\""), Some(&fields())).await?;
        assert_eq!(edited, StatusCode::OK);
        for (who, listing) in [(colleague_t, &first), (outsider_t, &by_office)] {
            let uri = format!("/v1/listings/{listing}");
            assert_eq!(ask(&app, Method::PUT, &uri, who, Some("\"1\""), Some(&fields())).await?.0, StatusCode::NOT_FOUND);
            assert_eq!(ask(&app, Method::GET, &format!("{uri}/newest"), who, None, None).await?.0, StatusCode::NOT_FOUND);
        }

        // A rejection's reason stays on the rejected version and the draft that edits it, until it goes back to review.
        let one = format!("/v1/listings/{first}");
        let reason_of = |body: &Value| {
            body["listings"].as_array().and_then(|rows| {
                rows.iter()
                    .find(|row| row["listing"]["listing_id"].as_str() == Some(first.as_str()))
                    .map(|row| row["rejection_reason"].clone())
            })
        };
        assert_eq!(ask(&app, Method::POST, &format!("{one}:submit"), owner_t, Some("\"1\""), None).await?.0, StatusCode::OK);
        let rejection = json!({ "reason": "사진이 흐려요" });
        let (rejected, _, _) =
            ask(&app, Method::POST, &format!("{one}:reject"), reviewer_t, Some("\"2\""), Some(&rejection)).await?;
        assert_eq!(rejected, StatusCode::OK);
        let (_, _, body) = ask(&app, Method::GET, "/v1/listings/mine", owner_t, None, None).await?;
        assert_eq!(reason_of(&body), Some(json!("사진이 흐려요")));
        assert_eq!(ask(&app, Method::PUT, &one, owner_t, Some("\"3\""), Some(&fields())).await?.0, StatusCode::OK);
        let (_, _, body) = ask(&app, Method::GET, "/v1/listings/mine", owner_t, None, None).await?;
        assert_eq!(reason_of(&body), Some(json!("사진이 흐려요")));
        let (_, _, newest) = ask(&app, Method::GET, &format!("{one}/newest"), owner_t, None, None).await?;
        assert_eq!((newest["listing"]["status"].as_str(), &newest["rejection_reason"]), (Some("draft"), &json!("사진이 흐려요")));
        assert_eq!(ask(&app, Method::POST, &format!("{one}:submit"), owner_t, Some("\"4\""), None).await?.0, StatusCode::OK);
        let (_, _, body) = ask(&app, Method::GET, "/v1/listings/mine", owner_t, None, None).await?;
        assert_eq!(reason_of(&body), Some(Value::Null));

        // A listing is its office's: one who owns it but left the office no longer lists it as theirs.
        let mut left = fields();
        let now = json!(chrono::Utc::now());
        left["listing_id"] = json!(Uuid::now_v7());
        left["version"] = json!(1);
        left["status"] = json!("draft");
        left["updated_at"] = now;
        let contract = Contract::load()?;
        assert!(append_in(&mut *pool.acquire().await?, &contract, &left, Some(leaver), Some(office), None, None, false, &SEEDED).await?);
        let (listed, _, body) = ask(&app, Method::GET, "/v1/listings/mine", Some(leaver_t.as_str()), None, None).await?;
        assert_eq!((listed, page(&body)), (StatusCode::OK, (Vec::<String>::new(), None)));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn without_its_audit_event_no_version_is_kept() -> TestResult<()> {
    run_in_disposable_database("listing_write_unaudited", |pool| async move {
        MIGRATOR.run(&pool).await?;
        // This login may not write source listing: the audit event fails, and the version goes with it.
        let issuer = issuer().await;
        let owner = Uuid::now_v7();
        let owner_t = token(&issuer.uri(), "owner-sub", &[])?;
        let office = Uuid::now_v7();
        let members = members(&[(owner_t.as_str(), owner)], office, &[owner]).await;
        let app = app(pool.clone(), &issuer, &members)?;
        let (status, _, _) = ask(
            &app,
            Method::POST,
            &format!("/v1/listings?brokerage_id={office}"),
            Some(&owner_t),
            None,
            Some(&fields()),
        )
        .await?;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        let versions: i64 = sqlx::query_scalar("SELECT count(*) FROM listing.listing_version")
            .fetch_one(&pool)
            .await?;
        assert_eq!(versions, 0);
        Ok(())
    })
    .await
}

/// The erasure run's `--keep`: the contract's `listing_advertisement` and `dispute_record` days.
fn keep() -> Vec<(String, u16)> {
    vec![(EXPIRES.to_owned(), 183), (REPORTS_EXPIRE.to_owned(), 1095)]
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_closed_past_its_period_leaves_with_its_events() -> TestResult<()> {
    run_in_disposable_database("listing_past_retention", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let contract = Contract::load()?;
        let lifecycle = Lifecycle::from_contract(&schema()?)?;
        let mut ids = Vec::new();
        let photo = |hex: char| format!("media/listing-photo/sha256/{}.jpg", hex.to_string().repeat(64));
        let public = photo('c').replace("listing-photo", "display");
        // Closed 200 days ago, closed today, open 200 days ago: only the first is past its period. It shares a photo
        // with the second, which keeps that one.
        for (status, age_days, photos) in [
            ("closed", 200, vec![photo('a'), photo('b')]),
            ("closed", 0, vec![photo('b')]),
            ("published", 200, vec![]),
        ] {
            let id = Uuid::now_v7();
            let now = json!(chrono::Utc::now());
            let mut listing = fields();
            listing["listing_id"] = json!(id);
            listing["version"] = json!(1);
            listing["status"] = json!(status);
            listing["updated_at"] = now.clone();
            listing["published_at"] = now;
            listing["photos"] = json!(photos);
            assert!(append_in(&mut *pool.acquire().await?, &contract, &listing, Some(Uuid::now_v7()), None, None, None, false, &SEEDED).await?);
            sqlx::query("UPDATE listing.listing_version SET recorded_at = now() - make_interval(days => $2) WHERE listing_id = $1")
                .bind(id)
                .bind(age_days)
                .execute(&pool)
                .await?;
            ids.push(id);
        }

        // A version from before the private photo form, which the contract no longer takes.
        sqlx::query("UPDATE listing.listing_version SET attributes = attributes || jsonb_build_object('photos', jsonb_build_array($2::text)) WHERE listing_id = $1")
            .bind(ids[2])
            .bind(&public)
            .execute(&pool)
            .await?;
        let left = foundation_listing_api::rehome::left_keys(&pool, "media/listing-photo/sha256/").await?;
        assert_eq!(left, [public, photo('c')], "the old public address is purged, and the one it moved to");
        assert_eq!(photos_past_retention(&pool, &keep()).await?, vec![photo('a')], "the shared photo stays");
        let erased = erase_owners(&pool, &contract, &lifecycle, &[], &keep()).await?;
        assert_eq!(erased, Erased { listings_expired: 1, ..Erased::default() });
        assert_eq!(photos_past_retention(&pool, &keep()).await?, Vec::<String>::new());
        let left: Vec<Uuid> = sqlx::query_scalar("SELECT DISTINCT listing_id FROM listing.listing_version ORDER BY listing_id")
            .fetch_all(&pool)
            .await?;
        assert_eq!(left, ids[1..].to_vec());
        let events: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT (payload->>'listing_id')::uuid FROM listing.outbox_event WHERE type = $1 ORDER BY 1",
        )
        .bind(foundation_listing_api::VERSION_APPENDED)
        .fetch_all(&pool)
        .await?;
        assert_eq!(events, ids[1..].to_vec(), "its events go with it");
        let again = erase_owners(&pool, &contract, &lifecycle, &[], &keep()).await?;
        assert_eq!(again.listings_expired, 0);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_stopped_offices_listings_pause_and_show_again_when_it_opens() -> TestResult<()> {
    run_in_disposable_database("listing_hold", |pool| async move {
        MIGRATOR.run(&pool).await?;
        // The test's login writes the standing source here, as foundation_listing_holder does on AWS; the listing
        // source for the versions it starts from.
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('standing', session_user), ('listing', session_user)")
            .execute(&pool)
            .await?;
        let contract = Contract::load()?;
        let lifecycle = Lifecycle::from_contract(&schema()?)?;
        let (office, firm, broker, owner) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        acts(&pool, broker, Some(office)).await?;
        acts(&pool, owner, None).await?;
        let mut ids = Vec::new();
        for (by, brokerage, business) in [(broker, Some(office), None), (owner, None, Some(firm))] {
            let id = Uuid::now_v7();
            let now = json!(chrono::Utc::now());
            let mut listing = fields();
            listing["listing_id"] = json!(id);
            listing["version"] = json!(1);
            listing["status"] = json!("published");
            listing["updated_at"] = now.clone();
            listing["published_at"] = now;
            assert!(append_in(&mut *pool.acquire().await?, &contract, &listing, Some(by), brokerage, business, None, false, &SEEDED).await?);
            ids.push(id);
        }
        assert_eq!(listers(&pool).await?, Listers { brokerages: vec![office], businesses: vec![firm] });
        assert!(hold(&pool, &contract, &lifecycle, &[office], &[office]).await.is_err(), "stopped and open at once");
        let app = app_without_writes(pool.clone())?;
        let (paused, other) = (format!("/v1/listings/{}", ids[0]), format!("/v1/listings/{}", ids[1]));

        // The stopped office's listing pauses and is shown to no one; the open business's stays; again changes nothing.
        assert_eq!(hold(&pool, &contract, &lifecycle, &[office], &[firm]).await?, Holding { paused: 1, resumed: 0 });
        assert_eq!(hold(&pool, &contract, &lifecycle, &[office], &[firm]).await?, Holding::default());
        assert_eq!(ask(&app, Method::GET, &paused, None, None, None).await?.0, StatusCode::NOT_FOUND);
        assert_eq!(ask(&app, Method::GET, &other, None, None, None).await?.0, StatusCode::OK);
        assert_eq!(listers(&pool).await?, Listers { brokerages: vec![office], businesses: vec![firm] }, "a paused one too");

        // Open again, it is published again.
        assert_eq!(hold(&pool, &contract, &lifecycle, &[], &[office, firm]).await?, Holding { paused: 0, resumed: 1 });
        assert_eq!(ask(&app, Method::GET, &paused, None, None, None).await?.0, StatusCode::OK);
        let actions: Vec<String> =
            sqlx::query_scalar("SELECT action FROM listing.audit_event WHERE source = 'standing' ORDER BY event_id")
                .fetch_all(&pool)
                .await?;
        assert_eq!(actions, ["listing.pause", "listing.resume"]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn erasure_closes_a_leaving_members_listings_hands_their_offices_over_once_and_audits_ids_only(
) -> TestResult<()> {
    run_in_disposable_database("listing_erase_owner", |pool| async move {
        MIGRATOR.run(&pool).await?;
        // The test's login writes the erasure source here, as foundation_listing_eraser does on AWS.
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('erasure', session_user)")
            .execute(&pool)
            .await?;
        let contract = Contract::load()?;
        let lifecycle = Lifecycle::from_contract(&schema()?)?;
        let (leaving, staying, office) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        acts(&pool, staying, Some(office)).await?;
        let mut ids = Vec::new();
        // Written under an older contract: the closed version keeps it.
        let older = format!("{}#older", contract.id);
        for (owner, status, brokerage) in [
            (leaving, "draft", None),
            (leaving, "published", None),
            (leaving, "closed", None),
            (staying, "draft", None),
            (leaving, "published", Some(office)),
        ] {
            let id = Uuid::now_v7();
            let now = json!(chrono::Utc::now());
            let mut listing = fields();
            listing["listing_id"] = json!(id);
            listing["version"] = json!(1);
            listing["status"] = json!(status);
            listing["updated_at"] = now.clone();
            if status != "draft" {
                listing["published_at"] = now;
            }
            assert!(append_in(&mut *pool.acquire().await?, &contract, &listing, Some(owner), brokerage, None, Some(&older), false, &SEEDED).await?);
            ids.push(id);
        }

        // The leaving member's open listings close and their office's is handed over to the office, still published;
        // the closed one and the other member's stay; a second run changes nothing.
        let erased = erase_owners(&pool, &contract, &lifecycle, &[leaving, leaving], &keep()).await?;
        assert_eq!(
            erased,
            Erased { owners: 1, listings_closed: 2, listings_handed_over: 1, already_closed: 1, ..Erased::default() }
        );
        let again = erase_owners(&pool, &contract, &lifecycle, &[leaving], &keep()).await?;
        assert_eq!(again, Erased { owners: 1, listings_closed: 0, already_closed: 3, ..Erased::default() });
        let kept: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.listing_version WHERE status = 'closed' AND version = 2 AND contract = $1",
        )
        .bind(&older)
        .fetch_one(&pool)
        .await?;
        assert_eq!(kept, 2, "a closed version keeps its listing's contract");
        let newest: Vec<(Uuid, String, i32, Option<Uuid>)> = sqlx::query_as(
            "SELECT listing_id, status, version, owner_member_id FROM listing.listing_current ORDER BY listing_id",
        )
        .fetch_all(&pool)
        .await?;
        let statuses = [
            ("closed", 2, Some(leaving)),
            ("closed", 2, Some(leaving)),
            ("closed", 1, Some(leaving)),
            ("draft", 1, Some(staying)),
            ("published", 2, None),
        ];
        let expected: Vec<_> = ids
            .iter()
            .zip(statuses)
            .map(|(id, (status, version, owner))| (*id, status.to_owned(), version, owner))
            .collect();
        assert_eq!(newest, expected);
        let (_, _, published) = ask(&app_without_writes(pool.clone())?, Method::GET, &format!("/v1/listings/{}", ids[1]), None, None, None).await?;
        assert_eq!(published, Value::Null, "a closed listing is shown to no one");
        let (_, _, handed) = ask(&app_without_writes(pool.clone())?, Method::GET, &format!("/v1/listings/{}", ids[4]), None, None, None).await?;
        assert_eq!(handed["version"].as_i64(), Some(2), "a handed-over listing stays shown");

        // Each close and hand-over is one audit event of source erasure naming its listing by id, with versions and
        // statuses only.
        let events: Vec<(String, String, String, Value, Value)> = sqlx::query_as(
            "SELECT action, actor_kind, object_id, before, after FROM listing.audit_event WHERE source = 'erasure' ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(events.len(), 3);
        for (action, kind, object, before, after) in &events {
            let erased = if *object == ids[4].to_string() { "listing.hand_over" } else { "listing.erase" };
            assert_eq!((action.as_str(), kind.as_str()), (erased, "system"));
            assert!([ids[0], ids[1], ids[4]].iter().any(|id| id.to_string() == *object));
            let keys = |value: &Value| value.as_object().map(|map| map.keys().cloned().collect::<Vec<_>>());
            assert_eq!(keys(before), Some(vec!["status".to_owned(), "version".to_owned()]));
            assert_eq!(
                keys(after),
                Some(["brokerage_id", "business_id", "status", "version", "written_as", "written_by"].map(str::to_owned).to_vec())
            );
            // The system writes it: no member, nothing but ids.
            assert_eq!((&after["written_by"], &after["written_as"]), (&Value::Null, &json!("system")));
        }
        let closes: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.outbox_event WHERE type = $1 AND payload->>'status' = 'closed' AND (payload->>'version')::int = 2",
        )
        .bind(foundation_listing_api::VERSION_APPENDED)
        .fetch_one(&pool)
        .await?;
        assert_eq!(closes, 2);
        Ok(())
    })
    .await
}

fn app_without_writes(pool: PgPool) -> TestResult<Router> {
    Ok(router(AppState {
        pool,
        places: None,
        queryables: Arc::new(Queryables::from_contract(&schema()?)?),
        writes: None,
        photos: None,
    }))
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_asks_for_so_many_photo_uploads_a_day() -> TestResult<()> {
    run_in_disposable_database("photo_uploads", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let (member, other) = (Uuid::now_v7(), Uuid::now_v7());
        let ask = |who| foundation_listing_api::photo::counted(&pool, who, Uuid::now_v7(), 2);
        // Sent together, they are counted one after another.
        let taken = tokio::try_join!(ask(member), ask(member), ask(member))?;
        assert_eq!(u8::from(taken.0) + u8::from(taken.1) + u8::from(taken.2), 2);
        assert!(ask(other).await?, "another member's count is their own");
        let ended = |leaving: Vec<Uuid>| {
            sqlx::query_scalar::<_, i64>("SELECT listing.photo_uploads_ended($1)").bind(leaving).fetch_one(&pool)
        };
        assert_eq!(ended(vec![]).await?, 0, "the day's rows stay");
        sqlx::query("UPDATE listing.photo_upload SET asked_at = now() - interval '25 hours' WHERE member_id = $1")
            .bind(member)
            .execute(&pool)
            .await?;
        assert!(ask(member).await?, "yesterday's are not counted");
        assert_eq!(ended(vec![]).await?, 2, "yesterday's rows end");
        assert_eq!(ended(vec![other]).await?, 1, "a leaving member's end at once");
        Ok(())
    })
    .await
}

// One story, read top to bottom: a member reports a published listing once, a reviewer finds it waiting and takes the
// listing down, another report restricts the owner, who then lists nothing until it ends.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_report_waits_for_one_decision_that_takes_the_listing_down_or_restricts_its_owner(
) -> TestResult<()> {
    run_in_disposable_database("listing_reports", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (owner, reporter, office) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let owner_token = token(&issuer.uri(), "owner-sub", &[])?;
        let reporter_token = token(&issuer.uri(), "reporter-sub", &[])?;
        let reviewer_token = token(&issuer.uri(), "reviewer-sub", &["Operator"])?;
        // A second 대표 of the same business: a restriction of the business holds them too.
        let partner = Uuid::now_v7();
        let partner_token = token(&issuer.uri(), "partner-sub", &[])?;
        let members = members(
            &[(owner_token.as_str(), owner), (reporter_token.as_str(), reporter), (partner_token.as_str(), partner)],
            office,
            &[],
        )
        .await;
        // The owner lists directly, as the business they represent: a restriction still holds them (no office).
        let firm = Uuid::now_v7();
        represents(&members, firm, owner).await;
        represents(&members, firm, partner).await;
        acts(&pool, owner, None).await?;
        let direct = format!("/v1/listings?business_id={firm}");
        let app = app(pool.clone(), &issuer, &members)?;
        let (owner_t, reporter_t, reviewer_t) =
            (Some(owner_token.as_str()), Some(reporter_token.as_str()), Some(reviewer_token.as_str()));

        // Two published listings of the owner.
        let mut ids = Vec::new();
        for _ in 0..2 {
            let (_, _, draft) = ask(&app, Method::POST, &direct, owner_t, None, Some(&fields())).await?;
            let one = format!("/v1/listings/{}", draft["listing_id"].as_str().ok_or("no id")?);
            assert_eq!(ask(&app, Method::POST, &format!("{one}:submit"), owner_t, Some("\"1\""), None).await?.0, StatusCode::OK);
            assert_eq!(ask(&app, Method::POST, &format!("{one}:publish"), reviewer_t, Some("\"2\""), None).await?.0, StatusCode::OK);
            ids.push(one);
        }
        let reports = format!("{}/reports", ids[0]);
        let fake = json!({ "reason": "fake_listing", "memo": "전화하니 없는 매물이래요" });

        // Only a member reports, not the owner, with one of the contract's reasons; a draft is no one's to report.
        assert_eq!(ask(&app, Method::POST, &reports, None, None, Some(&fake)).await?.0, StatusCode::UNAUTHORIZED);
        assert_eq!(ask(&app, Method::POST, &reports, owner_t, None, Some(&fake)).await?.0, StatusCode::FORBIDDEN);
        assert_eq!(
            ask(&app, Method::POST, &reports, reporter_t, None, Some(&json!({ "reason": "nope" }))).await?.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        // A field the contract has not is refused, not dropped.
        assert_eq!(
            ask(&app, Method::POST, &reports, reporter_t, None, Some(&json!({ "reason": "other", "x": 1 }))).await?.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let (filed, _, first) = ask(&app, Method::POST, &reports, reporter_t, None, Some(&fake)).await?;
        assert_eq!(filed, StatusCode::CREATED);
        let first = first["report_id"].as_str().ok_or("no report id")?.to_owned();
        // A second report of the same listing waits behind the first.
        assert_eq!(ask(&app, Method::POST, &reports, reporter_t, None, Some(&fake)).await?.0, StatusCode::CONFLICT);

        // The reviewer finds it waiting; a member reads no queue.
        assert_eq!(ask(&app, Method::GET, "/v1/review/reports", reporter_t, None, None).await?.0, StatusCode::FORBIDDEN);
        let (_, _, queue) = ask(&app, Method::GET, "/v1/review/reports", reviewer_t, None, None).await?;
        assert_eq!(queue["reports"][0]["report_id"].as_str(), Some(first.as_str()));
        assert_eq!(queue["reports"][0]["memo"].as_str(), Some("전화하니 없는 매물이래요"));

        // A decision other than dismiss gives its note; take_down closes the published listing; a second decision is refused.
        let decide = format!("/v1/review/reports/{first}:decide");
        for refused in [
            json!({ "decision": "take_down" }),
            json!({ "decision": "take_down", "note": "가".repeat(2001) }),
            json!({ "decision": "take_down", "note": "확인", "x": 1 }),
        ] {
            assert_eq!(
                ask(&app, Method::POST, &decide, reviewer_t, None, Some(&refused)).await?.0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        let (decided, _, taken) = ask(&app, Method::POST, &decide, reviewer_t, None,
            Some(&json!({ "decision": "take_down", "note": "현장 확인: 없는 매물" }))).await?;
        assert_eq!((decided, taken["report"]["decision"]["decision"].as_str()), (StatusCode::OK, Some("take_down")));
        assert_eq!(taken["listing"]["status"].as_str(), Some("closed"));
        let kept: Option<Uuid> = sqlx::query_scalar(
            "SELECT business_id FROM listing.listing_current WHERE listing_id = $1::uuid",
        )
        .bind(taken["listing"]["listing_id"].as_str())
        .fetch_one(&pool)
        .await?;
        assert_eq!(kept, Some(firm), "the take-down keeps who listed it");
        assert_eq!(ask(&app, Method::GET, &ids[0], None, None, None).await?.0, StatusCode::NOT_FOUND);
        assert_eq!(
            ask(&app, Method::POST, &decide, reviewer_t, None, Some(&json!({ "decision": "dismiss" }))).await?.0,
            StatusCode::CONFLICT
        );

        // A report of the other listing restricts the owner for one of the contract's days.
        let (_, _, second) = ask(&app, Method::POST, &format!("{}/reports", ids[1]), reporter_t, None,
            Some(&json!({ "reason": "wrong_price" }))).await?;
        let decide = format!("/v1/review/reports/{}:decide", second["report_id"].as_str().ok_or("no report id")?);
        assert_eq!(
            ask(&app, Method::POST, &decide, reviewer_t, None, Some(&json!({ "decision": "restrict", "note": "반복", "days": 5 }))).await?.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let (restricted, _, held) = ask(&app, Method::POST, &decide, reviewer_t, None,
            Some(&json!({ "decision": "restrict", "note": "반복 위반", "days": 7 }))).await?;
        assert_eq!(restricted, StatusCode::OK);
        assert_eq!(held["owner_restrictions"].as_array().map(Vec::len), Some(1));
        // The restricted owner lists nothing new and submits nothing until it ends.
        let (refused, _, why) = ask(&app, Method::POST, &direct, owner_t, None, Some(&fields())).await?;
        assert_eq!(refused, StatusCode::FORBIDDEN);
        assert!(why["detail"].as_str().is_some_and(|detail| detail.starts_with("posting is restricted until")));
        // Nor does the business through its other 대표.
        let partner_t = Some(partner_token.as_str());
        let (refused, _, why) = ask(&app, Method::POST, &direct, partner_t, None, Some(&fields())).await?;
        assert_eq!(refused, StatusCode::FORBIDDEN);
        assert!(why["detail"].as_str().is_some_and(|detail| detail.starts_with("posting is restricted until")));
        // Nor does it rewrite the listing it keeps published: an edit that stays out is posting too.
        let (_, _, live) = ask(&app, Method::GET, &ids[1], None, None, None).await?;
        let tag = format!("\"{}\"", live["version"].as_i64().ok_or("no version")?);
        let (refused, _, why) = ask(&app, Method::PUT, &ids[1], owner_t, Some(&tag), Some(&fields())).await?;
        assert_eq!(refused, StatusCode::FORBIDDEN);
        assert!(why["detail"].as_str().is_some_and(|detail| detail.starts_with("posting is restricted until")));

        // Each report and decision is one audit event and one outbox event; the take-down is a reviewer's close.
        let actions: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM listing.audit_event WHERE source = 'listing' AND action NOT IN ('listing.create', 'listing.submit', 'listing.publish') ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(actions, ["listing_report.file", "listing.close", "listing_report.decide", "listing_report.file", "listing_report.decide"]);
        let events: Vec<(String, i64)> = sqlx::query_as(
            "SELECT type, count(*) FROM listing.outbox_event WHERE type LIKE 'listing_report.%' GROUP BY type ORDER BY type",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(events, [("listing_report.decided.v1".to_owned(), 2), ("listing_report.filed.v1".to_owned(), 2)]);

        // A decided report leaves once its period from the decision ends, with its decision and its events.
        let ended: i32 = sqlx::query_scalar("SELECT listing.listing_reports_past_retention(1)").fetch_one(&pool).await?;
        assert_eq!(ended, 0, "decided today");
        sqlx::query("UPDATE listing.listing_report_decision SET decided_at = now() - interval '2 days' WHERE report_id = $1::uuid")
            .bind(&first)
            .execute(&pool)
            .await?;
        let ended: i32 = sqlx::query_scalar("SELECT listing.listing_reports_past_retention(1)").fetch_one(&pool).await?;
        assert_eq!(ended, 1);
        let left: (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM listing.listing_report), \
                    (SELECT count(*) FROM listing.outbox_event WHERE type LIKE 'listing_report.%')",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(left, (1, 2), "the other report and its two events stay");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_assistants_listing_is_its_offices_representatives_or_the_offices_alone(
) -> TestResult<()> {
    run_in_disposable_database("listing_assistant", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (assistant, representative, office, leaderless) =
            (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let assistant_t = token(&issuer.uri(), "assistant-sub", &["Broker"])?;
        let members = members(&[(assistant_t.as_str(), assistant)], office, &[]).await;
        for (brokerage, head) in [(office, Some(representative)), (leaderless, None)] {
            Mock::given(method("GET"))
                .and(path(format!("/v1/brokerages/{brokerage}/members/{assistant}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "brokerage_id": brokerage, "member_id": assistant, "role": "assistant",
                    "suspended": false, "representative_member_id": head })))
                .mount(&members)
                .await;
        }
        let app = app(pool.clone(), &issuer, &members)?;
        let owner_of = |listing: Value| {
            let pool = pool.clone();
            async move {
                let id = listing["listing_id"].as_str().ok_or("no id")?.to_owned();
                let owner: Option<Uuid> =
                    sqlx::query_scalar("SELECT owner_member_id FROM listing.listing_current WHERE listing_id = $1::uuid")
                        .bind(id)
                        .fetch_one(&pool)
                        .await?;
                TestResult::Ok(owner)
            }
        };

        let (made, _, listing) =
            ask(&app, Method::POST, &format!("/v1/listings?brokerage_id={office}"), Some(&assistant_t), None, Some(&fields()))
                .await?;
        assert_eq!(made, StatusCode::CREATED);
        assert_eq!(owner_of(listing).await?, Some(representative));
        let (made, _, listing) =
            ask(&app, Method::POST, &format!("/v1/listings?brokerage_id={leaderless}"), Some(&assistant_t), None, Some(&fields()))
                .await?;
        assert_eq!(made, StatusCode::CREATED);
        assert_eq!(owner_of(listing).await?, None);
        // The audit still names who wrote each.
        let writers: Vec<String> =
            sqlx::query_scalar("SELECT actor_subject FROM listing.audit_event WHERE source = 'listing'").fetch_all(&pool).await?;
        assert_eq!(writers, vec!["assistant-sub".to_owned(), "assistant-sub".to_owned()]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn each_version_names_its_writer_and_only_the_offices_representative_reads_the_activity(
) -> TestResult<()> {
    run_in_disposable_database("listing_activity", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (assistant, representative, office) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let assistant_t = token(&issuer.uri(), "assistant-sub", &["Broker"])?;
        let representative_t = token(&issuer.uri(), "representative-sub", &["Broker"])?;
        let members = members(
            &[(assistant_t.as_str(), assistant), (representative_t.as_str(), representative)],
            office,
            &[],
        )
        .await;
        for (member, role) in [(assistant, "assistant"), (representative, "representative")] {
            Mock::given(method("GET"))
                .and(path(format!("/v1/brokerages/{office}/members/{member}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "brokerage_id": office, "member_id": member, "role": role,
                    "suspended": false, "representative_member_id": representative })))
                .mount(&members)
                .await;
        }
        let app = app(pool.clone(), &issuer, &members)?;
        let (made, _, listing) =
            ask(&app, Method::POST, &format!("/v1/listings?brokerage_id={office}"), Some(&assistant_t), None, Some(&fields()))
                .await?;
        assert_eq!(made, StatusCode::CREATED);
        let activity = format!("/v1/listings/activity?brokerage_id={office}");

        let (read, _, answer) = ask(&app, Method::GET, &activity, Some(&representative_t), None, None).await?;
        assert_eq!(read, StatusCode::OK);
        assert_eq!(
            answer["versions"],
            json!([{
                "listing_id": listing["listing_id"], "version": 1, "action": "create",
                "written_by": assistant, "written_as": "assistant", "status": listing["status"],
                "recorded_at": answer["versions"][0]["recorded_at"],
            }])
        );
        assert_eq!(answer["next_cursor"], Value::Null);
        let (read, _, _) = ask(&app, Method::GET, &activity, Some(&assistant_t), None, None).await?;
        assert_eq!(read, StatusCode::FORBIDDEN, "an assistant reads no office's activity");
        // The audit event says the same.
        let after: Value =
            sqlx::query_scalar("SELECT after FROM listing.audit_event WHERE source = 'listing'").fetch_one(&pool).await?;
        assert_eq!((&after["written_by"], &after["written_as"]), (&json!(assistant), &json!("assistant")));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_place_not_had_in_time_waits_and_the_service_asks_again() -> TestResult<()> {
    run_in_disposable_database("listing_placing", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (broker, office) = (Uuid::now_v7(), Uuid::now_v7());
        let broker_t = token(&issuer.uri(), "broker-sub", &["Broker"])?;
        let members = members(&[(broker_t.as_str(), broker)], office, &[broker]).await;
        let app = app(pool.clone(), &issuer, &members)?;
        // The data API is down for the write (one ask: the primary and the asset name one PNU), then answers.
        let late = "9999910100100030000";
        Mock::given(method("GET"))
            .and(path("/v1/places:lookup"))
            .and(query_param("pnu", late))
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&members)
            .await;
        placed(&members, late, "place-late").await;
        let mut fields = fields();
        fields["primary_pnu"] = json!(late);
        fields["assets"][0]["pnu"] = json!(late);
        let (created, _, draft) =
            ask(&app, Method::POST, &format!("/v1/listings?brokerage_id={office}"), Some(&broker_t), None, Some(&fields)).await?;
        assert_eq!(created, StatusCode::CREATED);
        assert_eq!((&draft["place_id"], draft["place_unresolved_reason"].as_str()), (&Value::Null, Some("pending")));
        let id: Uuid = draft["listing_id"].as_str().ok_or("no id")?.parse()?;
        let drafted = newest(&pool, id).await?.ok_or("no listing")?["updated_at"].clone();

        let (contract, lifecycle, lookup) = (Contract::load()?, Lifecycle::from_contract(&schema()?)?, Lookup::new(&members.uri())?);
        let mut asked = std::collections::BTreeMap::new();
        assert_eq!(reask(&pool, &contract, &lifecycle, &lookup, &mut asked).await?, Placing { asked: 1, placed: 1 });
        let now = newest(&pool, id).await?.ok_or("no listing")?;
        assert_eq!(
            (now["version"].as_i64(), now["status"].as_str(), now["place_id"].as_str(), now["assets"][0]["place_id"].as_str()),
            (Some(2), Some("draft"), Some("place-late"), Some("place-late")),
            "a place version, the status kept"
        );
        assert_eq!(now["updated_at"], drafted, "placing is no edit: the date stays");
        let source: String = sqlx::query_scalar(
            "SELECT source FROM listing.audit_event WHERE action = 'listing.place' AND object_id = $1",
        )
        .bind(id.to_string())
        .fetch_one(&pool)
        .await?;
        assert_eq!(source, "listing");
        assert_eq!(reask(&pool, &contract, &lifecycle, &lookup, &mut asked).await?, Placing::default(), "nothing waits");
        Ok(())
    })
    .await
}

#[path = "writes/review.rs"]
mod review;
