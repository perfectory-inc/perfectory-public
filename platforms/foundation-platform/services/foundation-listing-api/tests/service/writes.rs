//! What a listing's lister does to it, from its first draft to its end.

use std::{collections::BTreeMap, time::Duration};

use axum::http::{header, Method, StatusCode};
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_listing_api::{
    fields::Contract,
    place::{ask_again, Places},
};
use serde_json::{json, Value};
use uuid::Uuid;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, ResponseTemplate,
};

use crate::stage::{approve, land, land_but, As, Stage, OTHER_PNU, PNU};

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_verifies_who_they_are_before_any_route_of_a_members_work_opens() -> TestResult {
    run_in_production_database("listing_unverified", |admin| async move {
        let stage = Stage::new(admin).await?;
        let member = stage.unverified().await?;
        let document = foundation_listing_api::openapi_document()?;
        let mut asked = 0;
        for (path, operations) in document["paths"].as_object().ok_or("no paths")? {
            let uri: String = path
                .split('/')
                .map(|part| {
                    if part.starts_with('{') {
                        Uuid::nil().to_string()
                    } else {
                        part.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("/");
            for (method, operation) in operations.as_object().ok_or("no operations")? {
                if !operation["security"][0]["memberToken"].is_array() {
                    continue;
                }
                let method: Method = method.to_uppercase().parse()?;
                let answer = stage
                    .send(As::Member(member), method, &uri, &[], None)
                    .await?;
                assert_eq!(answer.refused(), (403, "not_verified"), "{path}");
                asked += 1;
            }
        }
        assert!(asked >= 15, "{asked}");
        // What anyone reads stays open to them.
        assert_eq!(
            stage.get(As::Member(member), "/v1/listings").await?.status,
            StatusCode::OK
        );
        Ok(())
    })
    .await
}

// One story, read top to bottom: each step stands on the one before.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_direct_listing_is_out_once_reviewed_and_stays_out_while_a_move_is_reviewed() -> TestResult
{
    run_in_production_database("listing_direct", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, stranger) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let made = stage
            .post(
                As::Member(owner),
                &format!("/v1/listings?organization_id={firm}"),
                &land(),
            )
            .await?;
        assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
        assert_eq!(made.headers[header::ETAG], "\"1\"");
        let written_in: String = sqlx::query_scalar(
            "SELECT request_id FROM audit.event WHERE action = 'listing.create'",
        )
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(made.headers["x-request-id"], written_in.as_str());
        assert_eq!(made.body["state"]["revision"], "draft");
        assert_eq!(made.body["listing"]["transaction_method"], "direct");
        let listing: Uuid = made.body["listing"]["listing_id"]
            .as_str()
            .ok_or("no id")?
            .parse()?;
        let uri = format!("/v1/listings/{listing}");
        assert_eq!(made.headers[header::LOCATION], uri.as_str());
        assert!(!stage.sees(As::Guest, listing).await?);
        assert!(
            !stage.sees(As::Member(owner), listing).await?,
            "nothing of it is out"
        );
        let mine = format!("{uri}?view=mine");
        assert_eq!(
            stage.get(As::Member(stranger), &mine).await?.status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            stage.get(As::Guest, &mine).await?.refused(),
            (403, "not_a_member")
        );

        // A write names the version it changes, and a stranger's finds none.
        let close = json!({ "reason": "sold" });
        for (tag, refused) in [
            (None, (428, "version_unnamed")),
            (Some("\"9\""), (412, "version_changed")),
        ] {
            let headers: Vec<_> = tag.map(|tag| (header::IF_MATCH, tag)).into_iter().collect();
            let answer = stage
                .send(
                    As::Member(owner),
                    Method::PUT,
                    &uri,
                    &headers,
                    Some(&land()),
                )
                .await?;
            assert_eq!(answer.refused(), refused);
        }
        assert_eq!(
            stage.edit(stranger, listing, &land()).await?.status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            stage.step(owner, listing, "publish", None).await?.refused(),
            (409, "no_such_step")
        );

        stage.step(owner, listing, "submit", None).await?.ok()?;
        assert!(!stage.sees(As::Guest, listing).await?);
        assert_eq!(
            stage.edit(owner, listing, &land()).await?.refused(),
            (409, "no_such_step"),
            "it is with a reviewer"
        );
        stage.step(owner, listing, "withdraw", None).await?.ok()?;
        stage.step(owner, listing, "submit", None).await?.ok()?;
        let approved = stage.decide(listing, &approve(), None).await?.ok()?;
        assert_eq!(approved["listing"]["state"]["publication"], "published");
        let shown = stage.get(As::Guest, &uri).await?.ok()?;
        assert_eq!(shown["listing"]["real_ownership_verified"], true);
        assert_eq!(
            shown["state"],
            Value::Null,
            "the public is told nothing of how it came to be"
        );

        // A price is out at once and keeps what the review said; another parcel waits, the old one shown meanwhile.
        let cheaper = land_but(&json!({ "sale_price_krw": 900 }));
        stage.edit(owner, listing, &cheaper).await?.ok()?;
        let shown = stage.get(As::Guest, &uri).await?.ok()?["listing"].take();
        assert_eq!(
            (&shown["sale_price_krw"], &shown["real_ownership_verified"]),
            (&json!(900), &json!(true))
        );
        let moved = land_but(&json!({ "sale_price_krw": 800, "parcels": [{ "pnu": OTHER_PNU }] }));
        stage.edit(owner, listing, &moved).await?.ok()?;
        assert_eq!(stage.state(listing).await?.1, "in_review");
        assert_eq!(stage.get(As::Guest, &uri).await?.ok()?["listing"], shown);
        let newest = stage.get(As::Member(owner), &mine).await?.ok()?;
        assert_eq!(newest["listing"]["sale_price_krw"], 800);
        assert_eq!(newest["listing"]["real_ownership_verified"], Value::Null);
        // Given up, the version that is out is the newest again; the next one can be changed.
        stage.step(owner, listing, "withdraw", None).await?.ok()?;
        stage.step(owner, listing, "discard", None).await?.ok()?;
        let newest = stage.get(As::Member(owner), &mine).await?.ok()?;
        assert_eq!(newest["listing"]["sale_price_krw"], 900);
        assert_eq!(
            stage.get(As::Guest, &uri).await?.ok()?["listing"]["sale_price_krw"],
            900
        );

        // Its owner ends it and may put it out again.
        assert_eq!(
            stage
                .step(stranger, listing, "close", Some(&close))
                .await?
                .status,
            StatusCode::NOT_FOUND
        );
        let closed = stage
            .step(owner, listing, "close", Some(&close))
            .await?
            .ok()?;
        assert_eq!(closed["state"]["closed_reason"], "sold");
        assert!(!stage.sees(As::Guest, listing).await?);
        stage.edit(owner, listing, &land()).await?.ok()?;
        assert_eq!(stage.state(listing).await?.1, "draft");

        assert_eq!(
            stage.audited().await?,
            [
                "create", "submit", "withdraw", "submit", "approve", "edit", "edit", "withdraw",
                "discard", "close", "edit"
            ]
            .map(|action| format!("listing.{action}"))
        );
        let versions: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.listing_version WHERE listing_id = $1",
        )
        .bind(listing)
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(
            versions, 11,
            "each write is one version and one audit event"
        );
        Ok(())
    })
    .await
}

/// An edit that names new land holds neither its listing nor a connection while it asks where that is: another edit of
/// the same version gets in meanwhile, and it is told so.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_edit_gets_in_while_another_asks_where_its_new_land_is() -> TestResult {
    run_in_production_database("listing_edits", |admin| async move {
        let stage = Stage::new(admin).await?;
        stage.placed(PNU, "p1").await;
        Mock::given(method("GET"))
            .and(path("/v1/places:lookup"))
            .and(query_param("pnu", OTHER_PNU))
            .respond_with(ResponseTemplate::new(503).set_delay(Duration::from_secs(5)))
            .mount(&stage.others)
            .await;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let listing = stage.draft(broker, office, &land()).await?;
        // One connection is left for both.
        let _others = stage.all_but_one().await?;
        let asked = || async {
            let asked = stage.others.received_requests().await.unwrap_or_default();
            asked.iter().any(|one| {
                one.url
                    .query()
                    .is_some_and(|query| query.contains(OTHER_PNU))
            })
        };
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        let cheaper = land_but(&json!({ "sale_price_krw": 900 }));
        let (first, second) = tokio::join!(stage.edit(broker, listing, &moved), async {
            while !asked().await {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            stage.edit(broker, listing, &cheaper).await
        });
        assert_eq!(second?.ok()?["listing"]["sale_price_krw"], 900);
        assert_eq!(first?.refused(), (412, "version_changed"));

        // Alone, it is taken, and its new land waits for its place.
        let moved = stage.edit(broker, listing, &moved).await?.ok()?;
        assert_eq!(moved["listing"]["parcels"][0]["pnu"], OTHER_PNU);
        assert_eq!(stage.version(listing).await?, 3);
        Ok(())
    })
    .await
}

/// Who joins a second business, as by its head office's number, loses nothing of what the first has.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_of_two_businesses_writes_what_each_has() -> TestResult {
    run_in_production_database("listing_two_businesses", |admin| async move {
        let stage = Stage::new(admin).await?;
        let owner = stage.member().await?;
        let first = stage.business(&[owner]).await?;
        let listing = stage.shown(owner, first, &land()).await?;
        let second = stage.business(&[owner]).await?;
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        let beside = stage.draft(owner, second, &moved).await?;
        for view in ["mine", "organization"] {
            let mine = stage
                .get(As::Member(owner), &format!("/v1/listings?view={view}"))
                .await?;
            assert_eq!(mine.listed(), [beside, listing], "{view}");
        }
        let cheaper = land_but(&json!({ "sale_price_krw": 900 }));
        stage.edit(owner, listing, &cheaper).await?.ok()?;
        let uri = format!("/v1/listings/{listing}");
        let shown = stage.get(As::Guest, &uri).await?.ok()?;
        assert_eq!(shown["listing"]["sale_price_krw"], 900);
        let sold = json!({ "reason": "sold" });
        stage
            .step(owner, listing, "close", Some(&sold))
            .await?
            .ok()?;
        assert!(!stage.sees(As::Guest, listing).await?);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_new_listing_names_its_organization_says_what_it_must_and_is_made_once() -> TestResult {
    run_in_production_database("listing_made", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (broker, stranger) = (stage.member().await?, stage.member().await?);
        let office = stage.office(&[(broker, "broker")]).await?;
        let uri = format!("/v1/listings?organization_id={office}");
        let made = |fields: Value| {
            let (stage, uri) = (&stage, &uri);
            async move { stage.post(As::Member(broker), uri, &fields).await }
        };
        assert_eq!(
            stage.post(As::Guest, &uri, &land()).await?.status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            stage
                .post(As::Member(stranger), &uri, &land())
                .await?
                .refused(),
            (403, "not_their_organization")
        );
        for (wrong, field) in [
            (json!({ "category": "castle" }), "category"),
            (json!({ "scope": "part" }), "scope"),
            (json!({ "contact_phone": "010-0000-0000" }), "contact_phone"),
            (
                json!({ "parcels": [{ "pnu": PNU }, { "pnu": PNU }] }),
                "parcels[1].pnu",
            ),
        ] {
            let refused = made(land_but(&wrong)).await?;
            assert_eq!(refused.refused(), (422, "bad_fields"), "{wrong}");
            let named = refused.body["violations"]
                .as_array()
                .ok_or("no violations")?;
            assert!(
                named.iter().any(|one| one["field"] == field),
                "{wrong}: {named:?}"
            );
        }
        let mut unsaid = land();
        unsaid.as_object_mut().ok_or("no object")?.remove("scope");
        assert_eq!(made(unsaid).await?.refused(), (422, "bad_fields"));

        // The same ask twice, one after the other or at once, makes one.
        let key = "99999999-0000-7000-8000-000000000001";
        let key = [(header::HeaderName::from_static("idempotency-key"), key)];
        let fields = land();
        let ask = || stage.send(As::Member(broker), Method::POST, &uri, &key, Some(&fields));
        let (first, second) = tokio::try_join!(ask(), ask())?;
        let third = ask().await?.ok()?;
        let id = |body: &Value| body["listing"]["listing_id"].clone();
        let first = first.ok()?;
        assert_eq!((id(&first), id(&second.ok()?)), (id(&third), id(&third)));
        assert_eq!(
            first["listing"]["transaction_method"], "brokerage",
            "an office's, whatever was sent"
        );
        let listings: i64 = sqlx::query_scalar("SELECT count(*) FROM listing.listing")
            .fetch_one(&stage.admin)
            .await?;
        assert_eq!(listings, 1);

        // The same key at another organization of theirs is another ask.
        let other = stage.office(&[(broker, "broker")]).await?;
        let there = format!("/v1/listings?organization_id={other}");
        let elsewhere = stage
            .send(
                As::Member(broker),
                Method::POST,
                &there,
                &key,
                Some(&fields),
            )
            .await?
            .ok()?;
        assert_ne!(id(&elsewhere), id(&third));

        // An office publishes its own, and an edit of it is out at once wherever it moves.
        let listing: Uuid = id(&third).as_str().ok_or("no id")?.parse()?;
        assert_eq!(
            stage.step(broker, listing, "submit", None).await?.refused(),
            (409, "no_such_step")
        );
        stage.step(broker, listing, "publish", None).await?.ok()?;
        stage
            .edit(
                broker,
                listing,
                &land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] })),
            )
            .await?
            .ok()?;
        let shown = stage
            .get(As::Guest, &format!("/v1/listings/{listing}"))
            .await?
            .ok()?;
        assert_eq!(shown["listing"]["parcels"][0]["pnu"], OTHER_PNU);
        Ok(())
    })
    .await
}

/// An office that paused, a member suspended and a restricted one put nothing new out, but keep and end what they have.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn one_who_may_not_post_puts_nothing_new_out() -> TestResult {
    run_in_production_database("listing_not_open", |admin| async move {
        let stage = Stage::new(admin).await?;
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        let (draft, shown) = (
            stage.draft(owner, firm, &land()).await?,
            stage.shown(owner, firm, &land()).await?,
        );
        let create = format!("/v1/listings?organization_id={firm}");

        stage.stands(firm, "paused").await?;
        let refused = (403, "organization_not_open");
        assert_eq!(
            stage
                .post(As::Member(owner), &create, &land())
                .await?
                .refused(),
            refused
        );
        assert_eq!(
            stage.step(owner, draft, "submit", None).await?.refused(),
            refused
        );
        assert_eq!(
            stage.edit(owner, shown, &land()).await?.refused(),
            refused,
            "an edit that is out at once is one"
        );
        stage.edit(owner, draft, &land()).await?.ok()?;

        // Suspended between two writes, they are refused the second.
        stage.stands(firm, "open").await?;
        stage.edit(owner, draft, &land()).await?.ok()?;
        stage.suspend(owner, true).await?;
        assert_eq!(
            stage.edit(owner, draft, &land()).await?.refused(),
            (403, "suspended")
        );
        stage.suspend(owner, false).await?;

        // One who left the office or the business holds nothing of it.
        let partner = stage.member().await?;
        stage.joins(partner, firm, "representative").await?;
        stage.edit(partner, draft, &land()).await?.ok()?;
        stage.resigns(owner, firm).await?;
        assert_eq!(
            stage.edit(owner, draft, &land()).await?.status,
            StatusCode::NOT_FOUND
        );
        stage.stands(firm, "paused").await?;
        stage
            .step(
                partner,
                shown,
                "close",
                Some(&json!({ "reason": "withdrawn" })),
            )
            .await?
            .ok()?;
        Ok(())
    })
    .await
}

/// 중개보조원 answers for no listing: the representative does, or, when there is none, the longest-standing broker.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_assistants_listing_is_the_representatives() -> TestResult {
    run_in_production_database("listing_assistant", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (assistant, broker) = (stage.member().await?, stage.member().await?);
        let office = stage.office(&[(assistant, "assistant"), (broker, "broker")]).await?;
        let owner = |listing: Uuid| {
            let admin = stage.admin.clone();
            async move {
                TestResult::Ok(
                    sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>, String)>(
                        "SELECT owner_member_id, written_by, written_as FROM listing.listing_version WHERE listing_id = $1",
                    )
                    .bind(listing)
                    .fetch_one(&admin)
                    .await?,
                )
            }
        };
        let theirs = stage.draft(assistant, office, &land()).await?;
        assert_eq!(owner(theirs).await?, (Some(broker), Some(assistant), "assistant".to_owned()));
        let representative = stage.member().await?;
        stage.joins(representative, office, "representative").await?;
        let theirs = stage.draft(assistant, office, &land()).await?;
        assert_eq!(owner(theirs).await?, (Some(representative), Some(assistant), "assistant".to_owned()));
        stage.edit(assistant, theirs, &land()).await?.ok()?;

        // Every version keeps who wrote it and what they did.
        let did: Vec<(String, Uuid)> = sqlx::query_as(
            "SELECT action, written_by FROM listing.listing_version WHERE listing_id = $1 ORDER BY version",
        )
        .bind(theirs)
        .fetch_all(&stage.admin)
        .await?;
        assert_eq!(did, [("create".to_owned(), assistant), ("edit".to_owned(), assistant)]);
        Ok(())
    })
    .await
}

/// A representative hands listings over to one who may answer for them, all or none, and nothing else of them changes.
// One story: who may, to whom, and what it leaves as it was.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_representative_hands_listings_over_and_nothing_else_of_them_changes() -> TestResult {
    run_in_production_database("listing_hand_over", |admin| async move {
        let stage = Stage::new(admin).await?;
        let mut people = Vec::new();
        for _ in 0..5 {
            people.push(stage.member().await?);
        }
        let [boss, leaving, staying, assistant, stranger]: [Uuid; 5] =
            people.try_into().map_err(|_| "five people")?;
        let office = stage
            .office(&[
                (boss, "representative"),
                (leaving, "broker"),
                (staying, "broker"),
                (assistant, "assistant"),
            ])
            .await?;
        let shown = stage.shown(leaving, office, &land()).await?;
        let draft = stage.draft(leaving, office, &land()).await?;
        let over = stage.shown(leaving, office, &land()).await?;
        stage
            .step(leaving, over, "close", Some(&json!({ "reason": "sold" })))
            .await?
            .ok()?;
        let uri = format!("/v1/organizations/{office}/listing-hand-overs");
        let hand = |who: Uuid, body: Value| {
            let (stage, uri) = (&stage, &uri);
            async move { stage.post(As::Member(who), uri, &body).await }
        };
        for (who, body, refused) in [
            (leaving, json!({ "to": staying, "from": leaving }), (403, "not_its_representative")),
            (stranger, json!({ "to": staying, "from": leaving }), (403, "not_their_organization")),
            (boss, json!({ "to": assistant, "from": leaving }), (409, "taker_an_assistant")),
            (boss, json!({ "to": stranger, "from": leaving }), (409, "taker_elsewhere")),
            (boss, json!({ "to": staying }), (422, "bad_hand_over")),
            (boss, json!({ "to": staying, "from": leaving, "listing_ids": [draft] }), (422, "bad_hand_over")),
            (boss, json!({ "to": staying, "listing_ids": [draft, Uuid::now_v7()] }), (404, "no_such_listing")),
        ] {
            assert_eq!(hand(who, body.clone()).await?.refused(), refused, "{body}");
        }
        stage.suspend(staying, true).await?;
        let to_staying = json!({ "to": staying, "from": leaving });
        assert_eq!(
            hand(boss, to_staying.clone()).await?.refused(),
            (409, "taker_suspended")
        );
        stage.suspend(staying, false).await?;

        let one = |listing: Uuid| {
            let (stage, uri) = (&stage, format!("/v1/listings/{listing}?view=mine"));
            async move { stage.get(As::Member(boss), &uri).await?.ok() }
        };
        let before = one(shown).await?;
        assert_eq!(before["state"]["owner_member_id"], json!(leaving));
        assert_eq!(
            hand(boss, to_staying.clone()).await?.ok()?,
            json!({ "count": 2 })
        );
        assert_eq!(hand(boss, to_staying).await?.ok()?, json!({ "count": 0 }));
        let mut expected = before;
        expected["state"]["owner_member_id"] = json!(staying);
        expected["listing"]["version"] = json!(stage.version(shown).await?);
        // The version that hands it over is the one that is out.
        expected["state"]["published_version"] = expected["listing"]["version"].clone();
        assert_eq!(one(shown).await?, expected, "it says and is what it was");
        assert_eq!(one(draft).await?["state"]["owner_member_id"], json!(staying));
        assert_eq!(one(over).await?["state"]["owner_member_id"], json!(leaving));

        // One whose owner was erased is no one's in the store, and is handed over all the same.
        sqlx::query("UPDATE listing.listing SET owner_member_id = NULL WHERE listing_id = $1")
            .bind(draft)
            .execute(&stage.admin)
            .await?;
        assert_eq!(one(draft).await?["state"]["owner_member_id"], json!(boss));
        assert_eq!(
            hand(boss, json!({ "to": staying, "listing_ids": [draft, shown] })).await?.ok()?,
            json!({ "count": 1 })
        );
        let written: Vec<(Uuid, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "SELECT listing_id, owner_member_id, written_by FROM listing.listing_version WHERE action = 'reassign' \
             ORDER BY written_tx, listing_id",
        )
        .fetch_all(&stage.admin)
        .await?;
        let mut first = [shown, draft];
        first.sort_unstable();
        assert_eq!(
            written,
            [first[0], first[1], draft].map(|listing| (listing, Some(staying), Some(boss)))
        );
        let told: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.event WHERE action = 'listing.reassign'",
        )
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(told, 3);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_parcel_not_placed_in_time_is_asked_for_again() -> TestResult {
    run_in_production_database("listing_placing", |admin| async move {
        let stage = Stage::new(admin).await?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        Mock::given(method("GET"))
            .and(path("/v1/places:lookup"))
            .and(query_param("pnu", PNU))
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&stage.others)
            .await;
        stage.placed(PNU, "place-late").await;
        let listing = stage.draft(broker, office, &land()).await?;
        let uri = format!("/v1/listings/{listing}?view=mine");
        let drafted = stage.get(As::Member(broker), &uri).await?.ok()?["listing"].take();
        assert_eq!(
            drafted["parcels"],
            json!([{ "pnu": PNU, "place_unresolved_reason": "pending" }])
        );

        let (contract, places) = (Contract::load()?, Places::new(&stage.others.uri(), None)?);
        let mut asked = BTreeMap::new();
        assert_eq!(
            ask_again(&stage.pool, &contract, &places, &mut asked).await?,
            1
        );
        let now = stage.get(As::Member(broker), &uri).await?.ok()?;
        assert_eq!(
            now["listing"]["parcels"],
            json!([{ "pnu": PNU, "place_id": "place-late" }])
        );
        assert_eq!(
            (&now["listing"]["version"], &now["state"]["revision"]),
            (&json!(2), &json!("draft"))
        );
        assert_eq!(
            now["listing"]["updated_at"], drafted["updated_at"],
            "placing is no edit"
        );
        assert_eq!(
            ask_again(&stage.pool, &contract, &places, &mut asked).await?,
            0,
            "nothing waits"
        );
        // An edit that moves nothing keeps the place and asks no one.
        stage.others.reset().await;
        let edited = stage.edit(broker, listing, &land()).await?.ok()?;
        assert_eq!(edited["listing"]["parcels"][0]["place_id"], "place-late");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn without_its_audit_event_no_version_is_kept() -> TestResult {
    run_in_production_database("listing_unaudited", |admin| async move {
        let stage = Stage::new(admin).await?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        sqlx::query("ALTER TABLE audit.event ADD CONSTRAINT takes_none CHECK (false) NOT VALID").execute(&stage.admin).await?;
        let answer = stage
            .post(As::Member(broker), &format!("/v1/listings?organization_id={office}"), &land())
            .await?;
        assert_eq!(answer.status, StatusCode::INTERNAL_SERVER_ERROR);
        let kept: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM listing.listing) + (SELECT count(*) FROM listing.listing_version)",
        )
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(kept, 0);
        Ok(())
    })
    .await
}
