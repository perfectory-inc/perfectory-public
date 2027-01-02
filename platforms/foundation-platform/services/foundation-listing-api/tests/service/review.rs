//! What staff decide of a listing: to let it out, to send it back, to take it down, and on a member's report of it.

use axum::http::StatusCode;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use serde_json::{json, Value};
use uuid::Uuid;
use wiremock::{
    matchers::{method, path},
    Mock, ResponseTemplate,
};

use crate::stage::{approve, land, land_but, As, Stage, ERASER, OTHER_PNU, PNU};

fn case_of(listing: Uuid) -> String {
    format!("/v1/staff/cases/listing/{listing}")
}

/// The actions a case offers, each with why it may not be taken now.
fn offered(case: &Value) -> Vec<(String, Option<String>)> {
    let actions = case["actions"].as_array().into_iter().flatten();
    actions
        .map(|one| {
            let word = |value: &Value| value.as_str().map(str::to_owned);
            (
                word(&one["action"]).unwrap_or_default(),
                word(&one["refused"]["code"]),
            )
        })
        .collect()
}

/// Every owner of the title deed staff opened in this review has agreed, and no paper waits to be painted.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_direct_listing_goes_out_only_on_the_papers_staff_opened() -> TestResult {
    run_in_production_database("listing_ownership", |admin| async move {
        let stage = Stage::new(admin).await?;
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        let listing = stage.draft(owner, firm, &land()).await?;
        stage.step(owner, listing, "submit", None).await?.ok()?;
        assert_eq!(stage.get(As::Member(owner), &case_of(listing)).await?.status, StatusCode::UNAUTHORIZED);
        assert_eq!(stage.get(As::Member(owner), "/v1/staff/listings").await?.status, StatusCode::UNAUTHORIZED);
        assert_eq!(stage.get(As::Reviewer, "/v1/staff/listings").await?.listed(), [listing]);

        let papers = |opened: bool, unpainted: bool| {
            json!({ "title_deed": opened, "unpainted": unpainted, "owners": 1,
                    "powers_of_attorney": [], "seal_certificates": [] })
        };
        let reject = json!({ "action": "reject", "reason": "등기부가 다른 땅입니다" });
        stage.papers(&papers(false, false), 3).await;
        assert_eq!(stage.decide(listing, &approve(), None).await?.refused(), (409, "title_deed_unopened"));
        stage.papers(&papers(true, true), 2).await;
        for decision in [approve(), reject.clone()] {
            assert_eq!(stage.decide(listing, &decision, None).await?.refused(), (409, "paper_unpainted"));
        }
        let case = stage.get(As::Reviewer, &case_of(listing)).await?.ok()?;
        let unpainted = Some("paper_unpainted".to_owned());
        assert_eq!(offered(&case), [("approve".to_owned(), unpainted.clone()), ("reject".to_owned(), unpainted)]);
        stage.papers(&papers(true, false), 1).await;
        let no_word = json!({ "action": "approve" });
        assert_eq!(stage.decide(listing, &no_word, None).await?.refused(), (409, "owner_uncovered"));
        let approved = stage.decide(listing, &approve(), Some("확인함")).await?.ok()?;
        assert_eq!(approved["listing"]["listing"]["real_ownership_verified"], true);
        let said: Value = sqlx::query_scalar("SELECT after FROM audit.event WHERE action = 'listing.approve'")
            .fetch_one(&stage.admin)
            .await?;
        assert_eq!(said["owners"], json!(["self"]));
        let note: String = sqlx::query_scalar("SELECT note FROM listing.staff_act WHERE listing_id = $1")
            .bind(listing)
            .fetch_one(&stage.admin)
            .await?;
        assert_eq!(note, "확인함");
        stage.keeps_no_word(&["확인함"]).await?;

        // Asked since the version under review: a look before it was sent there is none of it.
        let sent: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
            "SELECT updated_at FROM listing.listing_version WHERE listing_id = $1 AND revision = 'in_review'",
        )
        .bind(listing)
        .fetch_one(&stage.admin)
        .await?;
        let asked = stage.others.received_requests().await.ok_or("no requests kept")?;
        let asked = asked.iter().rfind(|ask| ask.url.path().ends_with("/ownership/opened")).ok_or("not asked")?;
        let since = asked.url.query_pairs().find(|(name, _)| name == "since").ok_or("no since")?.1.into_owned();
        assert_eq!(since.parse::<chrono::DateTime<chrono::Utc>>()?, sent);
        Ok(())
    })
    .await
}

/// The list names a listing by what its screen shows and no more, one its lister keeps to themselves too, and the case
/// says the number and the area of each parcel left out: the screen asks no one else for them.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_waiting_listing_is_named_in_the_list_and_told_whole_in_its_case() -> TestResult {
    run_in_production_database("listing_waiting", |admin| async move {
        let stage = Stage::new(admin).await?;
        let left_out = "00000000-0000-5000-8000-000000000002";
        let divided = "00000000-0000-5000-8000-000000000003";
        for (at, document) in [
            (
                format!("/v1/places/{left_out}"),
                json!({ "status": "current", "current_code": OTHER_PNU }),
            ),
            (
                format!("/v1/parcels/by-pnu/{OTHER_PNU}"),
                json!({ "characteristics": { "area_m2": 330.5 } }),
            ),
            // Divided since: no parcel stands there under a number.
            (
                format!("/v1/places/{divided}"),
                json!({ "status": "historic", "now_at": left_out }),
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(at))
                .respond_with(ResponseTemplate::new(200).set_body_json(document))
                .mount(&stage.others)
                .await;
        }
        let (owner, stranger) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let fields = land_but(&json!({
            "category": "factory",
            "visibility": "private",
            "description": { "type": "doc", "content": [] },
            "spaces": [{ "pnu": PNU, "building_register_key": "9" }],
            "excluded_place_ids": [left_out, divided, "../regions"],
        }));
        let listing = stage.draft(owner, firm, &fields).await?;
        stage.step(owner, listing, "submit", None).await?.ok()?;

        let page = stage.get(As::Reviewer, "/v1/staff/listings").await?.ok()?;
        let case = stage.get(As::Reviewer, &case_of(listing)).await?.ok()?;
        let updated_at = &case["listing"]["listing"]["updated_at"];
        assert_eq!(
            page["items"],
            json!([{
                "listing": { "listing_id": listing, "updated_at": updated_at, "category": "factory",
                             "deal_type": "sale", "scope": "all", "sale_price_krw": 1_000_000_000 },
                "address": null,
                "pnu": PNU,
                "parcels": 1,
            }])
        );
        assert_eq!(
            case["left_out"],
            json!([
                { "place_id": left_out, "pnu": OTHER_PNU, "area_m2": 330.5 },
                { "place_id": divided, "pnu": null, "area_m2": null },
            ])
        );
        // Its lister keeps it to themselves, and what staff read of it is no member's.
        assert!(!stage.sees(As::Member(stranger), listing).await?);
        for uri in ["/v1/staff/listings", &case_of(listing)] {
            for who in [As::Guest, As::Member(owner), As::Member(stranger)] {
                assert_eq!(
                    stage.get(who, uri).await?.status,
                    StatusCode::UNAUTHORIZED,
                    "{who:?} {uri}"
                );
            }
            assert_eq!(
                stage.get(As::Agent, uri).await?.refused(),
                (403, "role_missing"),
                "{uri}"
            );
        }
        Ok(())
    })
    .await
}

/// A reviewer decides on what they read: anything that changed since makes them read again. A rejection's reason is its
/// lister's until they send it back, and what a reviewer was not asked for is no button.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_decision_is_on_the_case_as_it_was_read() -> TestResult {
    run_in_production_database("listing_case", |admin| async move {
        let stage = Stage::new(admin).await?;
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        let listing = stage.draft(owner, firm, &land()).await?;
        stage.step(owner, listing, "submit", None).await?.ok()?;
        let old = stage.get(As::Reviewer, &case_of(listing)).await?.ok()?["fingerprint"].take();
        stage.step(owner, listing, "withdraw", None).await?.ok()?;
        stage.step(owner, listing, "submit", None).await?.ok()?;
        let late = json!({ "fingerprint": old, "decision": approve() });
        assert_eq!(
            stage
                .post(As::Reviewer, &case_of(listing), &late)
                .await?
                .refused(),
            (409, "case_changed")
        );

        let reason = "사진이 다른 땅입니다";
        let empty = json!({ "action": "reject", "reason": " " });
        assert_eq!(
            stage.decide(listing, &empty, None).await?.refused(),
            (422, "bad_decision")
        );
        stage
            .decide(
                listing,
                &json!({ "action": "reject", "reason": reason, "to_mend": ["photos", "address", "photos"] }),
                None,
            )
            .await?
            .ok()?;
        let mine = format!("/v1/listings/{listing}?view=mine");
        let told = |body: Value| body["state"]["rejection_reason"].clone();
        let back = stage.get(As::Member(owner), &mine).await?.ok()?;
        assert_eq!(
            back["state"]["to_mend"],
            json!(["address", "photos"]),
            "each place once"
        );
        assert_eq!(told(back), reason);
        stage.edit(owner, listing, &land()).await?.ok()?;
        assert_eq!(
            told(stage.get(As::Member(owner), &mine).await?.ok()?),
            reason,
            "while they mend it"
        );
        stage.step(owner, listing, "submit", None).await?.ok()?;
        assert_eq!(
            told(stage.get(As::Member(owner), &mine).await?.ok()?),
            Value::Null
        );

        // Its business stopped, or its owner was suspended, after it was sent.
        stage.stands(firm, "paused").await?;
        assert_eq!(
            stage.decide(listing, &approve(), None).await?.refused(),
            (403, "organization_not_open")
        );
        stage.stands(firm, "open").await?;
        let partner = stage.member().await?;
        stage.joins(partner, firm, "representative").await?;
        stage.suspend(owner, true).await?;
        assert_eq!(
            stage.decide(listing, &approve(), None).await?.refused(),
            (403, "lister_suspended")
        );
        stage.suspend(owner, false).await?;
        stage.decide(listing, &approve(), None).await?.ok()?;
        let case = stage.get(As::Reviewer, &case_of(listing)).await?.ok()?;
        assert_eq!(offered(&case), [("close".to_owned(), None)]);
        stage
            .decide(
                listing,
                &json!({ "action": "close", "reason": "거래됨" }),
                None,
            )
            .await?
            .ok()?;
        assert!(!stage.sees(As::Guest, listing).await?);
        Ok(())
    })
    .await
}

/// Every read of staff the document names is on record once.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn every_read_of_staff_is_on_record_once() -> TestResult {
    run_in_production_database("listing_staff_looks", |admin| async move {
        let stage = Stage::new(admin).await?;
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        let listing = stage.draft(owner, firm, &land()).await?;
        stage.step(owner, listing, "submit", None).await?.ok()?;
        let document = foundation_listing_api::openapi_document()?;
        let mut reads = 0;
        for (path, operations) in document["paths"].as_object().ok_or("no paths")? {
            if !operations["get"]["security"][0]["staffToken"].is_array() {
                continue;
            }
            let asked = path.replace("{listing_id}", &listing.to_string());
            stage.get(As::Reviewer, &asked).await?.ok()?;
            let looks: Vec<Value> = sqlx::query_scalar(
                "SELECT after FROM audit.event WHERE source = 'listing' AND after->>'route' = $1",
            )
            .bind(format!("GET {path}"))
            .fetch_all(&stage.admin)
            .await?;
            assert_eq!(looks.len(), 1, "{path}");
            if path == "/v1/staff/listings" {
                assert_eq!(looks[0]["seen"], json!({ "listing_id": [listing] }));
            }
            reads += 1;
        }
        assert!(reads >= 3, "{reads}");
        Ok(())
    })
    .await
}

/// What is out is taken down whatever its newest version waits for, for good; a decided report has no second decision.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_report_takes_a_listing_down_whatever_it_waits_for() -> TestResult {
    run_in_production_database("listing_take_down", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, reporter) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        let reject = json!({ "action": "reject", "reason": "다른 땅" });
        for waiting in ["none", "in_review", "rejected"] {
            let listing = stage.shown(owner, firm, &land()).await?;
            if waiting != "none" {
                stage.edit(owner, listing, &moved).await?.ok()?;
            }
            if waiting == "rejected" {
                stage.decide(listing, &reject, None).await?.ok()?;
            }
            assert_eq!(stage.state(listing).await?.1, waiting);
            assert!(
                stage.sees(As::Guest, listing).await?,
                "{waiting}: still out"
            );
            let report = stage.report(reporter, listing, "fake_listing").await?;
            let take_down =
                json!({ "action": "decide_report", "report_id": report, "decision": "take_down" });
            let taken = stage
                .decide(listing, &take_down, Some("없는 매물"))
                .await?
                .ok()?;
            assert_eq!(taken["reports"][0]["decision"]["decision"], "take_down");
            assert_eq!(taken["listing"]["state"]["closed_reason"], "reported");
            assert!(!stage.sees(As::Guest, listing).await?, "{waiting}: gone");
            assert_eq!(
                stage.edit(owner, listing, &moved).await?.refused(),
                (409, "taken_down")
            );
            assert_eq!(
                stage
                    .decide(listing, &take_down, Some("다시"))
                    .await?
                    .refused(),
                (404, "no_such_report")
            );
        }
        let kept: Vec<(bool, Uuid)> =
            sqlx::query_as("SELECT listing_closed, organization_id FROM listing.report_news")
                .fetch_all(&stage.admin)
                .await?;
        assert_eq!(
            kept,
            [(true, firm); 3],
            "what the member service tells its owner"
        );
        Ok(())
    })
    .await
}

/// `decision` with what its lister reads.
fn told_why(mut decision: Value, told: &str) -> Value {
    decision["told"] = json!(told);
    decision
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One report from its filing to its end, in the order it happens.
#[allow(clippy::too_many_lines)]
async fn a_report_waits_for_one_decision_and_a_restriction_holds_the_whole_business() -> TestResult
{
    run_in_production_database("listing_reports", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, partner, reporter) = (stage.member().await?, stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner, partner]).await?;
        let listing = stage.shown(owner, firm, &land()).await?;
        let waiting = stage.draft(owner, firm, &land()).await?;
        stage.step(owner, waiting, "submit", None).await?.ok()?;

        // Only a member who is not its owner reports it, for one of the contract's reasons, once while it waits.
        let reports = format!("/v1/listings/{listing}/reports");
        let fake = json!({ "reason": "fake_listing", "memo": "전화하니 없는 매물이래요" });
        for (who, body, status) in [
            (As::Guest, fake.clone(), 401),
            (As::Member(owner), fake.clone(), 403),
            (As::Member(reporter), json!({ "reason": "nope" }), 422),
            (As::Member(reporter), json!({ "reason": "other", "x": 1 }), 422),
            (As::Member(reporter), json!({ "reason": "other", "memo": "가".repeat(1001) }), 422),
            (As::Member(reporter), fake.clone(), 201),
            (As::Member(reporter), fake, 409),
        ] {
            assert_eq!(stage.post(who, &reports, &body).await?.status, status, "{who:?} {body}");
        }
        let unseen = format!("/v1/listings/{waiting}/reports");
        assert_eq!(stage.post(As::Member(reporter), &unseen, &json!({ "reason": "other" })).await?.status, 404);

        let queue = stage.get(As::Reviewer, "/v1/staff/reports").await?.ok()?["items"][0].take();
        assert_eq!((&queue["listing_id"], &queue["memo"]), (&json!(listing), &json!("전화하니 없는 매물이래요")));
        let report = &queue["report_id"];
        let decision = |name: &str, days: Option<i64>, reasons: &[&str]| {
            json!({ "action": "decide_report", "report_id": report, "decision": name, "days": days, "reasons": reasons })
        };
        let unsaid = json!({ "action": "decide_report", "report_id": report, "decision": "restrict", "days": 7 });
        let with_words = |reasons: &[&str], told: &str| told_why(decision("restrict", Some(7), reasons), told);
        let long = "가".repeat(2001);
        for (wrong, note, code) in [
            (decision("take_down", None, &[]), None, "bad_decision"),
            (decision("take_down", None, &[]), Some(long.as_str()), "bad_decision"),
            (decision("restrict", Some(5), &["other"]), Some("반복"), "bad_report"),
            (decision("restrict", None, &["other"]), Some("반복"), "bad_report"),
            (decision("nope", None, &[]), Some("반복"), "bad_report"),
            // What a restriction is for is staff's to say, of the contract's reasons, and no other decision says any.
            (unsaid, Some("반복"), "bad_decision"),
            (decision("restrict", Some(7), &["wrong_price", "nope"]), Some("반복"), "bad_decision"),
            (decision("take_down", None, &["wrong_price"]), Some("반복"), "bad_decision"),
            // For what the reasons do not name, they write it, and for nothing else.
            (decision("restrict", Some(7), &["wrong_price", "other"]), Some("반복"), "bad_decision"),
            (with_words(&["other"], " \n\u{3000}"), Some("반복"), "bad_decision"),
            (with_words(&["other"], &long), Some("반복"), "bad_decision"),
            (with_words(&["wrong_price"], "사진이 다른 곳입니다"), Some("반복"), "bad_decision"),
        ] {
            assert_eq!(stage.decide(listing, &wrong, note).await?.refused(), (422, code), "{wrong}");
        }
        // Whoever lists for the business reads until when they may not and what staff found, before they fill anything in,
        // and nothing of the report; no one else reads it.
        let restriction = format!("/v1/organizations/{firm}/posting-restriction");
        let free = stage.get(As::Member(partner), &restriction).await?.ok()?;
        assert_eq!(free, json!({ "restricted_until": null, "reasons": [], "told": [] }));
        let found = with_words(&["wrong_price", "other", "wrong_price"], " 사진이 다른 곳입니다 ");
        let held = stage.decide(listing, &found, Some("반복 위반")).await?.ok()?;
        let until = &held["facts"]["restricted_until"];
        assert!(until.is_string());
        let said = json!(["other", "wrong_price"]);
        let decided = &held["reports"][0]["decision"];
        assert_eq!(
            (&decided["reasons"], &decided["told"], &decided["note"]),
            (&said, &json!("사진이 다른 곳입니다"), &json!("반복 위반"))
        );
        for member in [owner, partner] {
            let now = stage.get(As::Member(member), &restriction).await?.ok()?;
            assert_eq!(now, json!({ "restricted_until": until, "reasons": said, "told": ["사진이 다른 곳입니다"] }));
        }
        // One from before staff said what for is for what its report said.
        sqlx::query("UPDATE listing.listing_report_decision SET reasons = NULL").execute(&stage.admin).await?;
        let before = stage.get(As::Member(owner), &restriction).await?.ok()?;
        assert_eq!(before["reasons"], json!(["fake_listing"]));
        assert_eq!(stage.get(As::Member(reporter), &restriction).await?.refused(), (403, "not_their_organization"));
        // It is the owner's own too: another business they list for is held, and its other people are not.
        let second = stage.business(&[owner, reporter]).await?;
        let theirs = format!("/v1/organizations/{second}/posting-restriction");
        for (member, held) in [(owner, until), (reporter, &Value::Null)] {
            assert_eq!(&stage.get(As::Member(member), &theirs).await?.ok()?["restricted_until"], held);
        }
        assert_eq!(held["facts"]["restrictions"].as_array().map(Vec::len), Some(1));
        assert!(stage.sees(As::Guest, listing).await?);
        stage.keeps_no_word(&["사진이 다른 곳입니다", "반복 위반"]).await?;
        // Neither the owner nor the business's other representative puts anything out, nor a reviewer for them.
        let refused = (403, "posting_restricted");
        let create = format!("/v1/listings?organization_id={firm}");
        for member in [owner, partner] {
            assert_eq!(stage.post(As::Member(member), &create, &land()).await?.refused(), refused);
        }
        assert_eq!(stage.edit(owner, listing, &land()).await?.refused(), refused);
        assert_eq!(stage.decide(waiting, &approve(), None).await?.refused(), refused);

        // Once its period from the decision, or from its filing when no one decided, is over, a report ends.
        let eraser = login(&stage.admin, ERASER).await?;
        let ended = || {
            sqlx::query_scalar::<_, i32>("SELECT listing.listing_reports_past_retention(1)").fetch_one(&eraser)
        };
        stage.report(reporter, listing, "wrong_price").await?;
        assert_eq!(ended().await?, 0);
        sqlx::query("UPDATE listing.listing_report SET reported_at = now() - interval '2 days'")
            .execute(&stage.admin)
            .await?;
        assert_eq!(ended().await?, 1, "the one no one decided");
        sqlx::query("UPDATE listing.listing_report_decision SET decided_at = now() - interval '2 days'")
            .execute(&stage.admin)
            .await?;
        assert_eq!(ended().await?, 1);
        Ok(())
    })
    .await
}
