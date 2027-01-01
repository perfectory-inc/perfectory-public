//! What a local office has of a buyer's request, as production's own logins: where it works, the lead its agent tells it
//! of, and what became of the listing it proposed. Never whose the request is.

mod shared;

use std::sync::Arc;

use axum::http::Method;
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::{membership::Role, organization::Kind};
use foundation_shared_kernel::{DealLeadId, DealRequestId, MemberId, OrganizationId};
use serde_json::{json, Value};
use shared::{
    rows,
    service::{code, member, verified, written, Rig},
    MemoryLedger,
};
use uuid::Uuid;

const MINE: &str = "/v1/me/deal-requests";
const STAFF: &str = "/v1/staff/deal-requests";
/// What only the agent may know of who asks.
const NAME: &str = "합성 의뢰인";
const WORDS: &str = "합성 회원의 말";

/// The brokerage that takes requests, two local offices, and a buyer who agreed to its terms.
struct Town {
    rig: Rig,
    office: OrganizationId,
    elsewhere: OrganizationId,
    buyer_id: MemberId,
    buyer: String,
    agent: String,
    /// The representative of `office`, and its assistant.
    broker: String,
    assistant: String,
    /// The representative of `elsewhere`.
    other: String,
}

impl Town {
    async fn new(store: sqlx::PgPool) -> TestResult<Self> {
        let rig = Rig::new(store, |state| {
            state.ledger = Arc::new(MemoryLedger::default());
        })
        .await?;
        let store = &rig.admin;
        let load = rows::load(store).await?;
        let mut offices = Vec::new();
        for (number, sub) in [
            ("99999-2099-00001", "sub-platform"),
            ("99999-2099-00002", "sub-broker"),
            ("99999-2099-00003", "sub-other"),
        ] {
            rows::roster_office(store, load, number, "영업중").await?;
            let office = rows::organization(store, Kind::Brokerage, number).await?;
            let person = member(store, sub, "합성 중개사").await?;
            rows::place(store, office, person, Role::Representative, "roster").await?;
            offices.push(office);
        }
        let helper = member(store, "sub-assistant", "합성 보조원").await?;
        rows::place(store, offices[1], helper, Role::Assistant, "roster").await?;
        rows::fee(store, 1, (offices[0], "recipient-a")).await?;
        let terms = json!([rows::third_party("third-party-now", "2001-01-01")]);
        rows::publish(store, &terms).await?;
        let buyer_id = member(store, "sub-buyer", NAME).await?;
        verified(store, buyer_id, None).await?;
        let town = Self {
            office: offices[1],
            elsewhere: offices[2],
            buyer_id,
            buyer: rig.member("sub-buyer")?,
            agent: rig.staff_as("agent-1", "DealAgent")?,
            broker: rig.member("sub-broker")?,
            assistant: rig.member("sub-assistant")?,
            other: rig.member("sub-other")?,
            rig,
        };
        let said = json!({ "terms_id": "third-party-now", "given": true });
        let agreed = town.rig.post(&town.buyer, "/v1/me/consents", said).await?;
        assert_eq!(agreed.0, 201, "{}", agreed.1);
        Ok(town)
    }

    /// The buyer's request for a place in `regions`.
    async fn asks(&self, regions: &Value) -> TestResult<DealRequestId> {
        let new = json!({ "purpose": "own_use", "conditions": { "regions": regions, "price_max_krw": 900_000_000 },
            "note": WORDS, "notice_version": 1, "listing_id": null });
        let write = (Method::POST, MINE, None, Some(Uuid::now_v7()));
        let (status, made) = written(&self.rig, &self.buyer, write, &new).await?;
        assert_eq!(status, 201, "{made}");
        Ok(serde_json::from_value(
            made["request"]["request_id"].clone(),
        )?)
    }

    async fn staff(&self, request_id: DealRequestId) -> TestResult<Value> {
        let path = format!("{STAFF}/{request_id}");
        let (status, body) = self.rig.get(&self.agent, &path).await?;
        assert_eq!(status, 200, "{body}");
        Ok(body)
    }

    /// The agent tells the offices of the request.
    async fn tells(&self, request_id: DealRequestId) -> TestResult<(u16, Value)> {
        let version = self.staff(request_id).await?["version"].to_string();
        let path = format!("{STAFF}/{request_id}/steps");
        let write = (
            Method::POST,
            path.as_str(),
            Some(version.as_str()),
            Some(Uuid::now_v7()),
        );
        let new = json!({ "what": { "kind": "offices_told" }, "memo": null });
        written(&self.rig, &self.agent, write, &new).await
    }

    async fn leads(&self, who: &str, office: OrganizationId) -> TestResult<Value> {
        let path = format!("/v1/organizations/{office}/deal-leads");
        let (status, page) = self.rig.get(who, &path).await?;
        assert_eq!(status, 200, "{page}");
        Ok(page["items"].clone())
    }

    /// `who` says `office` works in `areas`, having seen `version`.
    async fn works(
        &self,
        who: &str,
        office: OrganizationId,
        version: Option<&str>,
        areas: &Value,
    ) -> TestResult<(u16, Value)> {
        let path = format!("/v1/organizations/{office}/activity-areas");
        let write = (Method::PUT, path.as_str(), version, None);
        written(&self.rig, who, write, &json!({ "areas": areas })).await
    }

    /// How many of `kind` the member whose token `who` is was told, as they read it.
    async fn heard(&self, who: &str, kind: &str) -> TestResult<usize> {
        let (_, told) = self.rig.get(who, "/v1/me/notifications").await?;
        Ok(told
            .as_array()
            .ok_or("no notifications")?
            .iter()
            .filter(|one| one["kind"] == kind)
            .count())
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_office_says_where_it_works_and_begins_where_it_is() -> TestResult {
    run_in_production_database("office_areas", |admin| async move {
        let town = Town::new(admin).await?;
        let (broker, office) = (town.broker.as_str(), town.office);
        let path = format!("/v1/organizations/{office}/activity-areas");
        for who in [broker, &town.assistant] {
            let (_, now) = town.rig.get(who, &path).await?;
            assert_eq!(now, json!({ "version": 0, "areas": ["99999"] }));
        }
        assert_eq!(
            code(&town.rig.get(&town.other, &path).await?),
            (404, "no_such_brokerage")
        );
        let wider = json!(["99999", "98", "98"]);
        for (who, version, areas, why) in [
            (
                town.assistant.as_str(),
                Some("0"),
                &wider,
                (403, "brokers_only"),
            ),
            (
                town.other.as_str(),
                Some("0"),
                &wider,
                (404, "no_such_brokerage"),
            ),
            (broker, Some("0"), &json!([]), (422, "values_invalid")),
            (broker, Some("0"), &json!(["999"]), (422, "values_invalid")),
            (broker, None, &wider, (428, "version_unnamed")),
            (broker, Some("1"), &wider, (412, "version_changed")),
        ] {
            let refused = town.works(who, office, version, areas).await?;
            assert_eq!(code(&refused), why, "{areas}");
        }
        let one = json!({ "version": 1, "areas": ["98", "99999"] });
        assert_eq!(town.works(broker, office, Some("0"), &wider).await?.1, one);
        // Said again it is no new version, and who saw the first is told it changed.
        assert_eq!(town.works(broker, office, Some("1"), &wider).await?.1, one);
        let late = town
            .works(broker, office, Some("0"), &json!(["97"]))
            .await?;
        assert_eq!(code(&late), (412, "version_changed"));
        Ok(())
    })
    .await
}

// One story, read top to bottom: each step stands on the one before.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_offices_near_a_request_hear_of_it_and_never_whose_it_is() -> TestResult {
    run_in_production_database("office_leads", |admin| async move {
        let town = Town::new(admin).await?;
        let (rig, store) = (&town.rig, &town.rig.admin);
        let moved = town.works(&town.other, town.elsewhere, Some("0"), &json!(["98"])).await?;
        assert_eq!(moved.0, 200, "{}", moved.1);

        // Where no office works no one is told, and the agent sees that.
        let nowhere = town.asks(&json!(["97999"])).await?;
        let told = town.tells(nowhere).await?;
        assert_eq!((told.0, &told.1["steps"][0]["detail"]["offices"]), (200, &json!(0)));
        assert_eq!(told.1["offices_told"], 0);

        let request_id = town.asks(&json!(["99999"])).await?;
        let told = town.tells(request_id).await?.1;
        assert_eq!((&told["steps"][0]["detail"]["offices"], &told["offices_told"]), (&json!(1), &json!(1)));
        // Told again it goes to those that work there since; the brokerage itself is told of none.
        let wider = town.works(&town.other, town.elsewhere, Some("1"), &json!(["98", "99"])).await?;
        assert_eq!(wider.0, 200, "{}", wider.1);
        let again = town.tells(request_id).await?.1;
        assert_eq!((&again["steps"][0]["detail"]["offices"], &again["offices_told"]), (&json!(1), &json!(2)));
        for (who, news) in [(&town.broker, 1), (&town.assistant, 1), (&town.other, 1), (&rig.member("sub-platform")?, 0)] {
            assert_eq!(town.heard(who, "deal_lead_new").await?, news);
            assert_eq!(rig.get(who, "/v1/me/notifications/unread").await?.1["deal_leads"], news);
        }
        let (_, listed) = rig.get(&town.agent, &format!("{STAFF}?side=buy")).await?;
        let counts: Vec<_> = listed["items"].as_array().into_iter().flatten().map(|one| &one["offices_told"]).collect();
        assert_eq!(counts, [&json!(0), &json!(2)]);
        let (_, mine) = rig.get(&town.buyer, &format!("{MINE}/{request_id}")).await?;
        assert_eq!(mine["request"]["offices_told"], 2);

        let leads = town.leads(&town.broker, town.office).await?;
        assert_eq!(leads.as_array().map(Vec::len), Some(1));
        let lead = &leads[0];
        assert_eq!(
            (&lead["conditions"]["regions"], &lead["purpose"], &lead["new"], &lead["ended"], &lead["proposals"]),
            (&json!(["99999"]), &json!("own_use"), &json!(true), &json!(false), &json!([]))
        );
        let another = rig.get(&town.other, &format!("/v1/organizations/{}/deal-leads", town.office)).await?;
        assert_eq!(code(&another), (404, "no_such_brokerage"));

        // As the listing service writes them: an office shares a listing and proposes it.
        let listing_id = rows::out(store, (town.office, "brokerage"), "public", ("factory", 800_000_000)).await?;
        sqlx::query("UPDATE listing.listing SET co_brokerage = true WHERE listing_id = $1").bind(listing_id).execute(store).await?;
        let lead_id: DealLeadId = serde_json::from_value(lead["lead_id"].clone())?;
        sqlx::query("INSERT INTO listing.proposal (lead_id, listing_id) VALUES ($1, $2)")
            .bind(lead_id)
            .bind(listing_id)
            .execute(store)
            .await?;
        rows::told_now(&rig.state.pool).await?;
        let platform = rig.member("sub-platform")?;
        assert_eq!(town.heard(&platform, "deal_proposed").await?, 1);
        let state = || async {
            TestResult::Ok(town.leads(&town.broker, town.office).await?[0]["proposals"][0]["state"].take())
        };
        assert_eq!(state().await?, "with_agent");
        let price = || async {
            TestResult::Ok(town.leads(&town.broker, town.office).await?[0]["proposals"][0]["price_krw"].take())
        };
        assert_eq!(price().await?, 800_000_000);
        let proposal = town.staff(request_id).await?["proposals"][0].take();
        assert_eq!(
            (&proposal["listing_id"], &proposal["organization_id"], &proposal["office_name"], &proposal["sent"], &proposal["card"]["handled_by"]),
            (&json!(listing_id), &json!(town.office), &json!("합성 중개사무소"), &json!(false), &json!("co_broker"))
        );

        // The agent sends it as any other: its buyer opens it, would see it, and the office hears that much.
        let send = format!("{STAFF}/{request_id}/sends");
        let write = (Method::POST, send.as_str(), None, Some(Uuid::now_v7()));
        let after = written(rig, &town.agent, write, &json!({ "listing_id": listing_id })).await?;
        assert_eq!((after.0, &after.1["proposals"][0]["sent"]), (200, &json!(true)), "{}", after.1);
        assert_eq!(state().await?, "sent");
        assert_eq!((town.heard(&town.broker, "deal_proposal_sent").await?, town.heard(&town.other, "deal_proposal_sent").await?), (1, 0));
        let answers = format!("{MINE}/{request_id}/answers");
        let visit = json!({ "listing_id": listing_id, "answer": "visit" });
        assert_eq!(rig.post(&town.buyer, &answers, visit).await?.0, 200);

        // Nothing the office reads says whose the request is, by a name, a word of theirs or a number.
        let (_, news) = rig.get(&town.broker, "/v1/me/notifications").await?;
        let leads = town.leads(&town.broker, town.office).await?;
        let read = format!("{news}{leads}");
        for secret in [request_id.to_string(), town.buyer_id.to_string(), NAME.to_owned(), WORDS.to_owned()] {
            assert!(!read.contains(&secret), "{secret} in {read}");
        }
        let fields: Vec<&String> = leads[0].as_object().into_iter().flatten().map(|(name, _)| name).collect();
        assert_eq!(fields, ["conditions", "ended", "lead_id", "new", "proposals", "purpose", "told_at"]);

        // While its buyer does not say they still look, the offices have no such request; once they do it is back.
        let rests = "UPDATE member.deal_request SET asked_at = now(), lapses_on = listing.today() - 1 WHERE request_id = $1";
        sqlx::query(rests).bind(request_id).execute(store).await?;
        assert_eq!(town.leads(&town.broker, town.office).await?, json!([]));
        let open = "SELECT open FROM member.office_lead WHERE lead_id = $1";
        assert!(!sqlx::query_scalar::<_, bool>(open).bind(lead_id).fetch_one(store).await?);
        assert_eq!(rig.post(&town.buyer, &format!("{MINE}/{request_id}/still-looking"), json!({})).await?.0, 200);
        assert_eq!(town.leads(&town.broker, town.office).await?.as_array().map(Vec::len), Some(1));

        // The office shares it no more: it closes to the buyer from the next read on.
        sqlx::query("UPDATE listing.listing SET co_brokerage = false WHERE listing_id = $1").bind(listing_id).execute(store).await?;
        let (_, mine) = rig.get(&town.buyer, &format!("{MINE}/{request_id}")).await?;
        assert_eq!(mine["listings"][0]["card"]["handled_by"], Value::Null);
        assert_eq!(town.staff(request_id).await?["proposals"][0]["card"], Value::Null);
        // It is another office's now, and so is its price.
        let to_another = "UPDATE listing.listing SET organization_id = $2 WHERE listing_id = $1";
        sqlx::query(to_another).bind(listing_id).bind(town.elsewhere).execute(store).await?;
        assert_eq!(price().await?, Value::Null);

        // The request over, the lead says so to the office that proposed, and is gone for the other.
        // Its consent taken back it is gone for both, and once erased so is what was proposed.
        assert_eq!(rig.post(&town.buyer, &format!("{MINE}/{request_id}/end"), json!({})).await?.0, 200);
        let over = town.leads(&town.broker, town.office).await?;
        assert_eq!((&over[0]["ended"], &over[0]["proposals"][0]["state"]), (&json!(true), &json!("ended")));
        assert_eq!(town.leads(&town.other, town.elsewhere).await?, json!([]));
        assert_eq!(rig.get(&town.other, "/v1/me/notifications/unread").await?.1["deal_leads"], 0);
        let back = json!({ "terms_id": "third-party-now", "given": false });
        assert_eq!(rig.post(&town.buyer, "/v1/me/consents", back).await?.0, 201);
        assert_eq!(town.leads(&town.broker, town.office).await?, json!([]));
        sqlx::query("DELETE FROM member.deal_request WHERE member_id = $1").bind(town.buyer_id).execute(store).await?;
        let left: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM listing.proposal) + (SELECT count(*) FROM member.deal_lead)")
            .fetch_one(store)
            .await?;
        assert_eq!((left, town.heard(&town.broker, "deal_lead_new").await?), (0, 0));
        assert!(rows::told_in_other_words(store).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn offices_are_told_only_of_a_buyer_whose_request_goes_on() -> TestResult {
    run_in_production_database("office_untold", |admin| async move {
        let town = Town::new(admin).await?;
        let store = &town.rig.admin;
        let request_id = town.asks(&json!([])).await?;
        // Anywhere at all is every office's.
        assert_eq!(town.tells(request_id).await?.1["offices_told"], 2);
        let new = json!({ "purpose": "plain", "conditions": { "site": { "place_ids": ["place-1"],
            "address": "예시도 예시시 예시동 2", "category": "factory", "price_krw": null } },
            "note": null, "notice_version": 1, "listing_id": null });
        let write = (Method::POST, MINE, None, Some(Uuid::now_v7()));
        let (_, sells) = written(&town.rig, &town.buyer, write, &new).await?;
        let sells: DealRequestId = serde_json::from_value(sells["request"]["request_id"].clone())?;
        assert_eq!(code(&town.tells(sells).await?), (422, "values_invalid"));

        let stands = "UPDATE member.deal_request SET status = $2, assigned_to = 'agent-1', settle_on = CASE WHEN $2 = 'settling' THEN now()::date END WHERE request_id = $1";
        for (status, why) in [("settling", Some((409, "wrong_stage"))), ("working", None)] {
            sqlx::query(stands).bind(request_id).bind(status).execute(store).await?;
            let told = town.tells(request_id).await?;
            assert_eq!(why.unwrap_or((200, "")), code(&told), "{status}");
        }
        // The terms name more than they agreed to: until they agree again the offices neither hear nor see it.
        let mut terms = rows::third_party("third-party-next", "2001-01-02");
        terms["recipients"][0]["items"] = json!(["이름", "더 넘기는 것"]);
        rows::publish(store, &json!([terms])).await?;
        assert_eq!(code(&town.tells(request_id).await?), (403, "consent_required"));
        assert_eq!(town.leads(&town.broker, town.office).await?, json!([]));
        Ok(())
    })
    .await
}
