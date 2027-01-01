//! A member's request for help buying, on the migrated store as production's own logins: what it asks before it is taken,
//! what the agents see and do, which listings may be sent and to whom they open, and what ends it.

mod shared;

use std::{sync::Arc, time::Duration};

use axum::http::Method;
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::{
    deal::{
        store::tell_to_agree_again,
        tally::{tally, Tally},
        validity::{self, Validity},
    },
    live::follow_the_store,
    membership::Role,
    organization::Kind,
    papers::Area,
};
use foundation_shared_kernel::{
    ClaimId, ConversationId, ConversationPhotoId, ConversationReportId, DealRequestId, ListingId,
    MemberId, OrganizationId, TermsDraftId,
};
use serde_json::{json, Value};
use shared::{
    rows::{self, out},
    service::{ask, code, marked, member, send, unverified, verified, written, Rig, Screen},
    MemoryLedger, TwoMails,
};
use sqlx::PgPool;
use uuid::Uuid;

const MINE: &str = "/v1/me/deal-requests";
const STAFF: &str = "/v1/staff/deal-requests";
const NAME: &str = "합성 의뢰인";
/// The number of the brokerage's office.
const OFFICE: &str = "99999-2099-00001";

/// The service with its brokerage open, its fee and its terms published, and a verified member who agreed to them.
struct Deals {
    rig: Rig,
    brokerage: OrganizationId,
    member_id: MemberId,
    /// The member's token, two agents' and the administrator's.
    theirs: String,
    agent: String,
    colleague: String,
    admin: String,
}

impl Deals {
    async fn new(store: PgPool) -> TestResult<Self> {
        let rig = Rig::new(store, |state| {
            state.ledger = Arc::new(MemoryLedger::default());
            state.mailbox = Some(Arc::new(TwoMails));
        })
        .await?;
        let load = rows::load(&rig.admin).await?;
        rows::roster_office(&rig.admin, load, OFFICE, "영업중").await?;
        let brokerage = rows::organization(&rig.admin, Kind::Brokerage, OFFICE).await?;
        let broker = member(&rig.admin, "sub-broker", "합성 중개사").await?;
        rows::place(
            &rig.admin,
            brokerage,
            broker,
            Role::Representative,
            "roster",
        )
        .await?;
        rows::fee(&rig.admin, 1, (brokerage, "recipient-a")).await?;
        rows::publish(
            &rig.admin,
            &json!([rows::third_party("third-party-now", "2001-01-01")]),
        )
        .await?;
        let member_id = member(&rig.admin, "sub-buyer", NAME).await?;
        verified(&rig.admin, member_id, None).await?;
        let deals = Self {
            brokerage,
            member_id,
            theirs: rig.member("sub-buyer")?,
            agent: rig.staff_as("agent-1", "DealAgent")?,
            colleague: rig.staff_as("agent-2", "DealAgent")?,
            admin: rig.staff_as("admin-1", "Admin")?,
            rig,
        };
        deals.consent(true).await?;
        Ok(deals)
    }

    async fn consent(&self, given: bool) -> TestResult {
        let said = json!({ "terms_id": "third-party-now", "given": given });
        let (status, body) = self.rig.post(&self.theirs, "/v1/me/consents", said).await?;
        assert_eq!(status, 201, "{body}");
        Ok(())
    }

    /// New third-party terms in force since `from`, with `change` made to their brokerage's line.
    async fn publish(&self, terms_id: &str, from: &str, change: &Value) -> TestResult {
        let mut terms = rows::third_party(terms_id, from);
        for (field, value) in change.as_object().ok_or("no change")? {
            terms["recipients"][0][field] = value.clone();
        }
        rows::publish(&self.rig.admin, &json!([terms])).await
    }

    /// How many requests a draft with `change` made to the brokerage's line says it would stop.
    async fn would_stop(&self, at: usize, change: &Value) -> TestResult<i64> {
        let mut terms = rows::third_party(&format!("third-party-draft-{at}"), "2999-01-01");
        for (field, value) in change.as_object().ok_or("no change")? {
            terms["recipients"][0][field] = value.clone();
        }
        let (status, draft) = self.rig.post(&self.admin, "/v1/staff/terms", terms).await?;
        assert_eq!(status, 201, "{draft}");
        let (_, drafts) = self.rig.get(&self.admin, "/v1/staff/terms").await?;
        let listed = drafts
            .as_array()
            .and_then(|drafts| drafts.iter().find(|d| d["draft_id"] == draft["draft_id"]))
            .ok_or("the draft is not listed")?;
        Ok(listed["deal_requests"].as_i64().ok_or("no number")?)
    }

    async fn agrees_to(&self, terms_id: &str) -> TestResult {
        let said = json!({ "terms_id": terms_id, "given": true });
        let (status, body) = self.rig.post(&self.theirs, "/v1/me/consents", said).await?;
        assert_eq!(status, 201, "{body}");
        Ok(())
    }

    /// The agent looks at the contact of who asked.
    async fn contact(&self, request_id: DealRequestId) -> TestResult<(u16, Value)> {
        let path = format!("{STAFF}/{request_id}/contact");
        self.rig.post(&self.agent, &path, json!({})).await
    }

    /// The member's new request: its id.
    async fn ask(&self) -> TestResult<DealRequestId> {
        let (status, made) = asks(&self.rig, &self.theirs, Uuid::now_v7()).await?;
        assert_eq!(status, 201, "{made}");
        Ok(made["request"]["request_id"]
            .as_str()
            .ok_or("no id")?
            .parse()?)
    }

    async fn mine(&self, request_id: DealRequestId) -> TestResult<Value> {
        let (status, body) = self
            .rig
            .get(&self.theirs, &format!("{MINE}/{request_id}"))
            .await?;
        assert_eq!(status, 200, "{body}");
        Ok(body)
    }

    async fn staff(&self, request_id: DealRequestId) -> TestResult<Value> {
        let (status, body) = self
            .rig
            .get(&self.agent, &format!("{STAFF}/{request_id}"))
            .await?;
        assert_eq!(status, 200, "{body}");
        Ok(body)
    }

    /// `who` does `what` from the newest version of the request.
    async fn step(
        &self,
        who: &str,
        request_id: DealRequestId,
        what: Value,
    ) -> TestResult<(u16, Value)> {
        let version = self.staff(request_id).await?["version"].clone();
        let new = json!({ "what": what, "memo": null });
        self.step_from(
            who,
            request_id,
            (&version.to_string(), Uuid::now_v7()),
            &new,
        )
        .await
    }

    async fn step_from(
        &self,
        who: &str,
        request_id: DealRequestId,
        (version, key): (&str, Uuid),
        new: &Value,
    ) -> TestResult<(u16, Value)> {
        let path = format!("{STAFF}/{request_id}/steps");
        let write = (Method::POST, path.as_str(), Some(version), Some(key));
        written(&self.rig, who, write, new).await
    }

    async fn send(
        &self,
        request_id: DealRequestId,
        listing_id: ListingId,
    ) -> TestResult<(u16, Value)> {
        let path = format!("{STAFF}/{request_id}/sends");
        let write = (Method::POST, path.as_str(), None, Some(Uuid::now_v7()));
        let listing = json!({ "listing_id": listing_id });
        written(&self.rig, &self.agent, write, &listing).await
    }

    async fn answer(
        &self,
        request_id: DealRequestId,
        listing_id: ListingId,
        answer: &str,
    ) -> TestResult<(u16, Value)> {
        let said = json!({ "listing_id": listing_id, "answer": answer });
        self.rig
            .post(&self.theirs, &format!("{MINE}/{request_id}/answers"), said)
            .await
    }

    /// The daily run asks a month after its member last did something for `request_id`, by `validity`: how many were asked.
    async fn asked_after_a_month(
        &self,
        request_id: DealRequestId,
        validity: &Validity,
    ) -> TestResult<u64> {
        sqlx::query(
            "UPDATE member.deal_request SET confirmed_on = confirmed_on - 30 WHERE request_id = $1",
        )
        .bind(request_id)
        .execute(&self.rig.admin)
        .await?;
        Ok(validity::ask(&self.rig.state.pool, validity).await?)
    }

    /// The last day `request_id` is worked on unanswered was yesterday.
    async fn unanswered(&self, request_id: DealRequestId) -> TestResult {
        let rests = sqlx::query("UPDATE member.deal_request SET lapses_on = listing.today() - 1 WHERE request_id = $1 AND asked_at IS NOT NULL")
            .bind(request_id)
            .execute(&self.rig.admin)
            .await?;
        assert_eq!(rests.rows_affected(), 1);
        Ok(())
    }

    /// Whether the listing service would open `listing_id` to the member past its own rule.
    async fn opens(&self, listing_id: ListingId) -> TestResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.shown_listing WHERE member_id = $1 AND listing_id = $2)",
        )
        .bind(self.member_id)
        .bind(listing_id)
        .fetch_one(&self.rig.admin)
        .await?)
    }

    /// The kinds the member `sub` was told, the first first.
    async fn told(&self, sub: &str) -> TestResult<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT n.kind FROM member.notification n JOIN member.member m USING (member_id) \
             WHERE m.zitadel_sub = $1 ORDER BY n.recorded_at, n.kind",
        )
        .bind(sub)
        .fetch_all(&self.rig.admin)
        .await?)
    }
}

/// `who` asks for what is [`wanted`], with `key`.
async fn asks(rig: &Rig, who: &str, key: Uuid) -> TestResult<(u16, Value)> {
    written(rig, who, (Method::POST, MINE, None, Some(key)), &wanted()).await
}

/// A factory of at most a billion won in the synthetic district.
fn wanted() -> Value {
    json!({
        "purpose": "own_use",
        "conditions": { "regions": ["99999"], "categories": ["factory"], "price_max_krw": 1_000_000_000 },
        "note": "합성 부탁",
        "notice_version": 1,
    })
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One request from its asking to its listing, in the order it happens.
#[allow(clippy::too_many_lines)]
async fn a_listing_kept_from_the_public_is_sent_to_who_asked_and_opens_to_them_alone() -> TestResult
{
    run_in_production_database("deal_sent", |admin| async move {
        let deals = Deals::new(admin).await?;
        let store = &deals.rig.admin;
        let theirs = (deals.brokerage, "brokerage");
        let hidden = out(store, theirs, "private", ("factory", 900_000_000)).await?;
        let dear = out(store, theirs, "public", ("factory", 1_100_000_000)).await?;
        let direct = (
            rows::business(store, "9999900001", "sub-owner").await?,
            "business",
        );
        let owners = out(store, direct, "public", ("factory", 800_000_000)).await?;
        let secret = out(store, direct, "private", ("factory", 800_000_000)).await?;

        let request_id = deals.ask().await?;
        assert_eq!(deals.told("sub-buyer").await?, ["deal_request_received"]);
        assert_eq!(deals.told("sub-broker").await?, ["deal_request_new"]);

        // The list names nobody; the request says what was asked, and still nobody.
        let (status, listed) = deals.rig.get(&deals.agent, STAFF).await?;
        assert_eq!(
            (status, listed["items"].as_array().map(Vec::len)),
            (200, Some(1))
        );
        assert_eq!(listed["items"][0]["status"], "received");
        let seen = deals.staff(request_id).await?;
        assert_eq!(seen["note"], "합성 부탁");
        assert!(!format!("{listed}{seen}").contains(NAME));

        // Their name and phone, each look on record without them.
        let contact = format!("{STAFF}/{request_id}/contact");
        let (status, opened) = deals.rig.post(&deals.admin, &contact, json!({})).await?;
        assert_eq!(
            (status, &opened["name"], &opened["phone"]),
            (200, &json!(NAME), &json!("010-0000-0000"))
        );
        let looks: Vec<String> = sqlx::query_scalar(
            "SELECT row_to_json(e)::text FROM audit.event e WHERE after->>'route' LIKE 'POST %/contact'",
        )
        .fetch_all(store)
        .await?;
        assert_eq!(looks.len(), 1);
        assert!(
            looks[0].contains(&request_id.to_string())
                && looks[0].contains(r#""actor_subject":"admin-1""#)
        );
        assert!(!looks[0].contains(NAME) && !looks[0].contains("010-0000-0000"));

        // What fits what was asked, then what is in the region.
        let candidates = |fits: &'static str| {
            let deals = &deals;
            async move {
                let path = format!("{STAFF}/{request_id}/listings?match={fits}");
                let (status, page) = deals.rig.get(&deals.agent, &path).await?;
                assert_eq!(status, 200, "{page}");
                let items = page["items"].as_array().cloned().unwrap_or_default();
                let mut ids = Vec::new();
                for item in &items {
                    ids.push(
                        item["listing_id"]
                            .as_str()
                            .ok_or("no id")?
                            .parse::<ListingId>()?,
                    );
                }
                TestResult::Ok(ids)
            }
        };
        assert_eq!(candidates("all").await?, [owners, hidden]);
        assert_eq!(candidates("region").await?, [owners, dear, hidden]);
        assert_eq!(candidates("region&handled_by=direct").await?, [owners]);

        let (status, taken) = deals
            .step(&deals.agent, request_id, json!({ "kind": "assigned" }))
            .await?;
        assert_eq!(
            (status, &taken["status"], &taken["assigned_to"]),
            (200, &json!("working"), &json!("agent-1"))
        );
        assert!(!deals.opens(hidden).await?);
        for _ in 0..2 {
            assert_eq!(
                deals.send(request_id, hidden).await?.0,
                200,
                "sent once, however often"
            );
        }
        assert_eq!(deals.send(request_id, owners).await?.0, 200);
        assert_eq!(
            code(&deals.send(request_id, secret).await?),
            (409, "not_offered")
        );
        assert!(deals.opens(hidden).await?);
        assert_eq!(
            deals
                .told("sub-buyer")
                .await?
                .iter()
                .filter(|kind| *kind == "deal_listing_sent")
                .count(),
            1,
            "two sent before they looked are one piece of news"
        );

        let mine = deals.mine(request_id).await?;
        assert_eq!(mine["request"]["new_listings"], 2);
        let card = &mine["listings"][1]["card"];
        assert_eq!(
            (&card["not_public"], &card["photo"]),
            (&json!(true), &Value::Null)
        );
        assert_eq!(card["price_krw"], 900_000_000);
        assert_eq!(
            deals
                .rig
                .post(
                    &deals.theirs,
                    &format!("{MINE}/{request_id}/seen"),
                    json!({})
                )
                .await?
                .0,
            204
        );
        assert_eq!(deals.mine(request_id).await?["request"]["new_listings"], 0);
        assert_eq!(deals.answer(request_id, hidden, "visit").await?.0, 200);
        assert_eq!(
            deals.answer(request_id, owners, "visit").await?.0,
            422,
            "no agent shows an owner's own"
        );
        assert_eq!(deals.answer(request_id, owners, "no").await?.0, 200);
        assert_eq!(
            code(&deals.answer(request_id, dear, "no").await?),
            (409, "not_offered")
        );
        assert_eq!(
            deals.staff(request_id).await?["listings"][1]["answer"],
            "visit"
        );

        // Taken back, it closes; and so it does with the request.
        let unsent = json!({ "kind": "unsent", "listing_id": hidden });
        assert_eq!(deals.step(&deals.agent, request_id, unsent).await?.0, 200);
        assert!(!deals.opens(hidden).await?);
        assert_eq!(
            deals.mine(request_id).await?["listings"][1]["card"],
            Value::Null
        );
        assert_eq!(deals.send(request_id, hidden).await?.0, 200);
        assert!(deals.opens(hidden).await?);
        let (status, ended) = deals
            .rig
            .post(
                &deals.theirs,
                &format!("{MINE}/{request_id}/end"),
                json!({}),
            )
            .await?;
        assert_eq!(
            (status, &ended["request"]["end_reason"]),
            (200, &json!("withdrawn"))
        );
        assert!(!deals.opens(hidden).await?);
        assert_eq!(
            code(&deals.send(request_id, owners).await?),
            (409, "request_ended")
        );
        assert_eq!(
            code(&deals.rig.post(&deals.agent, &contact, json!({})).await?),
            (409, "request_ended")
        );
        assert!(rows::told_in_other_words(store).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_request_is_taken_from_who_can_be_called_and_agreed_on_the_fee_they_read() -> TestResult {
    run_in_production_database("deal_asked", |admin| async move {
        // Nothing is set yet: neither the fee nor, with it, the terms.
        let bare = Rig::new(admin.clone(), |_| ()).await?;
        member(&admin, "sub-early", "합성 이른이").await?;
        unverified(&admin, "sub-unproven", "합성 옛 회원").await?;
        let early_token = bare.member("sub-early")?;
        let unready = asks(&bare, &early_token, Uuid::now_v7()).await?;
        assert_eq!(code(&unready), (409, "deals_unready"));
        let closed = json!({ "notice": null });
        assert_eq!(bare.get("", "/v1/deal-notice").await?, (200, closed));

        let deals = Deals::new(admin).await?;
        let rig = &deals.rig;
        // Each rig takes only its own issuer's tokens.
        let early_token = rig.member("sub-early")?;
        let (status, now) = rig.get("", "/v1/deal-notice").await?;
        let notice = &now["notice"];
        assert_eq!(
            (status, &notice["version"], &notice["fee_percent"]),
            (200, &json!(1), &json!(0.5))
        );
        assert_eq!(notice["brokerage"]["registration_number"], OFFICE);
        let words = &notice["words"];
        assert_eq!(words["buy"]["fee"], "거래가 되면 매매가의 0.5%를 내요");
        assert_eq!(words["entrust_fee"], "사는 분만 매매가의 0.5%");
        assert!(!words.to_string().contains("{fee}"), "{words}");
        assert!(words["offices_told"].is_null(), "said of a request alone");

        let unproven = rig.member("sub-unproven")?;
        assert_eq!(
            code(&asks(rig, &unproven, Uuid::now_v7()).await?),
            (403, "not_verified")
        );
        assert_eq!(
            code(&asks(rig, &early_token, Uuid::now_v7()).await?),
            (403, "consent_required")
        );

        // The same key again is the same request.
        let once = Uuid::now_v7();
        let (first, made) = asks(rig, &deals.theirs, once).await?;
        let (again, same) = asks(rig, &deals.theirs, once).await?;
        assert_eq!((first, again), (201, 201));
        assert_eq!(made["request"], same["request"]);
        let path = format!(
            "{MINE}/{}",
            made["request"]["request_id"].as_str().ok_or("no id")?
        );
        assert_eq!(
            rig.get(&early_token, &path).await?.0,
            404,
            "another's is none"
        );

        // A change names the version it is of.
        let change = json!({ "purpose": "undecided", "conditions": {}, "note": null });
        let put = |version: Option<&'static str>| {
            written(
                rig,
                &deals.theirs,
                (Method::PUT, path.as_str(), version, None),
                &change,
            )
        };
        assert_eq!(code(&put(None).await?), (428, "version_unnamed"));
        assert_eq!(code(&put(Some("9")).await?), (412, "version_changed"));
        let (status, changed) = put(Some("1")).await?;
        assert_eq!(
            (status, &changed["request"]["purpose"], &changed["note"]),
            (200, &json!("undecided"), &Value::Null)
        );

        rows::fee(&rig.admin, 2, (deals.brokerage, "recipient-a")).await?;
        assert_eq!(
            code(&asks(rig, &deals.theirs, Uuid::now_v7()).await?),
            (409, "notice_changed")
        );
        // The brokerage out of business takes none.
        let load = rows::load(&rig.admin).await?;
        sqlx::query("UPDATE member.real_estate_broker_office SET retired_by_load_id = $1")
            .bind(load)
            .execute(&rig.admin)
            .await?;
        rows::roster_office(&rig.admin, load, OFFICE, "휴업").await?;
        assert_eq!(
            rig.get("", "/v1/deal-notice").await?,
            (200, json!({ "notice": null }))
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn one_agent_has_a_members_requests_and_gives_up_after_three_days_of_calling() -> TestResult {
    run_in_production_database("deal_worked", |admin| async move {
        let deals = Deals::new(admin).await?;
        let first = deals.ask().await?;
        // Staff of another role see nothing, and the administrator reads and does not write.
        let operator = deals.rig.staff_as("operator-1", "Operator")?;
        assert_eq!(deals.rig.get(&operator, STAFF).await?.0, 403);
        assert_eq!(deals.rig.get(&deals.admin, STAFF).await?.0, 200);
        let assigned = json!({ "kind": "assigned" });
        assert_eq!(deals.step(&deals.admin, first, assigned.clone()).await?.0, 403);

        assert_eq!(deals.step(&deals.agent, first, assigned.clone()).await?.0, 200);
        let second = deals.ask().await?;
        let agent_of = |request_id| {
            let deals = &deals;
            async move { TestResult::Ok(deals.staff(request_id).await?["assigned_to"].clone()) }
        };
        assert_eq!(agent_of(second).await?, "agent-1", "the next one goes to the same agent");
        assert_eq!(deals.step(&deals.colleague, second, assigned).await?.0, 200);
        assert_eq!((agent_of(first).await?, agent_of(second).await?), (json!("agent-2"), json!("agent-2")));

        let count = |which: &'static str| {
            let deals = &deals;
            async move {
                let path = format!("{STAFF}?{which}");
                let (_, page) = deals.rig.get(&deals.agent, &path).await?;
                TestResult::Ok(page["items"].as_array().map(Vec::len))
            }
        };
        assert_eq!((count("assigned=me").await?, count("assigned=nobody").await?), (Some(0), Some(0)));
        sqlx::query("UPDATE member.deal_request SET assigned_to = NULL, status = 'received' WHERE request_id = $1")
            .bind(second)
            .execute(&deals.rig.admin)
            .await?;
        assert_eq!(count("assigned=nobody").await?, Some(1));
        assert_eq!((count("status=received").await?, count("status=ended").await?), (Some(1), Some(0)));
        assert_eq!((count("region=99999").await?, count("region=99998").await?), (Some(2), Some(0)));
        let (one, other) = (deals.staff(first).await?, deals.staff(second).await?);
        assert_ne!(one["number"], other["number"]);
        assert_eq!(one["other_requests"], json!([{ "request_id": second, "number": other["number"] }]));
        assert_eq!(deals.step(&deals.agent, first, json!({ "kind": "assigned" })).await?.0, 200);
        assert_eq!(count("assigned=me").await?, Some(2), "who takes one takes the member's others");

        // A step from an old version is refused; the same key again does nothing more.
        let memo = json!({ "what": { "kind": "memo" }, "memo": "합성 메모" });
        let key = Uuid::now_v7();
        assert_eq!(code(&deals.step_from(&deals.agent, first, ("1", key), &memo).await?), (412, "version_changed"));
        let version = deals.staff(first).await?["version"].to_string();
        let (status, kept) = deals.step_from(&deals.agent, first, (&version, key), &memo).await?;
        assert_eq!((status, &kept["steps"][0]["words"]), (200, &json!("합성 메모")));
        let (status, again) = deals.step_from(&deals.agent, first, (&version, key), &memo).await?;
        assert_eq!((status, &again["version"]), (200, &kept["version"]));

        let next = |on: &'static str| deals.step(&deals.agent, first, json!({ "kind": "next_contact", "on": on }));
        assert_eq!(next("2000-01-01").await?.0, 422);
        assert_eq!(next("2099-01-01").await?.0, 200);
        let (_, listed) = deals.rig.get(&deals.agent, &format!("{STAFF}?limit=1")).await?;
        assert_eq!(listed["items"][0]["request_id"], json!(second), "a day to come waits last");

        let unreachable = json!({ "kind": "ended", "reason": "unreachable" });
        let called = json!({ "kind": "called", "reached": false });
        for days in [3, 2, 0] {
            assert_eq!(code(&deals.step(&deals.agent, first, unreachable.clone()).await?), (409, "called_too_few"));
            assert_eq!(deals.step(&deals.agent, first, called.clone()).await?.0, 200);
            sqlx::query(
                "UPDATE member.deal_request_step SET recorded_at = now() - make_interval(days => $2) \
                 WHERE request_id = $1 AND version = (SELECT version FROM member.deal_request WHERE request_id = $1)",
            )
            .bind(first)
            .bind(days)
            .execute(&deals.rig.admin)
            .await?;
        }
        let (status, ended) = deals.step(&deals.agent, first, unreachable).await?;
        assert_eq!((status, &ended["end_reason"]), (200, &json!("unreachable")));
        assert_eq!(deals.staff(second).await?["status"], "working", "the other goes on");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_leavers_open_requests_go_back_to_no_one_as_far_as_they_had_come() -> TestResult {
    run_in_production_database("deal_released", |admin| async move {
        let deals = Deals::new(admin).await?;
        let (ended, signed, other) = (deals.ask().await?, deals.ask().await?, deals.ask().await?);
        let taken = json!({ "kind": "assigned" });
        assert_eq!(deals.step(&deals.agent, ended, taken.clone()).await?.0, 200);
        let done = json!({ "kind": "ended", "reason": "traded_elsewhere" });
        assert_eq!(deals.step(&deals.agent, ended, done).await?.0, 200);
        let theirs = (deals.brokerage, "brokerage");
        let sold = out(&deals.rig.admin, theirs, "public", ("factory", 900_000_000)).await?;
        assert_eq!(deals.send(signed, sold).await?.0, 200);
        let sale = json!({ "kind": "sale_signed", "listing_id": sold, "signed_on": "2001-01-01", "settle_on": "2099-01-01" });
        assert_eq!(deals.step(&deals.agent, signed, sale).await?.0, 200);

        let assignees = format!("{STAFF}/assignees");
        let release = "/v1/staff/deal-assignees/agent-1/release";
        assert_eq!(deals.rig.get(&deals.agent, &assignees).await?.0, 403);
        assert_eq!(deals.rig.post(&deals.agent, release, json!({})).await?.0, 403);
        let held = deals.rig.get(&deals.admin, &assignees).await?;
        assert_eq!(held, (200, json!([{ "staff_id": "agent-1", "open": 2 }])));
        // Another's is nobody's business here, and a second press finds nothing left.
        for (whose, released) in [("agent-2", 0), ("agent-1", 2), ("agent-1", 0)] {
            let path = format!("/v1/staff/deal-assignees/{whose}/release");
            let answer = deals.rig.post(&deals.admin, &path, json!({})).await?;
            assert_eq!(answer, (200, json!({ "released": released })), "{whose}");
        }
        assert_eq!(deals.rig.get(&deals.admin, &assignees).await?, (200, json!([])));

        for (request_id, status) in [(signed, "settling"), (other, "working")] {
            let left = deals.staff(request_id).await?;
            assert_eq!((&left["assigned_to"], &left["status"]), (&Value::Null, &json!(status)));
            let step = &left["steps"][0];
            assert_eq!((&step["kind"], &step["actor"]), (&json!("unassigned"), &json!("admin-1")));
            assert_eq!(step["detail"], json!({ "from": "agent-1" }));
        }
        // Who gave them back is on the audit record once, for the press that found any.
        let records: Vec<(String, String, Value)> = sqlx::query_as(
            "SELECT actor_subject, object_id, after FROM audit.event WHERE action = 'staff.deal_requests_release'",
        )
        .fetch_all(&deals.rig.admin)
        .await?;
        let [(by, whose, what)] = records.as_slice() else {
            return Err(format!("not one record: {records:?}").into());
        };
        assert_eq!((by.as_str(), whose.as_str()), ("admin-1", "agent-1"));
        assert_eq!(what["request_ids"].as_array().map(Vec::len), Some(2), "{what}");
        assert_eq!(deals.staff(ended).await?["assigned_to"], "agent-1", "what is over stays as it was");
        let (_, nobodys) = deals.rig.get(&deals.colleague, &format!("{STAFF}?assigned=nobody")).await?;
        assert_eq!(nobodys["items"].as_array().map(Vec::len), Some(2));
        let (status, next) = deals.step(&deals.colleague, signed, taken).await?;
        assert_eq!((status, &next["assigned_to"], &next["status"]), (200, &json!("agent-2"), &json!("settling")));
        assert_eq!(deals.staff(other).await?["assigned_to"], "agent-2", "who takes one takes the member's others");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_consent_taken_back_ends_every_request_and_closes_what_was_sent() -> TestResult {
    run_in_production_database("deal_consent", |admin| async move {
        let deals = Deals::new(admin).await?;
        let theirs = (deals.brokerage, "brokerage");
        let hidden = out(&deals.rig.admin, theirs, "private", ("factory", 1)).await?;
        let ended = deals.ask().await?;
        let end = format!("{MINE}/{ended}/end");
        assert_eq!(ask(&deals.rig.app, Method::POST, &end, &deals.theirs, None).await?.0, 200);
        assert_eq!(deals.staff(ended).await?["note"], "합성 부탁");
        let (first, second) = (deals.ask().await?, deals.ask().await?);
        assert_eq!(deals.send(first, hidden).await?.0, 200);
        assert!(deals.opens(hidden).await?);
        deals.consent(false).await?;
        for request_id in [first, second] {
            assert_eq!(
                deals.mine(request_id).await?["request"]["end_reason"],
                "consent_withdrawn"
            );
        }
        assert!(!deals.opens(hidden).await?);
        // What they told the agent closes with it.
        assert_eq!(deals.staff(first).await?["note"], Value::Null);
        assert_eq!(
            code(&asks(&deals.rig, &deals.theirs, Uuid::now_v7()).await?),
            (403, "consent_required")
        );
        // Suspended, they read what is theirs and ask for nothing.
        deals.consent(true).await?;
        for request_id in [first, ended] {
            assert_eq!(deals.staff(request_id).await?["note"], Value::Null, "agreeing anew opens nothing of before");
        }
        let third = deals.ask().await?;
        sqlx::query(
            "INSERT INTO member.member_suspension (member_id, version, suspended, suspended_until, rule, staff_subject, reason) \
             VALUES ($1, 1, true, now() + interval '1 day', 'false_listing', 'staff-sub', '합성 메모')",
        )
        .bind(deals.member_id)
        .execute(&deals.rig.admin)
        .await?;
        assert_eq!(deals.mine(third).await?["request"]["status"], "received");
        assert_eq!(code(&asks(&deals.rig, &deals.theirs, Uuid::now_v7()).await?), (403, "suspended"));
        assert_eq!(code(&deals.send(third, hidden).await?), (409, "member_suspended"));
        let end = format!("{MINE}/{third}/end");
        assert_eq!(ask(&deals.rig.app, Method::POST, &end, &deals.theirs, None).await?.0, 200);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_contract_names_every_step_a_request_may_have() -> TestResult {
    run_in_production_database("deal_step_kinds", |admin| async move {
        let mut kept: Vec<String> = sqlx::query_scalar(
            "SELECT (regexp_matches(pg_get_constraintdef(oid), '''([a-z_]+)''', 'g'))[1] FROM pg_constraint \
             WHERE conrelid = 'member.deal_request_step'::regclass AND conname = 'deal_request_step_kind_check'",
        )
        .fetch_all(&admin)
        .await?;
        let document = serde_json::to_value(foundation_member_api::openapi_document()?)?;
        let pattern = document["components"]["schemas"]["DealStep"]["properties"]["kind"]["pattern"]
            .as_str()
            .ok_or("the kind has no pattern")?;
        let mut told: Vec<String> = pattern
            .trim_start_matches("^(")
            .trim_end_matches(")$")
            .split('|')
            .map(str::to_owned)
            .collect();
        kept.sort();
        told.sort();
        assert_eq!(told, kept);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_daily_run_counts_how_far_the_requests_have_come_and_no_synthetic_members() -> TestResult
{
    run_in_production_database("deal_tally", |admin| async move {
        let deals = Deals::new(admin).await?;
        let counted =
            || async { TestResult::Ok(tally(&mut *deals.rig.state.pool.acquire().await?).await?) };
        assert_eq!(counted().await?, Tally::default());

        let given_up = deals.ask().await?;
        let end = format!("{MINE}/{given_up}/end");
        assert_eq!(deals.rig.post(&deals.theirs, &end, json!({})).await?.0, 200);
        let request_id = deals.ask().await?;
        let waits = Tally {
            deals_received: 1,
            deals_withdrawn: 1,
            ..Tally::default()
        };
        assert_eq!(counted().await?, waits);

        // Taken an hour and a half after it was asked, one listing sent and to be seen, and no other office to tell.
        sqlx::query("UPDATE member.deal_request SET created_at = created_at - interval '90 minutes' WHERE request_id = $1")
            .bind(request_id)
            .execute(&deals.rig.admin)
            .await?;
        let theirs = (deals.brokerage, "brokerage");
        let listing = out(&deals.rig.admin, theirs, "public", ("factory", 1)).await?;
        for what in ["assigned", "offices_told"] {
            let (status, body) = deals
                .step(&deals.agent, request_id, json!({ "kind": what }))
                .await?;
            assert_eq!(status, 200, "{body}");
        }
        assert_eq!(deals.send(request_id, listing).await?.0, 200);
        assert_eq!(deals.answer(request_id, listing, "visit").await?.0, 200);
        let worked_on = Tally {
            deals_working: 1,
            deals_withdrawn: 1,
            deals_minutes_to_an_agent: Some(90),
            deal_listings_sent: 1,
            deal_answers_visit: 1,
            deals_with_no_office: 1,
            ..Tally::default()
        };
        assert_eq!(counted().await?, worked_on);

        deals
            .asked_after_a_month(request_id, &Validity::from_contract()?)
            .await?;
        deals.unanswered(request_id).await?;
        let rests = Tally {
            deals_working: 0,
            deals_resting: 1,
            ..worked_on
        };
        assert_eq!(counted().await?, rests);

        marked(&deals.rig.admin, deals.member_id, "load").await?;
        assert_eq!(counted().await?, Tally::default());
        Ok(())
    })
    .await
}

// One story, read top to bottom: each step stands on the one before.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_buyer_is_asked_whether_they_still_look_and_a_request_rests_until_they_answer(
) -> TestResult {
    run_in_production_database("deal_still_looking", |admin| async move {
        let deals = Deals::new(admin).await?;
        let theirs = (deals.brokerage, "brokerage");
        let hidden = out(&deals.rig.admin, theirs, "private", ("factory", 1)).await?;
        let request_id = deals.ask().await?;
        assert_eq!(deals.send(request_id, hidden).await?.0, 200);
        let mut validity = Validity::from_contract()?;
        let today: chrono::NaiveDate = sqlx::query_scalar("SELECT listing.today()").fetch_one(&deals.rig.admin).await?;

        // Asked once until they answer. Before the day the count begins it never rests.
        validity.lapses_from = None;
        assert_eq!(validity::ask(&deals.rig.state.pool, &validity).await?, 0);
        assert_eq!(deals.asked_after_a_month(request_id, &validity).await?, 1);
        assert_eq!(validity::ask(&deals.rig.state.pool, &validity).await?, 0);
        assert_eq!(
            deals.told("sub-buyer").await?.iter().filter(|kind| *kind == "deal_still_looking").count(),
            1
        );
        let until = || async {
            TestResult::Ok(
                sqlx::query_scalar::<_, Option<chrono::NaiveDate>>("SELECT lapses_on FROM member.deal_request WHERE request_id = $1")
                    .bind(request_id)
                    .fetch_one(&deals.rig.admin)
                    .await?,
            )
        };
        assert_eq!(until().await?, None);
        validity.lapses_from = Some(today + chrono::Duration::days(10));
        validity::ask(&deals.rig.state.pool, &validity).await?;
        assert_eq!(until().await?, Some(today + chrono::Duration::days(55)));
        let mine = deals.mine(request_id).await?;
        assert_eq!((mine["request"]["asked_at"].is_string(), &mine["request"]["resting"]), (true, &json!(false)));

        // Unanswered it leaves the agents' list, nothing is done for it, and what was sent closes.
        deals.unanswered(request_id).await?;
        let mine = deals.mine(request_id).await?;
        assert_eq!((&mine["request"]["resting"], &mine["listings"][0]["card"]), (&json!(true), &Value::Null));
        assert!(!deals.opens(hidden).await?);
        let listed = || async { TestResult::Ok(deals.rig.get(&deals.agent, STAFF).await?.1["items"].as_array().map(Vec::len)) };
        assert_eq!(listed().await?, Some(0));
        assert_eq!(deals.staff(request_id).await?["resting"], true);
        assert_eq!(code(&deals.contact(request_id).await?), (409, "request_ended"));
        assert_eq!(code(&deals.send(request_id, hidden).await?), (409, "request_ended"));
        let assigned = json!({ "kind": "assigned" });
        assert_eq!(code(&deals.step(&deals.agent, request_id, assigned.clone()).await?), (409, "request_ended"));

        // They still look: it goes on as it was, and saying so twice is saying it once.
        let still = format!("{MINE}/{request_id}/still-looking");
        for _ in 0..2 {
            let (status, on) = deals.rig.post(&deals.theirs, &still, json!({})).await?;
            assert_eq!((status, &on["request"]["resting"], &on["request"]["asked_at"]), (200, &json!(false), &Value::Null), "{on}");
        }
        let seen = deals.staff(request_id).await?;
        assert_eq!((&seen["steps"][0]["kind"], &seen["steps"][1]["kind"]), (&json!("confirmed"), &json!("sent")));
        assert!(deals.opens(hidden).await?);
        assert_eq!(listed().await?, Some(1));
        assert_eq!(deals.contact(request_id).await?.0, 200);

        // So does writing to the agent, whose list a message from a resting one would not reach.
        assert_eq!(deals.asked_after_a_month(request_id, &validity).await?, 1);
        deals.unanswered(request_id).await?;
        let conversation = deals.mine(request_id).await?["request"]["conversation_id"].take();
        let path = format!("/v1/me/conversations/{}/messages", conversation.as_str().ok_or("no conversation")?);
        let write = (Method::POST, path.as_str(), None, Some(Uuid::now_v7()));
        assert_eq!(written(&deals.rig, &deals.theirs, write, &json!({ "text": "합성 물음" })).await?.0, 200);
        assert_eq!(listed().await?, Some(1));

        // A buyer whose sale is signed is not asked, and after it breaks off is as from that day.
        assert_eq!(deals.asked_after_a_month(request_id, &validity).await?, 1);
        deals.step(&deals.agent, request_id, assigned).await?;
        let signed = json!({ "kind": "sale_signed", "listing_id": hidden, "signed_on": "2001-01-02", "settle_on": "2999-01-02" });
        let (status, body) = deals.step(&deals.agent, request_id, signed).await?;
        assert_eq!(status, 200, "{body}");
        assert_eq!(deals.asked_after_a_month(request_id, &validity).await?, 0);
        assert_eq!(deals.step(&deals.agent, request_id, json!({ "kind": "sale_broken" })).await?.0, 200);
        assert_eq!(validity::ask(&deals.rig.state.pool, &validity).await?, 0);
        assert_eq!(deals.mine(request_id).await?["request"]["asked_at"], Value::Null);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_open_request_goes_on_under_new_terms_and_a_new_one_asks_them_first() -> TestResult {
    run_in_production_database("deal_new_terms", |admin| async move {
        let deals = Deals::new(admin).await?;
        let theirs = (deals.brokerage, "brokerage");
        let hidden = out(&deals.rig.admin, theirs, "private", ("factory", 1)).await?;
        let request_id = deals.ask().await?;
        // Its text alone is new.
        deals
            .publish("third-party-next", "2001-01-02", &json!({}))
            .await?;
        assert_eq!(deals.contact(request_id).await?.0, 200);
        assert_eq!(deals.staff(request_id).await?["note"], "합성 부탁");
        assert_eq!(deals.send(request_id, hidden).await?.0, 200);
        assert_eq!(
            deals.mine(request_id).await?["request"]["must_agree_again"],
            Value::Null
        );
        let anew = asks(&deals.rig, &deals.theirs, Uuid::now_v7()).await?;
        assert_eq!(code(&anew), (403, "consent_required"));

        // A write answers with the same words a read does, so it leaves the same record; `step` reads and writes.
        let (status, done) = deals
            .step(&deals.agent, request_id, json!({ "kind": "assigned" }))
            .await?;
        assert_eq!(status, 200);
        let by = |step: usize| &done["steps"][step]["actor"];
        assert_eq!((by(0), by(2)), (&json!("agent-1"), &json!("member")));
        let looks: Vec<String> = sqlx::query_scalar(
            "SELECT split_part(after->>'route', '}', 2) FROM audit.event \
             WHERE action = 'staff.read' AND object_type = 'request' AND object_id = $1 ORDER BY event_id",
        )
        .bind(request_id.to_string())
        .fetch_all(&deals.rig.admin)
        .await?;
        assert_eq!(looks, ["/contact", "", "/sends", "", "/steps"]);

        // Taking back the version they asked under ends it and closes what they said, though they agreed to the next.
        deals.agrees_to("third-party-next").await?;
        deals.consent(false).await?;
        assert_eq!(
            code(&deals.contact(request_id).await?),
            (409, "request_ended")
        );
        assert_eq!(deals.staff(request_id).await?["note"], Value::Null);
        assert!(!deals.opens(hidden).await?);
        // The terms in force they still agree to, so they may ask again.
        assert_eq!(
            asks(&deals.rig, &deals.theirs, Uuid::now_v7()).await?.0,
            201
        );
        Ok(())
    })
    .await
}

/// What a member agreed to each time reads as it did then, whatever the words are now.
fn agreed_as_read(mine: &Value) {
    let read: Vec<_> = (0..3)
        .map(|at| {
            let agreed = &mine["agreements"][at];
            let words = &agreed["terms"]["line"];
            (&agreed["notice_version"], &agreed["terms_id"], words)
        })
        .collect();
    let first = "의뢰는 무료예요. 거래가 되면 매매가의 0.5%를 내요.";
    assert_eq!(
        read,
        [
            (
                &json!(2),
                &json!("third-party-next"),
                &json!("다른 글 0.5%")
            ),
            (&json!(1), &json!("third-party-now"), &json!(first)),
            (&Value::Null, &Value::Null, &Value::Null),
        ]
    );
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn another_brokerage_has_a_request_only_once_its_member_agrees_again() -> TestResult {
    run_in_production_database("deal_other_brokerage", |admin| async move {
        let deals = Deals::new(admin).await?;
        let store = &deals.rig.admin;
        let request_id = deals.ask().await?;
        let load = rows::load(store).await?;
        rows::roster_office(store, load, "99999-2099-00002", "영업중").await?;
        let other = rows::organization(store, Kind::Brokerage, "99999-2099-00002").await?;
        let broker = member(store, "sub-next-broker", "합성 다음 중개사").await?;
        rows::place(store, other, broker, Role::Representative, "roster").await?;
        let hidden = out(store, (other, "brokerage"), "private", ("factory", 1)).await?;
        // While the terms in force do not list it, no one agrees to them for it.
        rows::fee(store, 2, (other, "recipient-b")).await?;
        sqlx::query("UPDATE member.deal_notice SET words = jsonb_set(words, '{buy,line}', '\"다른 글 {fee}%\"') WHERE version = 2")
            .execute(store)
            .await?;
        assert_eq!(
            deals.rig.get("", "/v1/deal-notice").await?,
            (200, json!({ "notice": null }))
        );
        assert_eq!(
            code(&asks(&deals.rig, &deals.theirs, Uuid::now_v7()).await?),
            (409, "deals_unready")
        );
        let next = json!({ "recipient_id": "recipient-b" });
        deals
            .publish("third-party-next", "2001-01-02", &next)
            .await?;

        // Nobody reads who asked or what they said, nothing is sent, and the member is told, once.
        assert_eq!(tell_to_agree_again(store).await?, 1);
        assert_eq!(tell_to_agree_again(store).await?, 0);
        assert_eq!(
            deals.told("sub-buyer").await?,
            ["deal_request_received", "deal_must_agree_again"]
        );
        let seen = deals.staff(request_id).await?;
        assert_eq!(
            (
                &seen["must_agree_again"],
                &seen["note"],
                &seen["steps"][0]["words"]
            ),
            (&json!("brokerage_changed"), &Value::Null, &Value::Null)
        );
        let (_, listed) = deals.rig.get(&deals.agent, STAFF).await?;
        assert_eq!(listed["items"][0]["must_agree_again"], "brokerage_changed");
        assert_eq!(
            code(&deals.contact(request_id).await?),
            (403, "consent_required")
        );
        assert_eq!(
            code(&deals.send(request_id, hidden).await?),
            (403, "consent_required")
        );
        let mine = deals.mine(request_id).await?;
        assert_eq!(mine["request"]["must_agree_again"], "brokerage_changed");

        // They read the notice in force and agree to the terms in force; then it goes on.
        let agree = |notice_version: i32| {
            let path = format!("{MINE}/{request_id}/agreement");
            let deals = &deals;
            async move {
                let read = json!({ "notice_version": notice_version });
                deals.rig.post(&deals.theirs, &path, read).await
            }
        };
        assert_eq!(code(&agree(2).await?), (403, "consent_required"));
        deals.agrees_to("third-party-next").await?;
        assert_eq!(
            code(&deals.contact(request_id).await?),
            (403, "consent_required"),
            "of this request they said nothing yet"
        );
        assert_eq!(code(&agree(1).await?), (409, "notice_changed"));
        for _ in 0..2 {
            let (status, agreed) = agree(2).await?;
            assert_eq!(
                (status, &agreed["request"]["must_agree_again"]),
                (200, &Value::Null),
                "once, however often"
            );
        }
        agreed_as_read(&deals.mine(request_id).await?);
        assert_eq!(deals.told("sub-next-broker").await?, ["deal_request_new"]);
        assert_eq!(deals.contact(request_id).await?.0, 200);
        assert_eq!(deals.send(request_id, hidden).await?.0, 200);
        let seen = deals.staff(request_id).await?;
        assert_eq!(seen["note"], "합성 부탁");
        let kinds: Vec<_> = (0..3)
            .map(|step| seen["steps"][step]["kind"].as_str())
            .collect();
        assert_eq!(kinds, [Some("sent"), Some("agreed"), Some("asked")]);
        assert!(rows::told_in_other_words(store).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn terms_that_give_the_brokerage_no_more_than_was_agreed_stop_nothing() -> TestResult {
    run_in_production_database("deal_terms_line", |admin| async move {
        let deals = Deals::new(admin).await?;
        let store = &deals.rig.admin;
        let request_id = deals.ask().await?;
        // Each beside what the member agreed to: a name, a contact, for no purpose or period said.
        let changes = [
            (json!({ "items": ["이름"] }), true),
            (json!({ "items": ["이름", "연락처", "이메일"] }), false),
            (json!({ "items": ["연락처", "이름"] }), true),
            (json!({ "name": "합성 다른 이름" }), false),
            (json!({ "purpose": "합성 다른 목적" }), false),
            (json!({ "retention": "합성 다른 기간" }), false),
        ];
        for (at, (change, goes_on)) in changes.iter().enumerate() {
            let from = format!("2001-01-{:02}", at + 2);
            if deals.mine(request_id).await?["request"]["must_agree_again"].is_null() {
                assert_eq!(
                    deals.would_stop(at, change).await?,
                    i64::from(!goes_on),
                    "{change}"
                );
            }
            deals
                .publish(&format!("third-party-{at}"), &from, change)
                .await?;
            let again = deals.mine(request_id).await?["request"]["must_agree_again"].clone();
            let contact = deals.contact(request_id).await?.0;
            if *goes_on {
                assert_eq!((again, contact), (Value::Null, 200), "{change}");
            } else {
                assert_eq!((again, contact), (json!("terms_changed"), 403), "{change}");
            }
        }
        // Another recipient beside it is not its business.
        let mut terms = rows::third_party("third-party-beside", "2001-02-01");
        let beside = json!({ "recipient_id": "recipient-c", "name": "합성 다른 곳", "purpose": "", "items": ["주소"], "retention": "" });
        terms["recipients"] = json!([beside, terms["recipients"][0]]);
        rows::publish(store, &json!([terms])).await?;
        assert_eq!(deals.contact(request_id).await?.0, 200);
        assert_eq!(tell_to_agree_again(store).await?, 0);

        // Told of what stopped it, they agree to the terms and it goes on.
        let more = json!({ "items": ["이름", "연락처", "이메일"] });
        deals
            .publish("third-party-more", "2001-02-02", &more)
            .await?;
        assert_eq!(tell_to_agree_again(store).await?, 1);
        deals.agrees_to("third-party-more").await?;
        assert_eq!(deals.contact(request_id).await?.0, 200);
        assert!(rows::told_in_other_words(store).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_who_leaves_is_no_ones_to_call_from_the_next_request_on() -> TestResult {
    run_in_production_database("deal_left", |admin| async move {
        let deals = Deals::new(admin).await?;
        let request_id = deals.ask().await?;
        assert_eq!(deals.contact(request_id).await?.0, 200);
        let left = ask(
            &deals.rig.app,
            Method::DELETE,
            "/v1/me",
            &deals.theirs,
            None,
        )
        .await?;
        assert_eq!(left.0, 202);
        assert_eq!(code(&deals.contact(request_id).await?).0, 404);
        let path = format!("{STAFF}/{request_id}");
        assert_eq!(deals.rig.get(&deals.agent, &path).await?.0, 404);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_card_says_its_hoists_and_the_agent_what_else_is_on_the_parcel() -> TestResult {
    run_in_production_database("deal_card", |admin| async move {
        let deals = Deals::new(admin).await?;
        let store = &deals.rig.admin;
        let load = rows::load(store).await?;
        rows::roster_office(store, load, "99999-2099-00003", "영업중").await?;
        let rival = rows::organization(store, Kind::Brokerage, "99999-2099-00003").await?;
        let broker = member(store, "sub-rival", "합성 다른 중개사").await?;
        rows::place(store, rival, broker, Role::Representative, "roster").await?;
        let ours = (deals.brokerage, "brokerage");
        let direct = (rows::business(store, "9999900001", "sub-owner").await?, "business");
        let hidden = out(store, ours, "private", ("factory", 1)).await?;
        let owners = out(store, direct, "public", ("factory", 1)).await?;
        let rivals = out(store, (rival, "brokerage"), "public", ("factory", 1)).await?;
        let locked = out(
            store,
            (rival, "brokerage"),
            "verified_business",
            ("factory", 1),
        )
        .await?;
        let elsewhere = out(store, ours, "public", ("factory", 1)).await?;
        let hoist = |ton: f64| json!({ "lifting_type": "hoist", "capacity_ton": ton });
        let spaces = json!([
            { "facilities": { "hoist_cranes": [hoist(2.8), hoist(10.0)] } },
            { "facilities": { "hoist_cranes": [hoist(2.8), {}] } },
            {},
        ]);
        for (listing, place, spaces) in [
            (hidden, "place-1", spaces),
            (owners, "place-1", json!([])),
            (rivals, "place-1", json!([])),
            (locked, "place-1", json!([])),
            (elsewhere, "place-2", json!([])),
        ] {
            sqlx::query(
                "UPDATE listing.listing SET place_id = $2, now_at = ARRAY[$2::text], \
                     body = body || jsonb_build_object('spaces', $3::jsonb, \
                     'parcels', jsonb_build_array(jsonb_build_object('place_id', $2::text))) WHERE listing_id = $1",
            )
            .bind(listing)
            .bind(place)
            .bind(spaces)
            .execute(store)
            .await?;
        }

        let request_id = deals.ask().await?;
        let path = format!("{STAFF}/{request_id}/listings?match=any");
        let (_, page) = deals.rig.get(&deals.agent, &path).await?;
        let items = page["items"].as_array().ok_or("no listings")?;
        let one = |listing: ListingId| items.iter().find(|one| one["listing_id"] == json!(listing));
        assert_eq!(items.len(), 3, "{page}");
        let of = |listing: ListingId| one(listing).map(|one| one["others_on_parcel"].clone());
        assert_eq!(of(hidden), Some(json!(2)), "the owner's own and the rival's that anyone sees");
        assert_eq!(of(owners), Some(json!(2)));
        assert_eq!(of(elsewhere), Some(json!(0)));

        let hoists = json!([
            { "lifting_type": "hoist", "capacity_ton": 10.0, "count": 1 },
            { "lifting_type": "hoist", "capacity_ton": 2.8, "count": 2 },
            { "lifting_type": null, "capacity_ton": null, "count": 1 },
        ]);
        assert_eq!(one(hidden).map(|one| &one["card"]["hoists"]), Some(&hoists));
        assert_eq!(one(owners).map(|one| &one["card"]["hoists"]), Some(&json!([])));
        assert_eq!(deals.send(request_id, hidden).await?.0, 200);
        let mine = deals.mine(request_id).await?;
        assert_eq!(mine["listings"][0]["card"]["hoists"], hoists);
        assert!(!mine.to_string().contains("others_on_parcel"));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn a_member_and_the_agents_write_to_each_other_while_the_request_and_the_consent_stand(
) -> TestResult {
    run_in_production_database("deal_talk", |admin| async move {
        let deals = Deals::new(admin).await?;
        let store = &deals.rig.admin;
        let request_id = deals.ask().await?;
        let mine = deals.mine(request_id).await?;
        let id = mine["request"]["conversation_id"]
            .as_str()
            .ok_or("no conversation")?;
        assert_eq!(deals.staff(request_id).await?["conversation_id"], id);
        let staff = "/v1/staff/conversations";
        let said = format!("{staff}/{id}/messages");
        let say = |who: &str, path: &str, text: &str| {
            let (rig, who, path) = (&deals.rig, who.to_owned(), path.to_owned());
            let new = json!({ "text": text });
            async move {
                let write = (Method::POST, path.as_str(), None, Some(Uuid::now_v7()));
                written(rig, &who, write, &new).await
            }
        };
        let listed = |query: &'static str| {
            let deals = &deals;
            async move {
                deals
                    .rig
                    .get(&deals.agent, &format!("{staff}{query}"))
                    .await
            }
        };

        // One nothing is written in waits for nobody.
        assert_eq!(listed("").await?.1["items"], json!([]));
        let theirs = format!("/v1/me/conversations/{id}/messages");
        let mut agents = Screen::open(&deals.rig.app, &deals.agent, "/v1/staff/stream").await?;
        // The agents answer for the office, whose members do not see it.
        let mut office = Screen::of(&deals.rig, &deals.rig.member("sub-broker")?, "").await?;
        let (pool, bell) = (deals.rig.state.pool.clone(), deals.rig.state.live.clone());
        let rings = tokio::spawn(follow_the_store(pool, bell));
        for screen in [&mut agents, &mut office] {
            screen.hears("again", &json!({})).await?;
            screen.hears("again", &json!({})).await?;
        }
        assert_eq!(say(&deals.theirs, &theirs, "합성 물음").await?.0, 200);
        agents
            .hears("conversation", &json!({ "conversation_id": id }))
            .await?;
        let mut asker = Screen::of(&deals.rig, &deals.theirs, "").await?;
        asker.hears("again", &json!({})).await?;
        for (who, of, screen) in [
            (&deals.theirs, "/v1/me/conversations", &mut agents),
            (&deals.agent, staff, &mut asker),
        ] {
            let typing = format!("{of}/{id}/typing");
            assert_eq!(deals.rig.post(who, &typing, json!({})).await?.0, 204);
            screen.typed(id).await?;
        }
        for screen in [&mut agents, &mut asker, &mut office] {
            assert_eq!(screen.rung(Duration::from_secs(1)).await?, None);
        }
        rings.abort();
        let (_, page) = listed("?unread=true").await?;
        let one = &page["items"][0];
        assert_eq!(one["last_message"]["text"], "합성 물음", "{page}");
        assert_eq!(
            (&one["unread"], &one["request"]["request_id"]),
            (&json!(1), &json!(request_id))
        );
        assert_eq!(one["other"]["kind"], "member");
        assert!(!page.to_string().contains(NAME));
        assert_eq!(listed("?mine=true").await?.1["items"], json!([]));
        // Found by the request's number, and by no other.
        let number = one["request"]["number"].to_string();
        assert_eq!(
            deals
                .rig
                .get(&deals.agent, &format!("{staff}?q={number}"))
                .await?
                .1["items"][0]["conversation_id"],
            id
        );
        assert_eq!(listed("?q=99999").await?.1["items"], json!([]));

        // An agent reads and answers as staff, on record; the administrator reads alone, and an office's member neither.
        assert_eq!(deals.rig.get(&deals.admin, &said).await?.0, 200);
        assert_eq!(say(&deals.admin, &said, "합성").await?.0, 403);
        let broker = deals.rig.member("sub-broker")?;
        assert_eq!(
            code(&deals.rig.get(&broker, &theirs).await?),
            (404, "no_such_conversation")
        );
        let (_, told) = deals.rig.get(&broker, "/v1/me/notifications").await?;
        assert_eq!(
            told.to_string().matches("conversation_message").count(),
            1,
            "told of it all the same"
        );
        let (status, answer) = say(&deals.agent, &said, "합성 답").await?;
        assert_eq!(
            (status, &answer["number"], &answer["mine"], &answer["by_me"]),
            (200, &json!(2), &json!(true), &json!(true)),
            "{answer}"
        );
        // What an agent finds in it is on record as what they read (below).
        let (_, found) = deals
            .rig
            .get(&deals.agent, &format!("{said}/search?q=%ED%95%A9%EC%84%B1"))
            .await?;
        assert_eq!(
            found["messages"].as_array().map(Vec::len),
            Some(2),
            "{found}"
        );
        assert_eq!(
            deals
                .rig
                .get(&deals.agent, &format!("{said}/search?q=none"))
                .await?
                .0,
            200
        );
        let read = format!("{staff}/{id}/read");
        assert_eq!(
            deals
                .rig
                .post(&deals.agent, &read, json!({ "number": 1 }))
                .await?
                .0,
            204
        );
        assert_eq!(listed("?unread=true").await?.1["items"], json!([]));
        let (_, page) = deals.rig.get(&deals.theirs, &theirs).await?;
        assert_eq!(
            (&page["messages"][1]["text"], &page["other_read"]),
            (&json!("합성 답"), &json!(1))
        );
        assert_eq!(
            page["messages"][1]["author"],
            Value::Null,
            "a token with no name says the office's alone"
        );

        // What an agent writes says their name and what the roster has of it at the brokerage then: nothing when it holds
        // none so named, or people it says different things of.
        let load = rows::load(store).await?;
        let people = [
            ("합성 담당", "중개보조원"),
            ("합성동명", "공인중개사"),
            ("합성동명", "중개보조원"),
            ("합성동종", "공인중개사"),
            ("합성동종", "공인중개사"),
        ];
        for (name, division) in people {
            rows::roster_person(store, load, OFFICE, (name, division, None)).await?;
        }
        let names = [
            ("합성담당", json!("중개보조원")),
            ("합성 동명", Value::Null),
            ("합성 동종", json!("공인중개사")),
            ("합성 없음", Value::Null),
        ];
        for (name, division) in &names {
            let (status, answer) =
                say(&deals.rig.agent("agent-1", name)?, &said, "합성 답").await?;
            assert_eq!(
                (status, &answer["author"]),
                (200, &json!({ "name": name, "division": division })),
                "{answer}"
            );
        }
        assert_eq!(
            say(&deals.rig.agent("agent-1", " ")?, &said, "합성 답")
                .await?
                .1["author"],
            Value::Null
        );
        // Later the roster says another thing of them; the message what it said then.
        sqlx::query("UPDATE member.real_estate_broker_member SET retired_by_load_id = $1")
            .bind(rows::load(store).await?)
            .execute(store)
            .await?;
        let (_, page) = deals.rig.get(&deals.theirs, &theirs).await?;
        assert_eq!(
            page["messages"][2]["author"],
            json!({ "name": "합성담당", "division": "중개보조원" })
        );
        assert!(deals
            .told("sub-buyer")
            .await?
            .contains(&"conversation_message".to_owned()));
        let looks = rows::looks(store, "GET /v1/staff/conversations").await?;
        let looks: Vec<(&Value, &Value)> = looks
            .iter()
            .map(|look| (&look["seen"], &look["member_ids"]))
            .collect();
        let (none, it) = (
            (json!({}), json!([])),
            (
                json!({ "conversation_id": [id], "request_id": [request_id] }),
                json!([deals.member_id]),
            ),
        );
        assert_eq!(
            looks,
            [&none, &it, &none, &it, &none, &none].map(|(seen, whose)| (seen, whose))
        );
        let read = format!("GET {staff}/{{conversation_id}}");
        for (route, times) in [("/messages", 1), ("/messages/search", 2)] {
            let looks = rows::looks(store, &format!("{read}{route}")).await?;
            assert_eq!(looks.len(), times, "{route}");
            assert!(
                looks
                    .iter()
                    .all(|look| look["member_ids"] == json!([deals.member_id])),
                "{looks:?}"
            );
        }

        // One is read by its id as the list shows it, on record, and only of the brokerage's.
        let one = format!("{staff}/{id}");
        let (status, shown) = deals.rig.get(&deals.agent, &one).await?;
        assert_eq!(
            (status, &shown),
            (200, &listed("").await?.1["items"][0]),
            "{shown}"
        );
        let none = format!("{staff}/{}", Uuid::now_v7());
        assert_eq!(
            code(&deals.rig.get(&deals.agent, &none).await?),
            (404, "no_such_conversation")
        );
        let looks = rows::looks(store, &read).await?;
        assert_eq!(looks.len(), 1, "one that is not theirs was not shown");
        assert_eq!(
            (&looks[0]["path"], &looks[0]["member_ids"]),
            (&json!({ "conversation_id": id }), &json!([deals.member_id]))
        );

        // The one who has the request finds it as theirs.
        let taken = json!({ "kind": "assigned" });
        assert_eq!(deals.step(&deals.agent, request_id, taken).await?.0, 200);
        assert_eq!(
            listed("?mine=true").await?.1["items"][0]["conversation_id"],
            id
        );

        // What is written about a listing of the brokerage's own is the agents' too.
        let own = out(
            store,
            (deals.brokerage, "brokerage"),
            "public",
            ("factory", 1),
        )
        .await?;
        let new = json!({ "listing_id": own, "text": "합성 매물 물음" });
        let write = (
            Method::POST,
            "/v1/me/conversations",
            None,
            Some(Uuid::now_v7()),
        );
        assert_eq!(
            written(&deals.rig, &deals.theirs, write, &new).await?.0,
            200
        );
        let (_, page) = listed("?unread=true").await?;
        assert_eq!(page["items"][0]["listing"]["listing_id"], json!(own));

        // An agent sends a photo, kept under the member it is sent to; each look at it is on record.
        let photos = format!("{staff}/{id}/photos");
        let file = || shared::photo(8, 4).map(|file| ("image/jpeg", file));
        assert_eq!(
            send(&deals.rig.app, Method::POST, &photos, &deals.admin, file()?)
                .await?
                .0,
            403
        );
        let (status, photo) =
            send(&deals.rig.app, Method::POST, &photos, &deals.agent, file()?).await?;
        assert_eq!(status, 200, "{photo}");
        assert!(deals
            .rig
            .papers
            .names(Area::Said)
            .iter()
            .all(|(owner, _)| *owner == deals.member_id));
        let new = json!({ "text": "합성 사진", "photo_ids": [photo["photo_id"]] });
        let write = (Method::POST, said.as_str(), None, Some(Uuid::now_v7()));
        assert_eq!(
            written(&deals.rig, &deals.agent, write, &new).await?.1["photos"],
            json!([photo])
        );
        let photo_id = photo["photo_id"].as_str().ok_or("no photo")?;
        let seen = format!("/v1/me/conversations/{id}/photos/{photo_id}");
        assert_eq!(deals.rig.get(&deals.theirs, &seen).await?.0, 200);
        let looked_at = format!("{photos}/{photo_id}");
        for size in ["small", "large"] {
            assert_eq!(
                deals
                    .rig
                    .get(&deals.admin, &format!("{looked_at}?size={size}"))
                    .await?
                    .0,
                200
            );
        }
        let looks = rows::looks(store, &format!("{read}/photos/{{photo_id}}")).await?;
        assert_eq!(looks.len(), 2);
        for look in looks {
            assert_eq!(
                (&look["path"]["photo_id"], &look["member_ids"]),
                (&json!(photo_id), &json!([deals.member_id]))
            );
        }

        // Once the consent is taken back nobody of the brokerage reads or writes there; the member still reads.
        deals.consent(false).await?;
        assert_eq!(
            code(&deals.rig.get(&deals.agent, &said).await?),
            (403, "consent_required")
        );
        assert_eq!(
            code(&say(&deals.agent, &said, "합성").await?),
            (403, "consent_required")
        );
        assert_eq!(
            code(&deals.rig.get(&deals.agent, &looked_at).await?),
            (403, "consent_required")
        );
        let (_, page) = listed("").await?;
        assert!(!page.to_string().contains("합성 답"), "{page}");
        assert_eq!(
            code(&say(&deals.theirs, &theirs, "합성").await?),
            (409, "conversation_paused")
        );
        assert_eq!(
            deals.rig.get(&deals.theirs, &theirs).await?.1["messages"][1]["text"],
            "합성 답"
        );
        Ok(())
    })
    .await
}

/// Every read of staff the document names leaves one look, of ids alone, but for those that say why they leave none.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn every_read_of_staff_is_on_record_once() -> TestResult {
    run_in_production_database("staff_looks", |admin| async move {
        let deals = Deals::new(admin).await?;
        let (rig, store) = (&deals.rig, &deals.rig.admin);
        let request_id = deals.ask().await?;
        let talk = deals.mine(request_id).await?["request"]["conversation_id"].take();
        let talk: ConversationId = serde_json::from_value(talk)?;
        let said = format!("/v1/me/conversations/{talk}");
        let file = ("image/jpeg", shared::photo(8, 4)?);
        let (_, photo) = send(&rig.app, Method::POST, &format!("{said}/photos"), &deals.theirs, file).await?;
        let (said, new) = (format!("{said}/messages"), json!({ "text": "합성 물음", "photo_ids": [photo["photo_id"]] }));
        let write = (Method::POST, said.as_str(), None, Some(Uuid::now_v7()));
        assert_eq!(written(rig, &deals.theirs, write, &new).await?.0, 200);
        let paper = rows::paper(store, deals.member_id, "seal_certificate", Some("unread")).await?;
        let (claim, report): (ClaimId, ConversationReportId) = sqlx::query_as(
            "WITH claim AS (INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, state_reason, recorded_at) \
                 VALUES (gen_random_uuid(), $1, 'brokerage', $3, 'waiting', 'delegated', now()) RETURNING claim_id), \
             report AS (INSERT INTO member.conversation_report (report_id, conversation_id, message_id, number, reason, \
                     reporter_member_id, side, writer_member_id) \
                 SELECT gen_random_uuid(), conversation_id, message_id, number, 'other', $1, 'seeker', $1 \
                   FROM member.conversation_message WHERE conversation_id = $2 RETURNING report_id) \
             SELECT claim_id, report_id FROM claim, report",
        )
        .bind(deals.member_id)
        .bind(talk)
        .bind(OFFICE)
        .fetch_one(store)
        .await?;
        let photo_id: ConversationPhotoId = serde_json::from_value(photo["photo_id"].clone())?;
        let draft: TermsDraftId =
            sqlx::query_scalar("SELECT draft_id FROM member.consent_terms_draft LIMIT 1").fetch_one(store).await?;
        let ids = [
            ("claim_id", claim.to_string()),
            ("conversation_id", talk.to_string()),
            ("document_id", paper.to_string()),
            ("draft_id", draft.to_string()),
            ("listing_id", ListingId::now_v7().to_string()),
            ("member_id", deals.member_id.to_string()),
            ("photo_id", photo_id.to_string()),
            ("report_id", report.to_string()),
            ("request_id", request_id.to_string()),
        ];

        let document = foundation_member_api::openapi_document()?;
        let (mut reads, mut silent) = (0, Vec::new());
        for (path, operations) in document["paths"].as_object().ok_or("no paths")? {
            let read = &operations["get"];
            let Some(roles) = read["security"][0]["staffToken"].as_array() else { continue };
            if read["x-unrecorded-because"].is_string() {
                silent.push(path.as_str());
                continue;
            }
            let mut asked = path.replace("{inquiry_id}", "a");
            for (name, id) in &ids {
                asked = asked.replace(&format!("{{{name}}}"), id);
            }
            if path.ends_with("/search") {
                asked.push_str("?q=%ED%95%A9%EC%84%B1");
            } else if path.ends_with("/broker-offices") {
                asked = format!("{asked}?registration_number={OFFICE}");
            }
            let token = rig.staff_as("staff-1", roles[0].as_str().ok_or("no role")?)?;
            let (status, answer) = rig.get(&token, &asked).await?;
            assert_eq!(status, 200, "{path}: {answer}");
            assert_eq!(rows::looks(store, &format!("GET {path}")).await?.len(), 1, "{path}");
            reads += 1;
        }
        assert_eq!(silent, ["/v1/staff/stream", "/v1/staff/waiting/members"]);
        let (events, words): (i64, i64) = sqlx::query_as(
            "SELECT count(*), count(*) FILTER (WHERE after::text ~ '합성|\\m010-|example') FROM audit.event WHERE actor_kind = 'staff'",
        )
        .fetch_one(store)
        .await?;
        assert_eq!((events, words), (reads, 0), "one each, and nothing it says");
        Ok(())
    })
    .await
}
