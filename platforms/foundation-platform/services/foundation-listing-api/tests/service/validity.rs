//! Whether a listing is offered still: when it is asked, what begins the asking anew, and what one nobody answers for is.

use axum::http::{Method, StatusCode};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::{
    fields::Contract,
    place::{values, Places},
    validity::{ask, Asked},
};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;
use wiremock::{
    matchers::{method, path},
    Mock, ResponseTemplate,
};

use crate::stage::{approve, land, land_but, Answer, As, Stage, HOLDER, OTHER_PNU, PNU};

const NONE: Asked = Asked {
    asked: 0,
    lapsed: 0,
};

/// The contract with the days counted `from`, or nothing hidden.
fn hiding(from: Option<&str>) -> TestResult<Contract> {
    let mut contract = Contract::load()?;
    contract.validity.lapses_from = from.map(str::parse).transpose()?;
    Ok(contract)
}

/// In how many days `listing` is asked, and whether a question waits.
async fn asked_in(admin: &PgPool, listing: Uuid) -> TestResult<(i32, bool)> {
    Ok(sqlx::query_as(
        "SELECT ask_on - listing.today(), asked_at IS NOT NULL FROM listing.listing WHERE listing_id = $1",
    )
    .bind(listing)
    .fetch_one(admin)
    .await?)
}

/// `listing` was asked `days` ago and nobody answered.
async fn unanswered(admin: &PgPool, listing: Uuid, days: i32) -> TestResult {
    sqlx::query(
        "UPDATE listing.listing SET ask_on = listing.today() - $2, asked_at = now() - make_interval(days => $2) \
         WHERE listing_id = $1",
    )
    .bind(listing)
    .bind(days)
    .execute(admin)
    .await?;
    Ok(())
}

async fn says(stage: &Stage, member: Uuid, listing: Uuid, said: &Value) -> TestResult<Answer> {
    let uri = format!("/v1/listings/{listing}/still-offered");
    stage.post(As::Member(member), &uri, said).await
}

async fn mine(stage: &Stage, member: Uuid, listing: Uuid) -> TestResult<Value> {
    let uri = format!("/v1/listings/{listing}?view=mine");
    Ok(stage.get(As::Member(member), &uri).await?.ok()?["state"].take())
}

// One story, read top to bottom: each step stands on the one before.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_nobody_answers_for_is_shown_no_more_until_someone_does() -> TestResult {
    run_in_production_database("listing_unanswered", |admin| async move {
        let stage = Stage::new(admin).await?;
        let pool = login(&stage.admin, HOLDER).await?;
        let (asks, hides) = (hiding(None)?, hiding(Some("2001-01-01"))?);
        let (owner, other) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let listing = stage.shown(owner, firm, &land()).await?;
        let version = stage.version(listing).await?;
        assert_eq!(asked_in(&stage.admin, listing).await?, (7, false));
        assert_eq!(ask(&pool, &hides).await?, NONE, "it is not the day yet");

        // Its day comes, or came while the run did not.
        sqlx::query("UPDATE listing.listing SET ask_on = listing.today() - 2")
            .execute(&stage.admin)
            .await?;
        assert_eq!(ask(&pool, &hides).await?, Asked { asked: 1, lapsed: 0 });
        assert_eq!(ask(&pool, &hides).await?, NONE, "asked once");
        let told = mine(&stage, owner, listing).await?;
        assert!(told["asked_at"].is_string());
        assert_eq!((&told["needs_answer"], &told["hidden"]), (&json!(false), &Value::Null));
        unanswered(&stage.admin, listing, 16).await?;
        assert_eq!(mine(&stage, owner, listing).await?["needs_answer"], true);

        // The 45th day after the question is the last it is shown.
        for (days, lapsed, seen) in [(45, 0, true), (46, 1, false), (46, 0, false)] {
            unanswered(&stage.admin, listing, days).await?;
            assert_eq!(ask(&pool, &hides).await?, Asked { asked: 0, lapsed }, "{days}");
            assert_eq!(stage.sees(As::Guest, listing).await?, seen, "{days}");
        }
        assert!(stage.get(As::Guest, "/v1/listings").await?.listed().is_empty());
        let offered: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM listing.contactable) + (SELECT count(*) FROM listing.spoken_of WHERE published)",
        )
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(offered, 0, "no one writes to who lists it");
        let told = mine(&stage, owner, listing).await?;
        assert_eq!((&told["hidden"], &told["publication"]), (&json!("unanswered"), &json!("published")));

        // While no day is set nothing is hidden, and one set later counts from itself.
        assert_eq!(ask(&pool, &asks).await?, NONE);
        assert!(stage.sees(As::Guest, listing).await?);
        let today: String = sqlx::query_scalar("SELECT listing.today()::text").fetch_one(&stage.admin).await?;
        ask(&pool, &hiding(Some(&today))?).await?;
        assert!(stage.sees(As::Guest, listing).await?);

        // Answered for, it is shown at once and nothing of it changed.
        ask(&pool, &hides).await?;
        assert!(!stage.sees(As::Guest, listing).await?);
        assert_eq!(says(&stage, other, listing, &json!({})).await?.status, StatusCode::NOT_FOUND);
        let answered = says(&stage, owner, listing, &json!({})).await?.ok()?;
        assert_eq!(answered["buyer_matched"], false);
        assert!(stage.sees(As::Guest, listing).await?);
        assert_eq!(asked_in(&stage.admin, listing).await?, (30, false));
        assert_eq!(stage.version(listing).await?, version);
        assert_eq!(ask(&pool, &hides).await?, NONE);

        // The next day to be asked is theirs to say, not today and not past the furthest.
        for (days, taken) in [(0, false), (1, true), (90, true), (91, false)] {
            let on: String = sqlx::query_scalar("SELECT (listing.today() + $1)::text")
                .bind(days)
                .fetch_one(&stage.admin)
                .await?;
            let answer = says(&stage, owner, listing, &json!({ "ask_next_on": on })).await?;
            if taken {
                assert_eq!(answer.ok()?["ask_next_on"], on);
                assert_eq!(asked_in(&stage.admin, listing).await?.0, days);
            } else {
                assert_eq!(answer.refused(), (422, "bad_ask_day"));
            }
        }
        let close = json!({ "reason": "sold" });
        stage.step(owner, listing, "close", Some(&close)).await?.ok()?;
        assert_eq!(says(&stage, owner, listing, &json!({})).await?.refused(), (409, "not_published"));
        let said = stage.audited().await?;
        assert_eq!(said.iter().filter(|one| *one == "listing.still_offered").count(), 3);
        Ok(())
    })
    .await
}

/// What who has it does with a listing answers for it; what staff and programs do, and who is in charge of it, does not.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_change_its_lister_gives_out_answers_for_a_listing_and_no_one_elses_does() -> TestResult {
    run_in_production_database("listing_asked_anew", |admin| async move {
        let stage = Stage::new(admin).await?;
        let admin = &stage.admin;
        let (owner, partner, broker) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let firm = stage.business(&[owner, partner]).await?;
        let office = stage.office(&[(broker, "representative")]).await?;
        stage.takes_requests(office).await?;
        let listing = stage.shown(owner, firm, &land()).await?;

        unanswered(admin, listing, 3).await?;
        let cheaper = land_but(&json!({ "sale_price_krw": 900 }));
        stage.edit(owner, listing, &cheaper).await?.ok()?;
        assert_eq!(asked_in(admin, listing).await?, (30, false));

        // Given to a review it answers for the version that is out; the reviewer's word adds nothing.
        unanswered(admin, listing, 3).await?;
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        stage.edit(owner, listing, &moved).await?.ok()?;
        assert_eq!(asked_in(admin, listing).await?, (30, false));
        unanswered(admin, listing, 3).await?;
        stage.decide(listing, &approve(), None).await?.ok()?;
        assert_eq!(asked_in(admin, listing).await?, (-3, true));

        // Another in charge of it was asked nothing yet, and has not answered.
        let uri = format!("/v1/organizations/{firm}/listing-hand-overs");
        let over = json!({ "to": partner, "listing_ids": [listing] });
        stage.post(As::Member(owner), &uri, &over).await?.ok()?;
        assert_eq!(asked_in(admin, listing).await?, (-3, true));

        // The brokerage has it: asked a month from then. Theirs again: that day.
        let request = stage.asks_to_sell(partner, listing).await?;
        let runs = ("2001-01-01", "2999-01-01");
        stage.entrust(listing, request, runs).await?.ok()?;
        assert_eq!(asked_in(admin, listing).await?, (30, false));
        stage.release(listing).await?.ok()?;
        assert_eq!(asked_in(admin, listing).await?, (0, false));

        // An office's agreement to share says nothing of whether it is offered.
        let shared = stage.shown(broker, office, &land()).await?;
        assert_eq!(asked_in(admin, shared).await?, (30, false));
        let other = stage.member().await?;
        let local = stage.office(&[(other, "representative")]).await?;
        let theirs = stage.shown(other, local, &land()).await?;
        unanswered(admin, theirs, 3).await?;
        let uri = format!("/v1/listings/{theirs}/co-brokerage");
        let agreed = json!({ "agreed": true });
        stage
            .send(As::Member(other), Method::PUT, &uri, &[], Some(&agreed))
            .await?
            .ok()?;
        assert_eq!(asked_in(admin, theirs).await?, (-3, true));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_office_answers_for_all_it_has_out_but_what_lacks_a_field() -> TestResult {
    run_in_production_database("listing_office_answers", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (broker, owner) = (stage.member().await?, stage.member().await?);
        let office = stage.office(&[(broker, "representative")]).await?;
        let firm = stage.business(&[owner]).await?;
        let direct = stage.shown(owner, firm, &land()).await?;
        let mut its = Vec::new();
        for _ in 0..3 {
            its.push(stage.shown(broker, office, &land()).await?);
        }
        let draft = stage.draft(broker, office, &land()).await?;
        let lacking = its[2];
        // As one put out before the field was asked for.
        sqlx::query(
            "UPDATE listing.listing SET body = body - 'sale_price_krw' WHERE listing_id = $1",
        )
        .bind(lacking)
        .execute(&stage.admin)
        .await?;
        for one in its.iter().chain([&direct]) {
            unanswered(&stage.admin, *one, 3).await?;
        }

        let uri = format!("/v1/organizations/{office}/still-offered");
        let one = json!({ "listing_ids": [its[0], direct, draft] });
        let said = stage.post(As::Member(broker), &uri, &one).await?.ok()?;
        assert_eq!(said["answered"], 1);
        assert_eq!(asked_in(&stage.admin, its[1]).await?, (-3, true));

        let said = stage
            .post(As::Member(broker), &uri, &json!({}))
            .await?
            .ok()?;
        assert_eq!(said["answered"], 2);
        assert_eq!(said["unfinished"][0]["listing_id"], json!(lacking));
        assert!(said["unfinished"][0]["violations"][0]["field"].is_string());
        for (one, asked) in [
            (its[1], (30, false)),
            (lacking, (-3, true)),
            (direct, (-3, true)),
        ] {
            assert_eq!(asked_in(&stage.admin, one).await?, asked);
        }
        assert_eq!(
            says(&stage, broker, lacking, &json!({})).await?.refused(),
            (422, "bad_fields")
        );
        let refused = stage.post(As::Member(owner), &uri, &json!({})).await?;
        assert_eq!(refused.refused(), (403, "not_their_organization"));
        let business = format!("/v1/organizations/{firm}/still-offered");
        let refused = stage.post(As::Member(owner), &business, &json!({})).await?;
        assert_eq!(refused.refused(), (403, "not_their_organization"));
        Ok(())
    })
    .await
}

/// What an office must say of a building is asked for where the listing goes out, and of one that is out already where it
/// is answered for.
// One story, read top to bottom: each step stands on the one before.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_office_says_what_it_must_of_a_building_before_it_is_out_or_answered_for() -> TestResult
{
    run_in_production_database("listing_advertised", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (broker, owner) = (stage.member().await?, stage.member().await?);
        let office = stage.office(&[(broker, "representative")]).await?;
        stage.takes_requests(office).await?;
        let firm = stage.business(&[owner]).await?;
        let factory = |facilities: Value| {
            land_but(&json!({ "category": "factory", "move_in_type": "immediate",
                "spaces": [{ "pnu": PNU, "building_register_key": "9", "facilities": facilities }] }))
        };
        let said = factory(json!({ "directions": ["south"], "toilet_count": 0 }));
        let unsaid = factory(json!({ "directions": ["south"] }));
        let bare = land_but(&json!({ "category": "factory", "spaces": [{ "pnu": PNU }] }));
        let toilets = "spaces[0].facilities.toilet_count";
        let every = ["move_in_type", "spaces[0].facilities.directions", toilets];
        let named = |told: &Value| -> Vec<String> {
            let told = told.as_array().into_iter().flatten();
            told.filter_map(|one| one["field"].as_str().map(str::to_owned))
                .collect()
        };

        // A draft may lack them and says which; it goes out once it has them all.
        let listing = stage.draft(broker, office, &bare).await?;
        let draft = mine(&stage, broker, listing).await?;
        assert_eq!(named(&draft["missing"]), every);
        let refused = stage.step(broker, listing, "publish", None).await?;
        assert_eq!(refused.refused(), (422, "missing"));
        assert_eq!(named(&refused.body["violations"]), every);
        stage.edit(broker, listing, &unsaid).await?.ok()?;
        let refused = stage.step(broker, listing, "publish", None).await?;
        assert_eq!(named(&refused.body["violations"]), [toilets]);
        stage.edit(broker, listing, &said).await?.ok()?;
        stage.step(broker, listing, "publish", None).await?.ok()?;
        let out = mine(&stage, broker, listing).await?;
        assert_eq!(out["missing"], json!([]));

        // One that is out loses none of them.
        let refused = stage.edit(broker, listing, &unsaid).await?;
        assert_eq!(refused.refused(), (422, "missing"));
        assert_eq!(named(&refused.body["violations"]), [toilets]);

        // As one put out before they were asked for: it stays out and changes, but is answered for only once it says them.
        for sql in [
            "UPDATE listing.listing_version SET body = body #- '{spaces,0,facilities,toilet_count}' WHERE listing_id = $1",
            "UPDATE listing.listing SET body = body #- '{spaces,0,facilities,toilet_count}' WHERE listing_id = $1",
        ] {
            sqlx::query(sql).bind(listing).execute(&stage.admin).await?;
        }
        unanswered(&stage.admin, listing, 3).await?;
        let mut cheaper = unsaid.clone();
        cheaper["sale_price_krw"] = json!(900);
        stage.edit(broker, listing, &cheaper).await?.ok()?;
        assert!(stage.sees(As::Guest, listing).await?);
        let refused = says(&stage, broker, listing, &json!({})).await?;
        assert_eq!(refused.refused(), (422, "missing"));
        let uri = format!("/v1/organizations/{office}/still-offered");
        let all = stage.post(As::Member(broker), &uri, &json!({})).await?.ok()?;
        assert_eq!(all["answered"], 0);
        assert_eq!(named(&all["unfinished"][0]["violations"]), [toilets]);
        assert_eq!(asked_in(&stage.admin, listing).await?, (-3, true));
        stage.edit(broker, listing, &said).await?.ok()?;
        assert_eq!(asked_in(&stage.admin, listing).await?, (30, false));

        // An owner's own is out without them, and goes to the brokerage with them.
        let owners = stage.shown(owner, firm, &unsaid).await?;
        let request = stage.asks_to_sell(owner, owners).await?;
        let runs = ("2001-01-01", "2999-01-01");
        let refused = stage.entrust(owners, request, runs).await?;
        assert_eq!(refused.refused(), (422, "missing"));
        assert_eq!(named(&refused.body["violations"]), [toilets]);
        stage.edit(owner, owners, &said).await?.ok()?;
        stage.entrust(owners, request, runs).await?.ok()?;
        Ok(())
    })
    .await
}

/// An owner who answers hears whether a buyer the brokerage's agent spoke with looks for what they sell, never who.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn an_owner_hears_that_a_buyer_looks_for_what_they_sell_only_when_all_of_it_fits(
) -> TestResult {
    run_in_production_database("listing_buyer_matched", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (broker, owner, buyer) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let office = stage.office(&[(broker, "representative")]).await?;
        stage.takes_requests(office).await?;
        let firm = stage.business(&[owner]).await?;
        // Its land's area is its document's: the reading in the background writes over what a test puts in the row.
        stage.placed(PNU, "p1").await;
        for (at, document) in [
            (
                "/v1/places/p1".to_owned(),
                json!({ "status": "current", "current_code": PNU }),
            ),
            (
                format!("/v1/parcels/by-pnu/{PNU}"),
                json!({ "characteristics": { "area_m2": 500.0 } }),
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(at))
                .respond_with(ResponseTemplate::new(200).set_body_json(document))
                .mount(&stage.others)
                .await;
        }
        let listing = stage.shown(owner, firm, &land()).await?;
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        values::read(&places, &stage.pool, listing).await?;
        let (request, _) = stage.told_of(buyer, &[]).await?;
        let looks = |changed: Value| {
            let mut all = json!({ "regions": ["99999"], "categories": ["land"], "price_min_krw": null, "price_max_krw": 1_000_000_000,
                "land_area_min_m2": 500.0, "land_area_max_m2": null, "building_area_min_m2": null, "building_area_max_m2": null });
            for (name, value) in changed.as_object().into_iter().flatten() {
                all[name] = value.clone();
            }
            all
        };
        let step = "INSERT INTO member.deal_request_step (request_id, version, step_id, kind, actor, detail) \
                    SELECT $1, count(*) + 1, gen_random_uuid(), $2, $3, $4 FROM member.deal_request_step";
        let matched = |conditions: Value| {
            let stage = &stage;
            async move {
                sqlx::query("UPDATE member.deal_request SET conditions = $2 WHERE request_id = $1")
                    .bind(request)
                    .bind(conditions)
                    .execute(&stage.admin)
                    .await?;
                let said = says(stage, owner, listing, &json!({})).await?.ok()?;
                assert!(!said.to_string().contains(&buyer.to_string()));
                TestResult::Ok(said["buyer_matched"].clone())
            }
        };
        for (kind, actor, detail, fits) in [
            ("asked", "member", json!({}), false),
            ("called", "staff:agent-1", json!({ "reached": false }), false),
            ("called", "staff:agent-1", json!({ "reached": true }), true),
        ] {
            sqlx::query(step)
                .bind(request)
                .bind(kind)
                .bind(actor)
                .bind(detail)
                .execute(&stage.admin)
                .await?;
            assert_eq!(matched(looks(json!({}))).await?, fits, "{kind}");
        }
        for (changed, fits) in [
            (json!({ "regions": [], "categories": [] }), true),
            (json!({ "regions": ["99998"] }), false),
            (json!({ "categories": ["factory"] }), false),
            (json!({ "price_max_krw": 999_999_999 }), false),
            (json!({ "land_area_min_m2": 501.0 }), false),
            // How large its building is is not known.
            (json!({ "building_area_min_m2": 1.0 }), false),
        ] {
            assert_eq!(matched(looks(changed.clone())).await?, fits, "{changed}");
        }
        sqlx::query("UPDATE member.deal_request_step SET recorded_at = now() - interval '31 days'")
            .execute(&stage.admin)
            .await?;
        assert_eq!(matched(looks(json!({}))).await?, false);
        Ok(())
    })
    .await
}
