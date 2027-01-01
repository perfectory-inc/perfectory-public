//! A listing its owner lists themselves, on the migrated store as production's own logins: a buyer leaves it to the
//! brokerage or writes to the owner, what the brokerage's agent may then do with the owner, and how the owner has the
//! brokerage sell it, or a place they never listed.

mod shared;

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use axum::http::Method;
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::{
    deal::store::SELLERS_A_DAY, live::follow_the_store, membership::Role, organization::Kind,
};
use foundation_shared_kernel::{DealRequestId, ListingId, MemberId, OrganizationId};
use serde_json::{json, Value};
use shared::{
    rows::{self, pass},
    service::{code, member, verified, written, Rig, Screen},
    MemoryLedger,
};
use sqlx::PgPool;
use uuid::Uuid;

const MINE: &str = "/v1/me/deal-requests";
const STAFF: &str = "/v1/staff/deal-requests";
const TALKS: &str = "/v1/me/conversations";
const SELLER: &str = "합성 주인";
/// The number of the brokerage's office.
const OFFICE: &str = "99999-2099-00001";

/// The service with its brokerage open and its terms published, a buyer who agreed to them, and who lists a listing.
struct Direct {
    rig: Rig,
    brokerage: OrganizationId,
    firm: OrganizationId,
    buyer_id: MemberId,
    seller_id: MemberId,
    listing_id: ListingId,
    buyer: String,
    seller: String,
    agent: String,
    admin: String,
}

impl Direct {
    async fn new(store: PgPool) -> TestResult<Self> {
        let rig = Rig::new(store, |state| {
            state.ledger = Arc::new(MemoryLedger::default());
        })
        .await?;
        let store = &rig.admin;
        let load = rows::load(store).await?;
        rows::roster_office(store, load, OFFICE, "영업중").await?;
        let brokerage = rows::organization(store, Kind::Brokerage, OFFICE).await?;
        let broker = member(store, "sub-broker", "합성 중개사").await?;
        rows::place(store, brokerage, broker, Role::Representative, "roster").await?;
        rows::fee(store, 1, (brokerage, "recipient-a")).await?;
        let terms = json!([rows::third_party("third-party-now", "2001-01-01")]);
        rows::publish(store, &terms).await?;
        let firm = rows::business(store, "9999900001", "sub-owner").await?;
        let seller_id = sqlx::query_scalar(
            "SELECT member_id FROM member.member WHERE zitadel_sub = 'sub-owner'",
        )
        .fetch_one(store)
        .await?;
        let buyer_id = member(store, "sub-buyer", "합성 손님").await?;
        for person in [buyer_id, seller_id] {
            verified(store, person, None).await?;
        }
        let direct = Self {
            listing_id: listed(store, firm, seller_id).await?,
            brokerage,
            firm,
            buyer_id,
            seller_id,
            buyer: rig.member("sub-buyer")?,
            seller: rig.member("sub-owner")?,
            agent: rig.staff_as("agent-1", "DealAgent")?,
            admin: rig.staff_as("admin-1", "Admin")?,
            rig,
        };
        direct
            .consent(&direct.buyer, "third-party-now", true)
            .await?;
        Ok(direct)
    }

    async fn consent(&self, who: &str, terms_id: &str, given: bool) -> TestResult {
        let said = json!({ "terms_id": terms_id, "given": given });
        let (status, body) = self.rig.post(who, "/v1/me/consents", said).await?;
        assert_eq!(status, 201, "{body}");
        Ok(())
    }

    /// The buyer leaves `listing_id` to the brokerage from the map, with `key`.
    async fn leave(&self, listing_id: ListingId, key: Uuid) -> TestResult<(u16, Value)> {
        let new = json!({ "purpose": "undecided", "conditions": {}, "note": null, "notice_version": 1, "listing_id": listing_id });
        written(
            &self.rig,
            &self.buyer,
            (Method::POST, MINE, None, Some(key)),
            &new,
        )
        .await
    }

    /// The request the listing was left to.
    async fn left(&self) -> TestResult<DealRequestId> {
        let (status, made) = self.leave(self.listing_id, Uuid::now_v7()).await?;
        assert!(matches!(status, 200 | 201), "{made}");
        Ok(serde_json::from_value(
            made["request"]["request_id"].clone(),
        )?)
    }

    async fn answer(
        &self,
        request_id: DealRequestId,
        answer: &str,
        version: Option<i32>,
    ) -> TestResult<(u16, Value)> {
        let said =
            json!({ "listing_id": self.listing_id, "answer": answer, "notice_version": version });
        self.rig
            .post(&self.buyer, &format!("{MINE}/{request_id}/answers"), said)
            .await
    }

    /// `who` asks for what `new` says.
    async fn asks(&self, who: &str, new: &Value) -> TestResult<(u16, Value)> {
        let write = (Method::POST, MINE, None, Some(Uuid::now_v7()));
        written(&self.rig, who, write, new).await
    }

    /// `who` writes down `what` they did for the request, from its newest version.
    async fn step(
        &self,
        who: &str,
        request_id: DealRequestId,
        what: Value,
    ) -> TestResult<(u16, Value)> {
        let version = self.staff(request_id).await?["version"].to_string();
        let path = format!("{STAFF}/{request_id}/steps");
        let key = Some(Uuid::now_v7());
        let write = (Method::POST, path.as_str(), Some(version.as_str()), key);
        written(
            &self.rig,
            who,
            write,
            &json!({ "what": what, "memo": null }),
        )
        .await
    }

    /// `who` looks at the number of who lists `listing_id`.
    async fn number(
        &self,
        who: &str,
        request_id: DealRequestId,
        listing_id: ListingId,
    ) -> TestResult<(u16, Value)> {
        let path = format!("{STAFF}/{request_id}/seller-contact");
        self.rig
            .post(who, &path, json!({ "listing_id": listing_id }))
            .await
    }

    /// `who` writes to who lists the listing, for the buyer.
    async fn reach(
        &self,
        who: &str,
        request_id: DealRequestId,
        text: &str,
    ) -> TestResult<(u16, Value)> {
        let path = format!("{STAFF}/{request_id}/seller-conversation");
        let new = json!({ "listing_id": self.listing_id, "text": text });
        written(
            &self.rig,
            who,
            (Method::POST, &path, None, Some(Uuid::now_v7())),
            &new,
        )
        .await
    }

    /// `who` writes `text` at `path`.
    async fn say(&self, who: &str, path: &str, text: &str) -> TestResult<(u16, Value)> {
        let write = (Method::POST, path, None, Some(Uuid::now_v7()));
        written(&self.rig, who, write, &json!({ "text": text })).await
    }

    /// Whether the listing service would open the listing to the buyer past its own rule.
    async fn shown(&self) -> TestResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.shown_listing WHERE member_id = $1 AND listing_id = $2)",
        )
        .bind(self.buyer_id)
        .bind(self.listing_id)
        .fetch_one(&self.rig.admin)
        .await?)
    }

    async fn staff(&self, request_id: DealRequestId) -> TestResult<Value> {
        let (status, body) = self
            .rig
            .get(&self.agent, &format!("{STAFF}/{request_id}"))
            .await?;
        assert_eq!(status, 200, "{body}");
        Ok(body)
    }

    /// What was put on record as `action`, a row as text.
    async fn recorded(&self, action: &str) -> TestResult<Vec<String>> {
        Ok(
            sqlx::query_scalar("SELECT row_to_json(e)::text FROM audit.event e WHERE action = $1")
                .bind(action)
                .fetch_all(&self.rig.admin)
                .await?,
        )
    }
}

/// A listing for sale that `owner` lists for `firm`, for anyone.
async fn listed(store: &PgPool, firm: OrganizationId, owner: MemberId) -> TestResult<ListingId> {
    let listing_id = rows::out(
        store,
        (firm, "business"),
        "public",
        ("factory", 800_000_000),
    )
    .await?;
    sqlx::query("UPDATE listing.listing SET owner_member_id = $2 WHERE listing_id = $1")
        .bind(listing_id)
        .bind(owner)
        .execute(store)
        .await?;
    sqlx::query(
        "INSERT INTO listing.listing_version (listing_id, version, publication, revision, organization_id, organization_kind, \
             owner_member_id, contract, body, updated_at, recorded_at) \
         SELECT listing_id, version, publication, revision, organization_id, organization_kind, owner_member_id, 'synthetic', \
             body, updated_at, updated_at FROM listing.listing WHERE listing_id = $1",
    )
    .bind(listing_id)
    .execute(store)
    .await?;
    Ok(listing_id)
}

/// Gives `listing_id` to `owner` to answer for, its next version.
async fn give(store: &PgPool, listing_id: ListingId, owner: MemberId) -> TestResult {
    pass(store, listing_id, None, owner).await
}

/// A request to sell `listing_id`, or, with none, the place `conditions` name.
fn to_sell(listing_id: Option<ListingId>, conditions: &Value) -> Value {
    json!({ "purpose": "plain", "conditions": conditions, "note": null, "notice_version": 1, "listing_id": listing_id })
}

/// A place no listing is of.
fn place() -> Value {
    json!({ "site": { "place_ids": ["place-1"], "address": "예시도 예시시 예시동 2", "category": "factory", "price_krw": null } })
}

/// The id of the request `asked` made.
fn made(asked: &(u16, Value)) -> TestResult<DealRequestId> {
    assert_eq!(asked.0, 201, "{}", asked.1);
    Ok(serde_json::from_value(
        asked.1["request"]["request_id"].clone(),
    )?)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn an_owner_has_their_listing_sold_by_one_request() -> TestResult {
    run_in_production_database("direct_sold", |admin| async move {
        let direct = Direct::new(admin).await?;
        let (rig, store) = (&direct.rig, &direct.rig.admin);
        let (seller, agent) = (direct.seller.as_str(), direct.agent.as_str());
        let sell = to_sell(Some(direct.listing_id), &json!({}));
        assert_eq!(code(&direct.asks(seller, &sell).await?), (403, "consent_required"));
        direct.consent(seller, "third-party-now", true).await?;

        // Only one of its business has it sold, once it is out, and says nothing of what a buyer looks for.
        assert_eq!(code(&direct.asks(&direct.buyer, &sell).await?), (404, "no_such_listing"));
        let draft = ListingId::now_v7();
        let whose = (direct.seller_id, Some(direct.firm));
        rows::listing(store, draft, (1, "unpublished", "draft"), whose, 0).await?;
        sqlx::query("UPDATE listing.listing SET filterable = '{\"deal_type\": \"sale\"}' WHERE listing_id = $1")
            .bind(draft)
            .execute(store)
            .await?;
        let early = to_sell(Some(draft), &json!({}));
        assert_eq!(code(&direct.asks(seller, &early).await?), (409, "not_published"));
        for wrong in [
            to_sell(Some(direct.listing_id), &place()),
            to_sell(Some(direct.listing_id), &json!({ "regions": ["99999"] })),
            to_sell(Some(direct.listing_id), &json!({ "leaseback": {} })),
            to_sell(None, &json!({})),
        ] {
            assert_eq!(code(&direct.asks(seller, &wrong).await?), (422, "values_invalid"), "{wrong}");
        }

        // One request sells it, whoever of the business presses, two of them at once too.
        let partner_id = member(store, "sub-partner", "합성 동업자").await?;
        rows::place(store, direct.firm, partner_id, Role::Representative, "nts").await?;
        verified(store, partner_id, None).await?;
        let partner = rig.member("sub-partner")?;
        direct.consent(&partner, "third-party-now", true).await?;
        let (one, other) = tokio::join!(direct.asks(seller, &sell), direct.asks(&partner, &sell));
        let mut answers = [(one?, seller), (other?, partner.as_str())];
        answers.sort_by_key(|(answer, _)| answer.0);
        let [(asked, theirs), (refused, _)] = &answers;
        assert_eq!(code(refused), (409, "already_entrusted"));
        let request_id = made(asked)?;
        let request = &asked.1["request"];
        assert_eq!(
            (&request["side"], &request["listing_id"], &request["status"]),
            (&json!("sell"), &json!(direct.listing_id), &json!("received"))
        );
        let again = direct.asks(theirs, &sell).await?;
        assert_eq!((again.0, &again.1["request"]["request_id"]), (200, &json!(request_id)));

        // It becomes no buyer's, and a listing found to buy goes to another.
        let path = format!("{MINE}/{request_id}");
        let change = json!({ "purpose": "own_use", "conditions": {}, "note": null });
        let write = (Method::PUT, path.as_str(), Some("1"), None);
        assert_eq!(written(rig, theirs, write, &change).await?.0, 422);
        assert_eq!(direct.leave(direct.listing_id, Uuid::now_v7()).await?.0, 201);

        // Staff list it by its side and where the listing is, see its card, and send it nothing.
        for (query, how_many) in [
            ("side=sell", 1),
            ("side=buy", 1),
            ("side=sell&region=99999", 1),
            ("side=sell&region=11111", 0),
        ] {
            let (_, page) = rig.get(agent, &format!("{STAFF}?{query}")).await?;
            assert_eq!(page["items"].as_array().map(Vec::len), Some(how_many), "{query}: {page}");
        }
        let seen = direct.staff(request_id).await?;
        assert_eq!(
            (&seen["side"], &seen["listing"]["handled_by"], &seen["settle_on"]),
            (&json!("sell"), &json!("direct"), &Value::Null)
        );
        assert_eq!(rig.get(agent, &format!("{STAFF}/{request_id}/listings")).await?.0, 422);
        let sends = format!("{STAFF}/{request_id}/sends");
        let write = (Method::POST, sends.as_str(), None, Some(Uuid::now_v7()));
        let send = json!({ "listing_id": direct.listing_id });
        assert_eq!(written(rig, agent, write, &send).await?.0, 422);

        // A sale signed waits for its balance, whoever takes the request then, and broken off it is worked on again.
        let signed = |listing_id: ListingId, settle_on: &str| {
            json!({ "kind": "sale_signed", "listing_id": listing_id, "signed_on": "2001-01-02", "settle_on": settle_on })
        };
        let sold = signed(direct.listing_id, "2999-01-01");
        assert_eq!(code(&direct.step(agent, request_id, sold.clone()).await?), (409, "wrong_stage"));
        assert_eq!(direct.step(agent, request_id, json!({ "kind": "assigned" })).await?.0, 200);
        assert_eq!(code(&direct.step(agent, request_id, signed(draft, "2999-01-01")).await?), (409, "not_offered"));
        let backwards = signed(direct.listing_id, "2001-01-01");
        assert_eq!(direct.step(agent, request_id, backwards).await?.0, 422);
        let (status, settling) = direct.step(agent, request_id, sold).await?;
        assert_eq!(
            (status, &settling["status"], &settling["settle_on"]),
            (200, &json!("settling"), &json!("2999-01-01"))
        );
        let colleague = rig.staff_as("agent-2", "DealAgent")?;
        let (_, taken) = direct.step(&colleague, request_id, json!({ "kind": "assigned" })).await?;
        assert_eq!((&taken["status"], &taken["assigned_to"]), (&json!("settling"), &json!("agent-2")));
        let broken = json!({ "kind": "sale_broken" });
        let (_, working) = direct.step(agent, request_id, broken.clone()).await?;
        assert_eq!((&working["status"], &working["settle_on"]), (&json!("working"), &Value::Null));
        assert_eq!(code(&direct.step(agent, request_id, broken).await?), (409, "wrong_stage"));
        let contract = json!({ "kind": "contracted", "starts_on": "2001-01-01", "ends_on": "2001-02-01" });
        assert_eq!(direct.step(agent, request_id, contract).await?.0, 422, "a seller's is on the listing");

        // Ended, the listing may be sold by another.
        assert_eq!(rig.post(theirs, &format!("{path}/end"), json!({})).await?.0, 200);
        made(&direct.asks(&partner, &sell).await?)?;
        assert!(rows::told_in_other_words(store).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_place_never_listed_is_sold_as_the_listing_its_agent_made_of_it() -> TestResult {
    run_in_production_database("direct_site", |admin| async move {
        let direct = Direct::new(admin).await?;
        let store = &direct.rig.admin;
        let agent = direct.agent.as_str();
        // One of no business sells so too, and as many places as they have.
        let mut asked = Vec::new();
        for _ in 0..2 {
            asked.push(made(
                &direct.asks(&direct.buyer, &to_sell(None, &place())).await?,
            )?);
        }
        let region = format!("{STAFF}?side=sell&region=11111");
        let (_, page) = direct.rig.get(agent, &region).await?;
        assert_eq!(
            page["items"].as_array().map(Vec::len),
            Some(2),
            "where they are is not known"
        );

        let brokerages = (direct.brokerage, "brokerage");
        let listing_id = rows::out(store, brokerages, "private", ("factory", 1)).await?;
        let listed = |listing_id: ListingId| json!({ "kind": "listed", "listing_id": listing_id });
        let owners = direct
            .step(agent, asked[0], listed(direct.listing_id))
            .await?;
        assert_eq!(code(&owners), (409, "not_offered"));
        let (status, seen) = direct.step(agent, asked[0], listed(listing_id)).await?;
        assert_eq!(
            (status, &seen["listing_id"], &seen["listing"]["handled_by"]),
            (200, &json!(listing_id), &json!("platform_brokerage")),
            "{seen}"
        );
        let other = direct.step(agent, asked[1], listed(listing_id)).await?;
        assert_eq!(code(&other), (409, "already_entrusted"));

        // Its member sees which it is, and still says where the place is when they change something.
        let path = format!("{MINE}/{}", asked[0]);
        let (_, mine) = direct.rig.get(&direct.buyer, &path).await?;
        assert_eq!(mine["request"]["listing_id"], json!(listing_id));
        for (conditions, status) in [(json!({}), 422), (place(), 200)] {
            let change = json!({ "purpose": "leaseback", "conditions": conditions, "note": null });
            let write = (Method::PUT, path.as_str(), Some("1"), None);
            let answer = written(&direct.rig, &direct.buyer, write, &change).await?;
            assert_eq!(answer.0, status, "{}", answer.1);
        }

        // A buyer's request sells nothing.
        let buys = direct.left().await?;
        assert_eq!(direct.step(agent, buys, listed(listing_id)).await?.0, 422);
        let contract =
            json!({ "kind": "contracted", "starts_on": "2001-01-01", "ends_on": "2001-02-01" });
        assert_eq!(direct.step(agent, buys, contract).await?.0, 200);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_left_to_the_brokerage_goes_to_the_one_open_request() -> TestResult {
    run_in_production_database("direct_left", |admin| async move {
        let direct = Direct::new(admin).await?;
        let store = &direct.rig.admin;
        let key = Uuid::now_v7();
        let (status, made) = direct.leave(direct.listing_id, key).await?;
        assert_eq!(status, 201, "{made}");
        let one = &made["listings"][0];
        assert_eq!(
            (&one["answer"], &one["by_member"], &one["new"]),
            (&json!("broker"), &json!(true), &json!(false))
        );
        // They read the words of leaving one listing, so those are what they agreed to, and once.
        let agreed = &made["agreements"];
        assert_eq!(agreed.as_array().map(Vec::len), Some(1), "{agreed}");
        assert_eq!(agreed[0]["listing_id"], json!(direct.listing_id));
        assert_eq!(
            agreed[0]["terms"]["what"],
            "사는 분만 내요. 파는 분은 내지 않아요."
        );
        let again = direct.leave(direct.listing_id, key).await?;
        assert_eq!(again, (201, made), "pressed twice it is one");

        // Another goes to the same request, two pressed at once too.
        let more = [
            listed(store, direct.firm, direct.seller_id).await?,
            listed(store, direct.firm, direct.seller_id).await?,
        ];
        let (first, second) = tokio::join!(
            direct.leave(more[0], Uuid::now_v7()),
            direct.leave(more[1], Uuid::now_v7())
        );
        assert_eq!((first?.0, second?.0), (200, 200));
        let (_, mine) = direct.rig.get(&direct.buyer, MINE).await?;
        assert_eq!(mine["items"].as_array().map(Vec::len), Some(1), "{mine}");
        let request_id: DealRequestId =
            serde_json::from_value(mine["items"][0]["request_id"].clone())?;
        let seen = direct.staff(request_id).await?;
        assert_eq!(seen["listings"].as_array().map(Vec::len), Some(3));
        assert_eq!(seen["steps"][0]["detail"]["fee_percent"], json!(0.5));
        assert_eq!(
            seen["steps"].as_array().map(Vec::len),
            Some(4),
            "asked, and three left, each once"
        );
        let (_, list) = direct.rig.get(&direct.agent, STAFF).await?;
        assert_eq!(
            (
                &list["items"][0]["sent_count"],
                &list["items"][0]["answered_count"]
            ),
            (&json!(0), &json!(0)),
            "what the member found is not what the agent sent"
        );

        // It is the member's to take out, not the agent's; and only one its owner lists themselves is left so.
        let version = seen["version"].to_string();
        let unsent =
            json!({ "what": { "kind": "unsent", "listing_id": direct.listing_id }, "memo": null });
        let path = format!("{STAFF}/{request_id}/steps");
        let write = (
            Method::POST,
            path.as_str(),
            Some(version.as_str()),
            Some(Uuid::now_v7()),
        );
        let answer = written(&direct.rig, &direct.agent, write, &unsent).await?;
        assert_eq!(code(&answer), (409, "not_offered"));
        let theirs: OrganizationId =
            sqlx::query_scalar("SELECT organization_id FROM member.deal_brokerage")
                .fetch_one(store)
                .await?;
        let brokered = rows::out(store, (theirs, "brokerage"), "public", ("factory", 1)).await?;
        assert_eq!(direct.leave(brokered, Uuid::now_v7()).await?.0, 422);
        let nowhere = direct.leave(ListingId::now_v7(), Uuid::now_v7()).await?;
        assert_eq!(code(&nowhere), (404, "no_such_listing"));

        // The fee they read must be the one in force.
        assert_eq!(direct.answer(request_id, "no", None).await?.0, 200);
        assert_eq!(direct.answer(request_id, "broker", None).await?.0, 422);
        assert_eq!(
            code(&direct.answer(request_id, "broker", Some(9)).await?),
            (409, "notice_changed")
        );
        assert_eq!(
            direct.answer(request_id, "direct", None).await?.0,
            422,
            "the service writes that"
        );
        assert_eq!(direct.answer(request_id, "broker", Some(1)).await?.0, 200);
        assert!(rows::told_in_other_words(store).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn the_number_of_who_lists_it_is_given_while_they_agree_and_the_buyer_leaves_it() -> TestResult
{
    run_in_production_database("direct_number", |admin| async move {
        let direct = Direct::new(admin).await?;
        let store = &direct.rig.admin;
        let request_id = direct.left().await?;
        let listing_id = direct.listing_id;
        let agent = direct.agent.as_str();

        // The screen that lists offers the consent, and asks none.
        let (_, asked) = direct
            .rig
            .get(&direct.seller, "/v1/me/consents/actions/direct_listing")
            .await?;
        assert_eq!(asked["required"], json!([]), "{asked}");
        assert_eq!(asked["offered"][0]["terms_id"], "third-party-now");
        let kept = direct.number(agent, request_id, listing_id).await?;
        assert_eq!(code(&kept), (409, "seller_not_consented"));

        direct
            .consent(&direct.seller, "third-party-now", true)
            .await?;
        for who in [agent, &direct.admin] {
            let (status, given) = direct.number(who, request_id, listing_id).await?;
            assert_eq!(
                (status, &given["name"], &given["phone"]),
                (200, &json!(SELLER), &json!("010-0000-0000"))
            );
        }
        let route = format!("POST {STAFF}/{{request_id}}/seller-contact");
        let looks = rows::looks(store, &route).await?;
        assert_eq!(looks.len(), 2);
        assert!(looks.iter().all(|look| {
            let said = look.to_string();
            look["member_ids"] == json!([direct.seller_id])
                && said.contains(&request_id.to_string())
                && !said.contains(SELLER)
                && !said.contains("010-0000-0000")
        }));
        for who in [&direct.buyer, &direct.seller, ""] {
            assert!(matches!(
                direct.number(who, request_id, listing_id).await?.0,
                401 | 403
            ));
        }
        let mine = direct
            .rig
            .get(&direct.buyer, &format!("{MINE}/{request_id}"))
            .await?
            .1;
        assert!(!mine.to_string().contains(SELLER) && !mine.to_string().contains("010-0000-0000"));

        // Not of one the buyer did not leave, nor once they chose otherwise.
        let other = listed(store, direct.firm, direct.seller_id).await?;
        assert_eq!(
            code(&direct.number(agent, request_id, other).await?),
            (409, "not_asked")
        );
        assert_eq!(direct.answer(request_id, "no", None).await?.0, 200);
        assert_eq!(
            code(&direct.number(agent, request_id, listing_id).await?),
            (409, "not_asked")
        );
        assert_eq!(direct.answer(request_id, "broker", Some(1)).await?.0, 200);
        assert_eq!(direct.number(agent, request_id, listing_id).await?.0, 200);

        // Nor once they took it back, though they agreed to older terms before; nor of who left the business.
        rows::publish(
            store,
            &json!([rows::third_party("third-party-new", "2002-01-01")]),
        )
        .await?;
        direct
            .consent(&direct.buyer, "third-party-new", true)
            .await?;
        direct
            .consent(&direct.seller, "third-party-new", true)
            .await?;
        assert_eq!(direct.number(agent, request_id, listing_id).await?.0, 200);
        direct
            .consent(&direct.seller, "third-party-new", false)
            .await?;
        let kept = direct.number(agent, request_id, listing_id).await?;
        assert_eq!(code(&kept), (409, "seller_not_consented"));
        direct
            .consent(&direct.seller, "third-party-new", true)
            .await?;
        let second = member(store, "sub-second", "합성 둘째").await?;
        rows::place(store, direct.firm, second, Role::Representative, "nts").await?;
        // Given to another of the firm, what the one before agreed to is not theirs: their number waits for their own.
        give(store, listing_id, second).await?;
        let kept = direct.number(agent, request_id, listing_id).await?;
        assert_eq!(code(&kept), (409, "seller_not_consented"));
        verified(store, second, None).await?;
        let theirs = direct.rig.member("sub-second")?;
        direct.consent(&theirs, "third-party-new", true).await?;
        assert_eq!(direct.number(agent, request_id, listing_id).await?.0, 200);
        give(store, listing_id, direct.seller_id).await?;
        rows::end(store, direct.firm, direct.seller_id).await?;
        let kept = direct.number(agent, request_id, listing_id).await?;
        assert_eq!(code(&kept), (409, "seller_not_consented"));

        // Who lists it lets fewer see it: the buyer who found it no longer does, until the agent sends it.
        sqlx::query(
            "UPDATE listing.listing SET visibility = 'verified_business' WHERE listing_id = $1",
        )
        .bind(listing_id)
        .execute(store)
        .await?;
        let path = format!("{MINE}/{request_id}");
        let (_, mine) = direct.rig.get(&direct.buyer, &path).await?;
        assert_eq!(mine["listings"][0]["card"], Value::Null, "{mine}");
        let refused = direct.answer(request_id, "broker", Some(1)).await?;
        assert_eq!(code(&refused), (404, "no_such_listing"));
        let seen = direct.staff(request_id).await?;
        assert!(seen["listings"][0]["card"].is_object(), "{seen}");
        assert!(!direct.shown().await?);
        let sends = format!("{STAFF}/{request_id}/sends");
        let write = (Method::POST, sends.as_str(), None, Some(Uuid::now_v7()));
        let sent = written(
            &direct.rig,
            agent,
            write,
            &json!({ "listing_id": listing_id }),
        )
        .await?;
        assert_eq!(sent.0, 200, "{}", sent.1);
        assert!(direct.shown().await?);
        let (_, mine) = direct.rig.get(&direct.buyer, &path).await?;
        assert!(mine["listings"][0]["card"].is_object(), "{mine}");
        assert_eq!(
            mine["listings"][0]["answer"], "broker",
            "what they chose stands"
        );

        // Nor once it is off the market, nor for a request that ended.
        sqlx::query("UPDATE listing.listing SET visibility = 'private' WHERE listing_id = $1")
            .bind(listing_id)
            .execute(store)
            .await?;
        assert_eq!(
            code(&direct.number(agent, request_id, listing_id).await?),
            (409, "not_offered")
        );
        assert_eq!(
            direct
                .rig
                .post(
                    &direct.buyer,
                    &format!("{MINE}/{request_id}/end"),
                    json!({})
                )
                .await?
                .0,
            200
        );
        assert_eq!(
            code(&direct.number(agent, request_id, listing_id).await?),
            (409, "request_ended")
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_agent_is_given_no_more_numbers_in_a_day_than_a_person_calls() -> TestResult {
    run_in_production_database("direct_many", |admin| async move {
        let direct = Direct::new(admin).await?;
        let store = &direct.rig.admin;
        let request_id = direct.left().await?;
        direct.consent(&direct.seller, "third-party-now", true).await?;
        assert_eq!(direct.number(&direct.agent, request_id, direct.listing_id).await?.0, 200);

        // As many others' listings, each of its own owner, who has no organization.
        sqlx::query(
            "WITH others AS (SELECT gen_random_uuid() AS listing_id, gen_random_uuid() AS owner FROM generate_series(1, $2)), \
             kept AS (INSERT INTO listing.listing_version (listing_id, version, publication, revision, \
                     owner_member_id, contract, body, updated_at, recorded_at) \
                 SELECT listing_id, 1, 'published', 'none', owner, 'synthetic', '{}', now(), now() FROM others), \
             out AS (INSERT INTO listing.listing (listing_id, version, publication, revision, published_version, \
                     owner_member_id, filterable, body, updated_at) \
                 SELECT listing_id, 1, 'published', 'none', 1, owner, '{}', '{}', now() FROM others) \
             INSERT INTO member.seller_look (staff_id, looked_on, request_id, listing_id) \
             SELECT staff_id, (now() AT TIME ZONE 'Asia/Seoul')::date, $1, listing_id FROM others CROSS JOIN unnest(ARRAY['agent-1', 'agent-2']) AS staff (staff_id)",
        )
        .bind(request_id)
        .bind(i32::try_from(SELLERS_A_DAY)? - 1)
        .execute(store)
        .await?;
        let again = direct.number(&direct.agent, request_id, direct.listing_id).await?;
        assert_eq!(again.0, 200, "one already given is not another");

        let second = member(store, "sub-second", "합성 둘째").await?;
        rows::place(store, direct.firm, second, Role::Representative, "nts").await?;
        verified(store, second, None).await?;
        direct.consent(&direct.rig.member("sub-second")?, "third-party-now", true).await?;
        let theirs = listed(store, direct.firm, second).await?;
        assert_eq!(direct.leave(theirs, Uuid::now_v7()).await?.0, 200);
        let past = direct.number(&direct.agent, request_id, theirs).await?;
        assert_eq!(code(&past), (429, "too_many_sellers"));
        assert!(past.1.get("phone").is_none());
        assert_eq!(direct.recorded("staff.seller_contact_refused").await?.len(), 1);
        assert_eq!(direct.number(&direct.admin, request_id, theirs).await?.0, 200, "each has their own");

        // Two at once, with one left to give.
        let another = direct.rig.staff_as("agent-2", "DealAgent")?;
        let (one, two) = tokio::join!(
            direct.number(&another, request_id, direct.listing_id),
            direct.number(&another, request_id, theirs)
        );
        let mut given = [one?.0, two?.0];
        given.sort_unstable();
        assert_eq!(given, [200, 429]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn an_agent_writes_to_who_lists_it_for_the_buyer_who_reads_none_of_it() -> TestResult {
    run_in_production_database("direct_reached", |admin| async move {
        let direct = Direct::new(admin).await?;
        let store = &direct.rig.admin;
        let request_id = direct.left().await?;
        let (buyer, seller, agent) = (&direct.buyer, &direct.seller, &direct.agent);

        // No consent to the number is asked for this.
        assert_eq!(
            direct.reach(&direct.admin, request_id, "합성").await?.0,
            403
        );
        let (status, begun) = direct.reach(agent, request_id, "합성 안내").await?;
        assert_eq!(
            (status, &begun["message"]["mine"]),
            (200, &json!(true)),
            "{begun}"
        );
        let id = begun["conversation_id"].as_str().ok_or("no id")?.to_owned();
        let same = direct.reach(agent, request_id, "합성 둘째 안내").await?;
        assert_eq!(same.1["conversation_id"], json!(id));

        // The owner sees the brokerage, why it writes, and nothing of the buyer.
        let (_, listed) = direct.rig.get(seller, TALKS).await?;
        let one = &listed["items"][0];
        assert_eq!(
            one["other"],
            json!({ "kind": "brokerage", "name": "합성 중개사무소", "changed_at": null, "changed_to": null })
        );
        assert_eq!(
            (&one["for_a_buyer"], &one["request"], &one["unread"]),
            (&json!(true), &Value::Null, &json!(2))
        );
        assert!(!listed.to_string().contains(&request_id.to_string()));
        assert!(!listed.to_string().contains(&direct.buyer_id.to_string()));
        let theirs = format!("{TALKS}/{id}/messages");
        assert_eq!(
            direct.rig.get(seller, &theirs).await?.1["messages"][0]["text"],
            "합성 안내"
        );
        assert_eq!(direct.say(seller, &theirs, "합성 답").await?.0, 200);

        // Neither the buyer nor the office reads it as a member; the agents do as staff, by its request.
        for who in [buyer, &direct.rig.member("sub-broker")?] {
            assert_eq!(
                code(&direct.rig.get(who, &theirs).await?),
                (404, "no_such_conversation")
            );
            assert!(!direct
                .rig
                .get(who, TALKS)
                .await?
                .1
                .to_string()
                .contains(&id));
        }
        let (_, page) = direct
            .rig
            .get(agent, "/v1/staff/conversations?unread=true")
            .await?;
        let one = &page["items"][0];
        assert_eq!(
            (
                &one["conversation_id"],
                &one["request"]["request_id"],
                &one["last_message"]["text"]
            ),
            (&json!(id), &json!(request_id), &json!("합성 답"))
        );
        // Whose words a look shows is on record: the owner's, who wrote last, and what was written for the buyer.
        let read = format!("/v1/staff/conversations/{id}");
        assert_eq!(direct.rig.get(agent, &read).await?.0, 200);
        assert_eq!(direct.rig.get(agent, &format!("{read}/messages")).await?.0, 200);
        let both = BTreeSet::from([direct.buyer_id, direct.seller_id]);
        for (route, whose) in [
            ("", BTreeSet::from([direct.seller_id])),
            ("/{conversation_id}", BTreeSet::from([direct.seller_id])),
            ("/{conversation_id}/messages", both),
        ] {
            let looks = rows::looks(store, &format!("GET /v1/staff/conversations{route}")).await?;
            assert_eq!(looks.len(), 1, "{route}");
            let seen: BTreeSet<MemberId> = serde_json::from_value(looks[0]["member_ids"].clone())?;
            assert_eq!(seen, whose, "{route}");
        }
        // The office's members, who do not read it, are told of it all the same.
        let broker = direct.rig.member("sub-broker")?;
        let (_, told) = direct.rig.get(&broker, "/v1/me/notifications").await?;
        assert_eq!(told.to_string().matches("conversation_message").count(), 1);
        let said = format!("/v1/staff/conversations/{id}/messages");
        // The owner reads who of the brokerage wrote, and what the roster has of them.
        let load = rows::load(store).await?;
        rows::roster_person(store, load, OFFICE, ("합성 담당", "공인중개사", None)).await?;
        let named = direct.rig.agent("agent-1", "합성 담당")?;
        assert_eq!(direct.say(&named, &said, "합성 셋째").await?.0, 200);
        let (_, read) = direct.rig.get(seller, &theirs).await?;
        let last = read["messages"].as_array().and_then(|all| all.last());
        assert_eq!(
            last.ok_or("nothing was said")?["author"],
            json!({ "name": "합성 담당", "division": "공인중개사" })
        );

        // The buyer writes to the owner after all: that is on the request, and the agent writes no more.
        let (_, none) = direct
            .rig
            .get(buyer, &format!("{TALKS}?listing_id={}", direct.listing_id))
            .await?;
        assert_eq!(none["items"], json!([]));
        let own = json!({ "listing_id": direct.listing_id, "text": "합성 직접" });
        let key = Uuid::now_v7();
        for _ in 0..2 {
            let (status, begun) = written(
                &direct.rig,
                buyer,
                (Method::POST, TALKS, None, Some(key)),
                &own,
            )
            .await?;
            assert_eq!(status, 200, "{begun}");
            assert_ne!(begun["conversation_id"], json!(id));
        }
        let (_, one) = direct
            .rig
            .get(buyer, &format!("{TALKS}?listing_id={}", direct.listing_id))
            .await?;
        assert_eq!(one["items"].as_array().map(Vec::len), Some(1));
        let seen = direct.staff(request_id).await?;
        assert_eq!(seen["listings"][0]["answer"], "direct");
        let chosen: Vec<&Value> = seen["steps"]
            .as_array()
            .ok_or("no steps")?
            .iter()
            .filter(|step| step["kind"] == "answered")
            .map(|step| &step["detail"]["answer"])
            .collect();
        assert_eq!(
            chosen,
            [&json!("direct"), &json!("broker")],
            "what was before stays"
        );
        assert_eq!(
            code(&direct.reach(agent, request_id, "합성").await?),
            (409, "not_asked")
        );
        assert_eq!(
            code(&direct.say(agent, &said, "합성").await?),
            (409, "conversation_paused")
        );
        assert_eq!(
            code(&direct.say(seller, &theirs, "합성").await?),
            (409, "conversation_paused")
        );

        // Left again, it goes on, and it goes with the buyer's request.
        assert_eq!(direct.answer(request_id, "broker", Some(1)).await?.0, 200);
        assert_eq!(direct.say(agent, &said, "합성 다시").await?.0, 200);
        sqlx::query("DELETE FROM member.deal_request WHERE request_id = $1")
            .bind(request_id)
            .execute(store)
            .await?;
        let (_, listed) = direct.rig.get(seller, TALKS).await?;
        assert!(
            !listed.to_string().contains(&id)
                && listed["items"].as_array().map(Vec::len) == Some(1)
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn an_owner_who_wants_none_from_the_brokerage_hears_from_buyers_alone() -> TestResult {
    run_in_production_database("direct_stopped", |admin| async move {
        let direct = Direct::new(admin).await?;
        let store = &direct.rig.admin;
        let request_id = direct.left().await?;
        let (buyer, seller, agent) = (&direct.buyer, &direct.seller, &direct.agent);
        let listing_id = direct.listing_id;
        direct.consent(seller, "third-party-now", true).await?;
        let (status, begun) = direct.reach(agent, request_id, "합성 안내").await?;
        assert_eq!(status, 200, "{begun}");
        let id = begun["conversation_id"].as_str().ok_or("no id")?.to_owned();
        let contact = "/v1/me/brokerage-contact";
        let of_it = format!("/v1/deal-notice?listing_id={listing_id}");
        let (_, before) = direct.rig.get(seller, contact).await?;
        assert_eq!(
            before,
            json!({ "brokerage": "합성 중개사무소", "refused": false })
        );
        assert_eq!(
            direct.rig.get(buyer, &of_it).await?.1["notice"]["direct_only"],
            json!(false)
        );

        // The agent and the owner agree to meet, which stopping calls off.
        let starts_at = chrono::Utc::now() + chrono::TimeDelta::days(3);
        let visit = json!({ "starts_at": starts_at, "place": "합성 정문" });
        let propose = format!("/v1/staff/conversations/{id}/visits");
        let write = (Method::POST, propose.as_str(), None, Some(Uuid::now_v7()));
        let (status, proposed) = written(&direct.rig, agent, write, &visit).await?;
        assert_eq!(status, 200, "{proposed}");
        let agree = format!("{TALKS}/{id}/visits/{}/agree", proposed["number"]);
        let (_, agreed) = direct.rig.post(seller, &agree, json!({})).await?;
        assert_eq!(agreed["visit"]["place"], "합성 정문", "{agreed}");

        // Pressed twice it is said once.
        for _ in 0..2 {
            let (status, stopped) = direct
                .rig
                .post(seller, &format!("{TALKS}/{id}/block"), json!({}))
                .await?;
            assert_eq!(
                (status, &stopped["state"], &stopped["mine_to_open"]),
                (200, &json!("blocked"), &json!(true)),
                "{stopped}"
            );
        }
        let said = format!("/v1/staff/conversations/{id}/messages");
        assert_eq!(
            code(&direct.say(agent, &said, "합성").await?),
            (409, "conversation_blocked")
        );
        let (_, read) = direct.rig.get(agent, &said).await?;
        assert_eq!(read["visits"][0]["state"], "cancelled", "{read}");
        assert_eq!(
            code(&direct.reach(agent, request_id, "합성").await?),
            (409, "direct_only")
        );
        assert_eq!(
            code(&direct.number(agent, request_id, listing_id).await?),
            (409, "direct_only")
        );

        // The agent and the buyer are told at once, and neither who it was.
        let seen = direct.staff(request_id).await?;
        assert_eq!(seen["listings"][0]["direct_only"], json!(true));
        let steps = seen["steps"].as_array().ok_or("no steps")?;
        assert_eq!(
            steps
                .iter()
                .filter(|step| step["kind"] == "seller_refused")
                .count(),
            1
        );
        let (_, mine) = direct
            .rig
            .get(buyer, &format!("{MINE}/{request_id}"))
            .await?;
        assert_eq!(mine["listings"][0]["direct_only"], json!(true), "{mine}");
        let told: Vec<String> = sqlx::query_scalar(
            "SELECT m.zitadel_sub FROM member.notification n JOIN member.member m USING (member_id) \
             WHERE n.kind = 'deal_seller_refused' ORDER BY 1",
        )
        .fetch_all(store)
        .await?;
        assert_eq!(told, ["sub-broker", "sub-buyer"]);
        assert!(rows::told_in_other_words(store).await?.is_empty());

        // No other listing of theirs may be left, which the screen knows before; a buyer still writes to them.
        assert_eq!(
            direct.rig.get(buyer, &of_it).await?.1["notice"]["direct_only"],
            json!(true)
        );
        let other = listed(store, direct.firm, direct.seller_id).await?;
        assert_eq!(
            code(&direct.leave(other, Uuid::now_v7()).await?),
            (409, "direct_only")
        );
        let own = json!({ "listing_id": listing_id, "text": "합성 직접" });
        let write = (Method::POST, TALKS, None, Some(Uuid::now_v7()));
        assert_eq!(written(&direct.rig, buyer, write, &own).await?.0, 200);

        // It stays when the conversation is gone, and is taken back where the business says what it hears of.
        sqlx::query("DELETE FROM member.deal_request WHERE request_id = $1")
            .bind(request_id)
            .execute(store)
            .await?;
        let (_, now) = direct.rig.get(seller, contact).await?;
        assert_eq!(now["refused"], json!(true));
        let again = (Method::PUT, contact, None, None);
        let (status, now) =
            written(&direct.rig, seller, again, &json!({ "refused": false })).await?;
        assert_eq!((status, &now["refused"]), (200, &json!(false)), "{now}");
        let request_id = direct.left().await?;
        let (status, begun) = direct.reach(agent, request_id, "합성 다시").await?;
        assert_eq!(status, 200, "{begun}");
        let none = (Method::PUT, contact, None, None);
        let refused = written(&direct.rig, buyer, none, &json!({ "refused": true })).await?;
        assert_eq!(refused.0, 422, "one of no business");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_is_written_to_a_listing_goes_to_who_listed_it_and_to_the_representative_once_they_left(
) -> TestResult {
    run_in_production_database("direct_heir", |admin| async move {
        let direct = Direct::new(admin).await?;
        let (rig, store) = (&direct.rig, &direct.rig.admin);
        // Of the firm's three, who listed it is the last to come.
        let mut people = Vec::new();
        for (sub, name) in [("sub-second", "합성 둘째"), ("sub-lister", "합성 셋째")] {
            let person = member(store, sub, name).await?;
            rows::place(store, direct.firm, person, Role::Representative, "nts").await?;
            people.push(person);
        }
        let (second, lister) = (rig.member("sub-second")?, rig.member("sub-lister")?);
        let listing_id = listed(store, direct.firm, people[1]).await?;
        let told = |who: String| async move {
            let (_, page) = rig
                .get(&who, "/v1/me/notifications?unread_only=true")
                .await?;
            let counted: TestResult<usize> =
                Ok(page.to_string().matches("conversation_message").count());
            counted
        };
        let new = json!({ "listing_id": listing_id, "text": "합성 물음" });
        let write = (Method::POST, TALKS, None, Some(Uuid::now_v7()));
        let (status, begun) = written(rig, &direct.buyer, write, &new).await?;
        assert_eq!(status, 200, "{begun}");
        let id = begun["conversation_id"].as_str().ok_or("no id")?;
        let (one, words) = (format!("{TALKS}/{id}"), format!("{TALKS}/{id}/messages"));
        assert_eq!(
            (
                told(lister.clone()).await?,
                told(direct.seller.clone()).await?
            ),
            (1, 0)
        );
        assert_eq!(
            rig.get(&direct.buyer, &one).await?.1["other"]["changed_at"],
            Value::Null
        );

        // Given to another of the firm, it is theirs from then on, and the buyer is told; and given back so again.
        for owner in [people[0], people[1]] {
            give(store, listing_id, owner).await?;
            let seen = rig.get(&direct.buyer, &one).await?.1;
            assert!(seen["other"]["changed_at"].is_string(), "{seen}");
            assert_eq!(direct.say(&direct.buyer, &words, "합성 물음").await?.0, 200);
            assert_eq!(
                told(second.clone()).await?,
                1,
                "once, and no more once it is another's"
            );
        }

        // They leave with it unread: it waits for those who stay, they see no more of it, and the buyer is told.
        rows::end(store, direct.firm, people[1]).await?;
        assert_eq!(
            code(&rig.get(&lister, &words).await?),
            (404, "no_such_conversation")
        );
        assert_eq!(told(lister.clone()).await?, 0);
        let waits = rig
            .get(&direct.seller, "/v1/me/notifications/unread")
            .await?
            .1;
        assert_eq!(waits["contacts"], 3, "{waits}");
        assert!(rig.get(&direct.buyer, &one).await?.1["other"]["changed_at"].is_string());
        assert_eq!(
            rig.get(&direct.seller, &one).await?.1["other"]["changed_at"],
            Value::Null
        );
        assert_eq!(
            direct.say(&direct.buyer, &words, "합성 둘째 물음").await?.0,
            200
        );
        assert_eq!(
            (told(direct.seller.clone()).await?, told(second).await?),
            (1, 1),
            "the second still has the one of when it was theirs"
        );

        // With no one left nothing is written there, and the listing is no one's to write to.
        for person in [direct.seller_id, people[0]] {
            rows::end(store, direct.firm, person).await?;
        }
        let shut = direct.say(&direct.buyer, &words, "합성").await?;
        assert_eq!(code(&shut), (409, "conversation_paused"));
        member(store, "sub-other", "합성 다른 손님").await?;
        let write = (Method::POST, TALKS, None, Some(Uuid::now_v7()));
        let none = written(rig, &rig.member("sub-other")?, write, &new).await?;
        assert_eq!(code(&none), (404, "no_such_listing"));

        // An office's assistant answers for no listing: its representative does.
        let office: OrganizationId =
            sqlx::query_scalar("SELECT organization_id FROM member.deal_brokerage")
                .fetch_one(store)
                .await?;
        let assistant = member(store, "sub-assistant", "합성 보조원").await?;
        rows::place(store, office, assistant, Role::Assistant, "roster").await?;
        let theirs = listed(store, office, assistant).await?;
        let new = json!({ "listing_id": theirs, "text": "합성 사무소 물음" });
        let write = (Method::POST, TALKS, None, Some(Uuid::now_v7()));
        assert_eq!(written(rig, &direct.buyer, write, &new).await?.0, 200);
        let (broker, assistant) = (rig.member("sub-broker")?, rig.member("sub-assistant")?);
        assert_eq!((told(broker).await?, told(assistant).await?), (1, 0));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_a_buyer_and_an_owner_wrote_stays_theirs_while_the_brokerage_has_the_listing(
) -> TestResult {
    run_in_production_database("direct_passed", |admin| async move {
        let direct = Direct::new(admin).await?;
        let (rig, store) = (&direct.rig, &direct.rig.admin);
        let broker_id: MemberId = sqlx::query_scalar(
            "SELECT member_id FROM member.member WHERE zitadel_sub = 'sub-broker'",
        )
        .fetch_one(store)
        .await?;
        let broker = rig.member("sub-broker")?;
        let new = json!({ "listing_id": direct.listing_id, "text": "합성 물음" });
        let write = || async {
            let write = (Method::POST, TALKS, None, Some(Uuid::now_v7()));
            let (status, begun) = written(rig, &direct.buyer, write, &new).await?;
            assert_eq!(status, 200, "{begun}");
            let id = begun["conversation_id"].as_str().ok_or("no id")?;
            TestResult::Ok(id.to_owned())
        };
        let theirs = write().await?;

        // The brokerage has it now: who writes about it writes to the brokerage, which reads nothing from before.
        let brokerages = Some((direct.brokerage, "brokerage"));
        pass(store, direct.listing_id, brokerages, broker_id).await?;
        let new_one = write().await?;
        assert_ne!(new_one, theirs);
        assert_eq!(write().await?, new_one);
        let old = format!("{TALKS}/{theirs}/messages");
        let none = rig.get(&broker, &old).await?;
        assert_eq!(code(&none), (404, "no_such_conversation"));
        let other = rig
            .get(&direct.seller, &format!("{TALKS}/{new_one}"))
            .await?;
        assert_eq!(code(&other), (404, "no_such_conversation"));

        // The buyer and the owner go on, neither told that another answers now, and the owner hears of it.
        let one = rig
            .get(&direct.buyer, &format!("{TALKS}/{theirs}"))
            .await?
            .1;
        assert_eq!(
            (
                &one["state"],
                &one["other"]["kind"],
                &one["other"]["changed_at"]
            ),
            (&json!("open"), &json!("business"), &Value::Null),
            "{one}"
        );
        let seller = direct.seller.as_str();
        assert_eq!(rig.get(seller, &old).await?.0, 200);
        assert_eq!(direct.say(&direct.buyer, &old, "합성 둘째").await?.0, 200);
        assert_eq!(direct.say(seller, &old, "합성 답").await?.0, 200);
        let (_, told) = rig.get(seller, "/v1/me/notifications").await?;
        assert!(told.to_string().contains(&theirs), "{told}");

        // Given back, it is the owner's again, and so is what they wrote before; what the brokerage was written is not.
        let back = Some((direct.firm, "business"));
        pass(store, direct.listing_id, back, direct.seller_id).await?;
        assert_eq!(write().await?, theirs);
        let one = rig
            .get(&direct.buyer, &format!("{TALKS}/{theirs}"))
            .await?
            .1;
        assert_eq!(one["other"]["changed_at"], Value::Null, "{one}");
        assert_eq!(
            rig.get(&broker, &format!("{TALKS}/{new_one}")).await?.0,
            200
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_contract_is_seen_by_both_and_the_brokerage_hears_that_its_seller_withdraws() -> TestResult
{
    run_in_production_database("direct_contract", |admin| async move {
        let direct = Direct::new(admin).await?;
        let (rig, store, seller) = (&direct.rig, &direct.rig.admin, direct.seller.as_str());
        direct.consent(seller, "third-party-now", true).await?;
        let request_id =
            made(&direct.asks(seller, &to_sell(Some(direct.listing_id), &json!({}))).await?)?;
        let mine = format!("{MINE}/{request_id}");
        assert_eq!(rig.get(seller, &mine).await?.1["request"]["contract"], Value::Null);
        assert_eq!(direct.staff(request_id).await?["listing_version"], 1);
        let held = "/v1/staff/listings-under-contract";
        assert_eq!(rig.get(&direct.agent, held).await?.1["items"], json!([]));

        // As the listing service writes it.
        let broker_id: MemberId = sqlx::query_scalar(
            "SELECT member_id FROM member.member WHERE zitadel_sub = 'sub-broker'",
        )
        .fetch_one(store)
        .await?;
        let brokerages = Some((direct.brokerage, "brokerage"));
        pass(store, direct.listing_id, brokerages, broker_id).await?;
        sqlx::query(
            "INSERT INTO listing.entrustment (listing_id, version, from_version, request_id, starts_on, ends_on) \
             VALUES ($1, 2, 1, $2, '2001-01-01', '2999-01-01')",
        )
        .bind(direct.listing_id)
        .bind(request_id)
        .execute(store)
        .await?;
        let contract = json!({ "starts_on": "2001-01-01", "ends_on": "2999-01-01" });
        assert_eq!(rig.get(seller, &mine).await?.1["request"]["contract"], contract);
        let seen = direct.staff(request_id).await?;
        assert_eq!((&seen["contract"], &seen["listing_version"]), (&contract, &json!(2)));
        // The list says what is sold as the request itself does.
        let listed = rig.get(&direct.agent, "/v1/staff/deal-requests?side=sell").await?.1;
        assert_eq!(listed["items"][0]["listing"], seen["listing"]);
        assert_eq!(seen["listing"]["handled_by"], "platform_brokerage");
        for who in [&direct.agent, &direct.admin] {
            let (status, page) = rig.get(who, held).await?;
            assert_eq!(status, 200, "{page}");
            let one = &page["items"][0];
            assert_eq!(
                (&one["listing_id"], &one["listing_version"], &one["request_id"], &one["ends_on"]),
                (&json!(direct.listing_id), &json!(2), &json!(request_id), &contract["ends_on"])
            );
            assert_eq!(
                (&one["number"], &one["card"]["handled_by"]),
                (&seen["number"], &json!("platform_brokerage"))
            );
            assert_eq!(page["items"].as_array().map(Vec::len), Some(1));
        }
        assert!(matches!(rig.get(seller, held).await?.0, 401 | 403));

        // The request ends and the contract does not: whoever has the listing hears of it, once.
        let broker = rig.member("sub-broker")?;
        let heard = || async {
            let (_, told) = rig.get(&broker, "/v1/me/notifications").await?;
            TestResult::Ok(told.to_string().matches("deal_seller_withdrew").count())
        };
        assert_eq!(heard().await?, 0);
        for _ in 0..2 {
            assert_eq!(rig.post(seller, &format!("{mine}/end"), json!({})).await?.0, 200);
        }
        assert_eq!(heard().await?, 1);
        assert_eq!(rig.get(seller, &mine).await?.1["request"]["contract"], contract);

        // Given back, the contract is over and there is nothing to hear of.
        let back = Some((direct.firm, "business"));
        pass(store, direct.listing_id, back, direct.seller_id).await?;
        assert_eq!(rig.get(seller, &mine).await?.1["request"]["contract"], Value::Null);
        assert_eq!(rig.get(&direct.agent, held).await?.1["items"], json!([]));
        made(&direct.asks(seller, &to_sell(Some(direct.listing_id), &json!({}))).await?)?;
        direct.consent(seller, "third-party-now", false).await?;
        assert_eq!(heard().await?, 1);
        assert!(rows::told_in_other_words(store).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_is_written_for_a_buyer_rings_the_owner_and_the_agents_alone() -> TestResult {
    run_in_production_database("direct_rings", |admin| async move {
        let direct = Direct::new(admin).await?;
        let rig = &direct.rig;
        let request_id = direct.left().await?;
        let broker = rig.member("sub-broker")?;
        let mut screens = [
            Screen::of(rig, &direct.seller, "").await?,
            Screen::open(&rig.app, &direct.agent, "/v1/staff/stream").await?,
            Screen::of(rig, &direct.buyer, "").await?,
            Screen::of(rig, &broker, "").await?,
        ];
        let store = tokio::spawn(follow_the_store(
            rig.state.pool.clone(),
            rig.state.live.clone(),
        ));
        for screen in &mut screens {
            screen.hears("again", &json!({})).await?;
            screen.hears("again", &json!({})).await?;
        }

        let (status, begun) = direct.reach(&direct.agent, request_id, "합성 안내").await?;
        assert_eq!(status, 200, "{begun}");
        let changed = json!({ "conversation_id": begun["conversation_id"] });
        let id = begun["conversation_id"].as_str().ok_or("no id")?;
        screens[0].reads(rig, &direct.seller, id).await?;
        screens[1].hears("conversation", &changed).await?;
        // The owner wants none from the brokerage, and then does again: what may be written changed.
        for refused in [true, false] {
            let contact = (Method::PUT, "/v1/me/brokerage-contact", None, None);
            let body = json!({ "refused": refused });
            assert_eq!(written(rig, &direct.seller, contact, &body).await?.0, 200);
            screens[0].reads(rig, &direct.seller, id).await?;
            screens[1].hears("conversation", &changed).await?;
        }
        // What a side read is no news of a message: staff's screen, which asks for those itself, is told so.
        for (who, path, mine) in [
            (
                &direct.seller,
                format!("/v1/me/conversations/{id}/read"),
                false,
            ),
            (
                &direct.agent,
                format!("/v1/staff/conversations/{id}/read"),
                true,
            ),
        ] {
            if mine {
                let messages = format!("/v1/me/conversations/{id}/messages");
                let write = (Method::POST, messages.as_str(), None, Some(Uuid::now_v7()));
                let new = json!({ "text": "합성 답" });
                assert_eq!(written(rig, &direct.seller, write, &new).await?.0, 200);
                screens[0].reads(rig, &direct.seller, id).await?;
                screens[1].hears("conversation", &changed).await?;
            }
            let number = if mine { 2 } else { 1 };
            assert_eq!(
                rig.post(who, &path, json!({ "number": number })).await?.0,
                204
            );
            screens[0].reads(rig, &direct.seller, id).await?;
            let read = json!({ "conversation_id": id, "read": { "mine": mine, "number": number } });
            screens[1].hears("conversation", &read).await?;
        }
        for screen in &mut screens {
            assert_eq!(
                screen.rung(Duration::from_secs(1)).await?,
                None,
                "each change once, and neither the buyer nor the brokerage's members"
            );
        }
        store.abort();
        Ok(())
    })
    .await
}
