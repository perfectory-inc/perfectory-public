//! What a member writes to whoever holds a listing, on the migrated store as production's own logins: who may begin, that
//! each message is kept once, who reads it, and what ends the writing.

mod shared;

use std::{collections::BTreeSet, time::Duration};

use axum::{
    body::Body,
    http::{
        header::{AUTHORIZATION, CACHE_CONTROL},
        Method, Request,
    },
};
use chrono::{DateTime, SubsecRound as _, TimeDelta, Utc};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{
    conversation::visit,
    erasure,
    live::follow_the_store,
    membership::Role,
    organization::Kind,
    papers::{Area, PaperStore as _},
};
use serde_json::{json, Value};
use shared::{
    photo, photo_held_upright, rows, says_where,
    service::{ask, code, left, member, send, written, Rig, Screen, GONGZZANG_SECRET},
    stands_upright,
};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;

const PATH: &str = "/v1/me/conversations";
const BUYER: &str = "합성 손님";
const BROKER: &str = "합성 중개사";
/// The number of the office.
const OFFICE: &str = "99999-2099-00001";

/// The service, an open office of a representative and a broker, its listing for anyone, and a member who looks for one.
struct Talk {
    rig: Rig,
    office: Uuid,
    listing_id: Uuid,
    buyer_id: Uuid,
    colleague_id: Uuid,
    buyer: String,
    broker: String,
    colleague: String,
}

impl Talk {
    async fn new(store: PgPool) -> TestResult<Self> {
        let rig = Rig::new(store, |_| ()).await?;
        let store = &rig.admin;
        let load = rows::load(store).await?;
        rows::roster_office(store, load, OFFICE, "영업중").await?;
        let person = rows::roster_person(store, load, OFFICE, (BROKER, "공인중개사", None)).await?;
        let office = rows::organization(store, Kind::Brokerage, OFFICE).await?;
        let broker = member(store, "sub-broker", BROKER).await?;
        sqlx::query(
            "INSERT INTO member.membership_version \
                 (organization_id, member_id, version, role, active, verified_through, roster_person_id) \
             VALUES ($1, $2, 1, 'representative', true, 'roster', $3)",
        )
        .bind(office)
        .bind(broker)
        .bind(person)
        .execute(store)
        .await?;
        let colleague_id = member(store, "sub-colleague", "합성 동료").await?;
        rows::place(store, office, colleague_id, Role::Broker, "roster").await?;
        let theirs = (office, "brokerage");
        Ok(Self {
            office,
            listing_id: rows::out(store, theirs, "public", ("factory", 1)).await?,
            buyer_id: member(store, "sub-buyer", BUYER).await?,
            colleague_id,
            buyer: rig.member("sub-buyer")?,
            broker: rig.member("sub-broker")?,
            colleague: rig.member("sub-colleague")?,
            rig,
        })
    }

    /// `who` writes `text` about `listing_id`, with `key`.
    async fn start(
        &self,
        who: &str,
        listing_id: Uuid,
        key: Uuid,
        text: &str,
    ) -> TestResult<(u16, Value)> {
        let new = json!({ "listing_id": listing_id, "text": text });
        written(&self.rig, who, (Method::POST, PATH, None, Some(key)), &new).await
    }

    /// The buyer's conversation about the office's listing, `text` its first words.
    async fn begun(&self, text: &str) -> TestResult<String> {
        let (status, begun) = self
            .start(&self.buyer, self.listing_id, Uuid::now_v7(), text)
            .await?;
        assert_eq!(status, 200, "{begun}");
        Ok(begun["conversation_id"].as_str().ok_or("no id")?.to_owned())
    }

    async fn say(&self, who: &str, conversation: &str, text: &str) -> TestResult<(u16, Value)> {
        let path = format!("{PATH}/{conversation}/messages");
        let write = (Method::POST, path.as_str(), None, Some(Uuid::now_v7()));
        written(&self.rig, who, write, &json!({ "text": text })).await
    }

    /// The numbers of the messages `query` asks, and whether there are more.
    async fn numbers(&self, conversation: &str, query: &str) -> TestResult<(Vec<i64>, Value)> {
        let path = format!("{PATH}/{conversation}/messages{query}");
        let (status, page) = self.rig.get(&self.buyer, &path).await?;
        assert_eq!(status, 200, "{page}");
        let messages = page["messages"].as_array().ok_or("no messages")?;
        let numbers = messages.iter().filter_map(|one| one["number"].as_i64());
        Ok((numbers.collect(), page["more"].clone()))
    }

    /// `who` does `what` (close, reopen, block, unblock) to the conversation.
    async fn does(&self, who: &str, conversation: &str, what: &str) -> TestResult<(u16, Value)> {
        let path = format!("{PATH}/{conversation}/{what}");
        self.rig.post(who, &path, json!({})).await
    }

    /// Its state and whether `who` may open it, as they read it.
    async fn state(&self, who: &str, conversation: &str) -> TestResult<(String, bool)> {
        let (status, one) = self.rig.get(who, &format!("{PATH}/{conversation}")).await?;
        assert_eq!(status, 200, "{one}");
        let state = one["state"].as_str().ok_or("no state")?.to_owned();
        Ok((state, one["mine_to_open"] == true))
    }

    /// `who` proposes to meet at `starts_at` at `place`.
    async fn proposes(
        &self,
        who: &str,
        conversation: &str,
        (starts_at, place): (DateTime<Utc>, &str),
        key: Uuid,
    ) -> TestResult<(u16, Value)> {
        let path = format!("{PATH}/{conversation}/visits");
        let new = json!({ "starts_at": starts_at, "place": place });
        let write = (Method::POST, path.as_str(), None, Some(key));
        written(&self.rig, who, write, &new).await
    }

    /// The visits of the conversation as `who` reads them, by number and state, and the one to come.
    async fn visits(&self, who: &str, conversation: &str) -> TestResult<(Vec<Value>, Value)> {
        let path = format!("{PATH}/{conversation}");
        let (_, page) = self.rig.get(who, &format!("{path}/messages")).await?;
        let visits = page["visits"].as_array().ok_or("no visits")?;
        let visits = visits
            .iter()
            .map(|one| json!([one["number"], one["state"]]));
        let (_, one) = self.rig.get(who, &path).await?;
        Ok((visits.collect(), one["visit"].clone()))
    }

    /// How many unread notifications of a message `sub` has.
    async fn told(&self, sub: &str) -> TestResult<i64> {
        Ok(sqlx::query_scalar(
            "SELECT count(*) FROM member.notification n JOIN member.member m USING (member_id) \
             WHERE m.zitadel_sub = $1 AND n.kind = 'conversation_message' AND n.read_at IS NULL",
        )
        .bind(sub)
        .fetch_one(&self.rig.admin)
        .await?)
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn a_message_is_kept_once_and_read_by_both_sides_alone() -> TestResult {
    run_in_production_database("talk_written", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let key = Uuid::now_v7();
        let first = talk
            .start(&talk.buyer, talk.listing_id, key, " 합성 물음 ")
            .await?;
        assert_eq!(
            (
                first.0,
                &first.1["message"]["number"],
                &first.1["message"]["text"]
            ),
            (200, &json!(1), &json!("합성 물음"))
        );
        let again = talk
            .start(&talk.buyer, talk.listing_id, key, "합성 물음")
            .await?;
        assert_eq!(again, first, "sent again, the message first written");
        let other = talk
            .start(&talk.buyer, talk.listing_id, key, "합성 다른 글")
            .await?;
        assert_eq!(code(&other), (409, "message_differs"));
        let new = json!({ "listing_id": talk.listing_id, "text": "합성" });
        assert_eq!(
            code(&rig.post(&talk.buyer, PATH, new).await?),
            (400, "bad_idempotency_key")
        );
        let empty = talk.start(&talk.buyer, talk.listing_id, key, " ").await?;
        assert_eq!(code(&empty), (422, "message_invalid"));
        // Begun again, it is the same conversation.
        let conversation = talk.begun("합성 둘째 물음").await?;
        assert_eq!(first.1["conversation_id"], json!(conversation));
        let sealed: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT words FROM member.conversation_message")
                .fetch_all(&rig.admin)
                .await?;
        let plain = "합성".as_bytes();
        assert!(sealed
            .iter()
            .all(|words| !words.windows(plain.len()).any(|at| at == plain)));

        // The whole office reads it, by the member's alias; one of them is told, once until they read.
        for who in [&talk.broker, &talk.colleague] {
            let (_, listed) = rig.get(who, PATH).await?;
            let one = &listed["items"][0];
            assert_eq!(
                (&one["unread"], &one["last_message"]["text"]),
                (&json!(2), &json!("합성 둘째 물음")),
                "{listed}"
            );
            assert_eq!(
                (&one["other"]["kind"], &one["last_message"]["mine"]),
                (&json!("member"), &json!(false))
            );
            assert!(one["other"]["name"].is_string() && !listed.to_string().contains(BUYER));
            assert_eq!(
                one["listing"]["photo"],
                "media/listing-photo/synthetic.webp"
            );
        }
        assert_eq!(
            (
                talk.told("sub-broker").await?,
                talk.told("sub-colleague").await?
            ),
            (1, 0)
        );
        let read = format!("{PATH}/{conversation}/read");
        assert_eq!(
            rig.post(&talk.broker, &read, json!({ "number": 2 }))
                .await?
                .0,
            204
        );
        assert_eq!(talk.told("sub-broker").await?, 0);

        // The answer is the office's, with the name the roster has of who wrote it.
        let (status, answer) = talk.say(&talk.broker, &conversation, "합성 답").await?;
        assert_eq!((status, &answer["number"]), (200, &json!(3)), "{answer}");
        let waits = "/v1/me/notifications/unread";
        assert_eq!(
            rig.get(&talk.buyer, waits).await?.1,
            json!({ "count": 1, "contacts": 1, "deal_leads": 0 })
        );
        let messages = format!("{PATH}/{conversation}/messages");
        let (_, page) = rig.get(&talk.buyer, &messages).await?;
        assert_eq!(
            page["messages"][2]["author"],
            json!({ "name": BROKER, "division": "공인중개사" })
        );
        assert_eq!(
            (&page["messages"][2]["mine"], &page["other_read"]),
            (&json!(false), &json!(2))
        );
        assert_eq!(page["messages"][0]["author"], Value::Null);
        // Whose licence changed at the office is the same person, as the roster says now.
        let load = rows::load(&rig.admin).await?;
        sqlx::query(
            "WITH before AS (UPDATE member.real_estate_broker_member SET retired_by_load_id = $1 WHERE member_name = $2 RETURNING *) \
             INSERT INTO member.real_estate_broker_member (sigungu_code, registration_no, registration_key, member_name, \
                 name_key, member_kind_name, loaded_by_load_id) \
             SELECT sigungu_code, registration_no, registration_key, member_name, name_key, '중개보조원', $1 FROM before",
        )
        .bind(load)
        .bind(BROKER)
        .execute(&rig.admin)
        .await?;
        let (_, now) = rig.get(&talk.buyer, &messages).await?;
        assert_eq!(
            now["messages"][2]["author"],
            json!({ "name": BROKER, "division": "중개보조원" })
        );
        assert_eq!(
            rig.post(&talk.buyer, &read, json!({ "number": 9 }))
                .await?
                .0,
            204,
            "no further than there is"
        );
        assert_eq!(
            rig.get(&talk.buyer, waits).await?.1,
            json!({ "count": 0, "contacts": 0, "deal_leads": 0 })
        );
        let (_, one) = rig
            .get(&talk.buyer, &format!("{PATH}/{conversation}"))
            .await?;
        assert_eq!(
            (&one["other"]["kind"], &one["other"]["name"]),
            (&json!("brokerage"), &json!("합성 중개사무소"))
        );

        for (query, numbers, more) in [
            ("", vec![1, 2, 3], false),
            ("?limit=1", vec![3], true),
            ("?before=3&limit=1", vec![2], true),
            ("?before=2", vec![1], false),
            ("?after=1&limit=1", vec![2], true),
            ("?after=3", vec![], false),
        ] {
            assert_eq!(
                talk.numbers(&conversation, query).await?,
                (numbers, json!(more)),
                "{query}"
            );
        }

        // It is no one's who is on neither side, nor who left the office.
        member(&rig.admin, "sub-stranger", "합성 남").await?;
        rows::end(&rig.admin, talk.office, talk.colleague_id).await?;
        for who in [&rig.member("sub-stranger")?, &talk.colleague] {
            assert_eq!(
                code(&rig.get(who, &messages).await?),
                (404, "no_such_conversation")
            );
            assert_eq!(
                code(&talk.say(who, &conversation, "합성").await?),
                (404, "no_such_conversation")
            );
            assert_eq!(rig.get(who, PATH).await?.1["items"], json!([]));
        }
        assert!(rows::told_in_other_words(&rig.admin).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn nothing_is_written_once_a_side_closed_blocked_or_may_not_act() -> TestResult {
    run_in_production_database("talk_shut", |admin| async move {
        let talk = Talk::new(admin).await?;
        let (buyer, broker) = (talk.buyer.as_str(), talk.broker.as_str());
        let id = talk.begun("합성 물음").await?;

        // Closed by one, it is theirs alone to open.
        assert_eq!(talk.does(buyer, &id, "close").await?.1["state"], "closed");
        for who in [buyer, broker] {
            assert_eq!(code(&talk.say(who, &id, "합성").await?), (409, "conversation_closed"));
            assert_eq!(code(&talk.does(who, &id, "typing").await?), (409, "conversation_closed"));
        }
        assert_eq!(talk.does(broker, &id, "close").await?.0, 200);
        assert_eq!(code(&talk.does(broker, &id, "reopen").await?), (409, "conversation_closed"));
        assert_eq!(talk.state(broker, &id).await?, ("closed".to_owned(), false));
        assert_eq!(talk.state(buyer, &id).await?, ("closed".to_owned(), true));
        assert_eq!(talk.does(buyer, &id, "reopen").await?.1["state"], "open");

        // Each side takes back its own block alone.
        assert_eq!(talk.does(broker, &id, "block").await?.1["state"], "blocked");
        for who in [buyer, broker] {
            assert_eq!(code(&talk.say(who, &id, "합성").await?), (409, "conversation_blocked"));
        }
        assert_eq!(code(&talk.does(buyer, &id, "reopen").await?), (409, "conversation_blocked"));
        assert_eq!(talk.does(buyer, &id, "unblock").await?.1["state"], "blocked");
        assert_eq!(talk.does(broker, &id, "unblock").await?.1["state"], "open");

        // Quiet for 90 days it closes by itself, and either opens it.
        sqlx::query("UPDATE member.conversation SET stirred_at = now() - interval '91 days'")
            .execute(&talk.rig.admin)
            .await?;
        assert_eq!(talk.state(broker, &id).await?, ("closed".to_owned(), true));
        assert_eq!(talk.does(broker, &id, "reopen").await?.1["state"], "open");

        // One who is suspended reads and writes nothing; one who left is written to by no one.
        sqlx::query(
            "INSERT INTO member.member_suspension (member_id, version, suspended, suspended_until, rule, staff_subject, reason) \
             VALUES ($1, 1, true, now() + interval '7 days', 'terms', 'synthetic-staff', 'synthetic')",
        )
        .bind(talk.buyer_id)
        .execute(&talk.rig.admin)
        .await?;
        assert_eq!(code(&talk.say(buyer, &id, "합성").await?), (403, "suspended"));
        assert_eq!(talk.state(buyer, &id).await?, ("paused".to_owned(), false));
        assert_eq!(code(&talk.say(broker, &id, "합성").await?), (409, "conversation_paused"));
        left(&talk.rig.admin, talk.buyer_id).await?;
        assert_eq!(code(&talk.say(broker, &id, "합성").await?), (409, "conversation_paused"));
        assert_eq!(talk.state(broker, &id).await?, ("paused".to_owned(), false));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_buyer_is_told_who_of_an_office_answers_now() -> TestResult {
    run_in_production_database("talk_passed_on", |admin| async move {
        let talk = Talk::new(admin).await?;
        let store = &talk.rig.admin;
        let find = "SELECT member_id FROM member.member WHERE zitadel_sub = 'sub-broker'";
        let broker_id: Uuid = sqlx::query_scalar(find).fetch_one(store).await?;
        rows::pass(store, talk.listing_id, None, talk.colleague_id).await?;
        let one = format!("{PATH}/{}", talk.begun("합성 물음").await?);
        let other = |who: String| {
            let (rig, one) = (&talk.rig, &one);
            async move {
                let (status, mut read) = rig.get(&who, one).await?;
                assert_eq!(status, 200, "{read}");
                let changed = read["other"]["changed_at"].is_string();
                TestResult::Ok((changed, read["other"]["changed_to"].take()))
            }
        };
        assert_eq!(other(talk.buyer.clone()).await?, (false, Value::Null));

        // Given to another of the office, they are who the roster says; one it does not know has no name.
        let known = json!({ "name": BROKER, "division": "공인중개사" });
        for (to, named) in [(broker_id, &known), (talk.colleague_id, &Value::Null)] {
            rows::pass(store, talk.listing_id, None, to).await?;
            assert_eq!(other(talk.buyer.clone()).await?, (true, named.clone()));
        }
        // They leave: the representative answers, and the office itself is told no such thing of the buyer.
        rows::end(store, talk.office, talk.colleague_id).await?;
        assert_eq!(other(talk.buyer.clone()).await?, (true, known));
        assert_eq!(other(talk.broker.clone()).await?, (false, Value::Null));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_offices_assistant_reads_and_leaves_it_to_a_broker_to_answer() -> TestResult {
    run_in_production_database("talk_assistant", |admin| async move {
        let talk = Talk::new(admin).await?;
        let store = &talk.rig.admin;
        let assistant_id = member(store, "sub-assistant", "합성 보조").await?;
        rows::place(store, talk.office, assistant_id, Role::Assistant, "staff").await?;
        let assistant = talk.rig.member("sub-assistant")?;
        let id = talk.begun("합성 물음").await?;
        let one = format!("{PATH}/{id}");
        let messages = format!("{one}/messages");

        for (who, read_only) in [
            (&assistant, true),
            (&talk.colleague, false),
            (&talk.buyer, false),
        ] {
            assert_eq!(talk.rig.get(who, &one).await?.1["read_only"], read_only);
            let (status, page) = talk.rig.get(who, &messages).await?;
            assert_eq!((status, &page["read_only"]), (200, &json!(read_only)));
            assert_eq!(page["messages"][0]["text"], "합성 물음");
        }
        assert_eq!(
            code(&talk.say(&assistant, &id, "합성").await?),
            (403, "brokers_only")
        );
        for what in ["close", "reopen", "block", "unblock"] {
            assert_eq!(
                code(&talk.does(&assistant, &id, what).await?),
                (403, "brokers_only"),
                "{what}"
            );
        }
        talk.does(&talk.broker, &id, "close").await?;
        assert_eq!(
            talk.state(&assistant, &id).await?,
            ("closed".to_owned(), false)
        );
        talk.does(&talk.broker, &id, "reopen").await?;

        // What an assistant read still waits for who may answer it, and does not wait for the assistant.
        let read = json!({ "number": 1 });
        assert_eq!(
            talk.rig
                .post(&assistant, &format!("{one}/read"), read)
                .await?
                .0,
            204
        );
        assert_eq!(talk.rig.get(&talk.broker, &one).await?.1["unread"], 1);
        assert_eq!(
            talk.rig.get(&talk.buyer, &messages).await?.1["other_read"],
            0
        );
        let waits =
            |member_id| foundation_member_api::conversation::store::waiting(store, member_id);
        assert_eq!(
            (waits(assistant_id).await?, waits(talk.colleague_id).await?),
            (0, 1)
        );

        // Made a broker they answer.
        rows::place(store, talk.office, assistant_id, Role::Broker, "roster").await?;
        assert_eq!(talk.say(&assistant, &id, "합성 답").await?.0, 200);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_conversation_is_begun_by_who_looks_for_a_place_about_what_they_may_open() -> TestResult {
    run_in_production_database("talk_begun", |admin| async move {
        let talk = Talk::new(admin).await?;
        let store = &talk.rig.admin;
        let firm = rows::business(store, "9999900001", "sub-owner").await?;
        let seeking = rows::business(store, "9999900002", "sub-seeker").await?;
        let second = member(store, "sub-second", "합성 둘째").await?;
        rows::place(store, seeking, second, Role::Representative, "nts").await?;
        let (seeker, second) = (talk.rig.member("sub-seeker")?, talk.rig.member("sub-second")?);
        let owners = rows::out(store, (firm, "business"), "public", ("factory", 1)).await?;
        let quiet = rows::out(store, (firm, "business"), "verified_business", ("factory", 1)).await?;
        let secret = rows::out(store, (firm, "business"), "private", ("factory", 1)).await?;
        for (who, listing, refused) in [
            (&talk.broker, talk.listing_id, (409, "own_listing")),
            (&talk.broker, owners, (403, "broker_begins_none")),
            (&talk.buyer, quiet, (404, "no_such_listing")),
            (&seeker, secret, (404, "no_such_listing")),
            (&talk.buyer, Uuid::now_v7(), (404, "no_such_listing")),
        ] {
            let answer = talk.start(who, listing, Uuid::now_v7(), "합성").await?;
            assert_eq!(code(&answer), refused, "{listing}");
        }

        // A business's conversation is one, whoever of it writes, and says no one's name on either side.
        let begun = talk.start(&seeker, quiet, Uuid::now_v7(), "합성 물음").await?;
        let same = talk.start(&second, quiet, Uuid::now_v7(), "합성 물음").await?;
        assert_eq!((begun.0, &begun.1["conversation_id"]), (200, &same.1["conversation_id"]));
        assert_eq!(talk.rig.get(&second, "/v1/me/alias").await?.1["of_business"], true);
        let named = json!({ "name": "합성 별명" });
        let (status, _) = shared::service::ask(&talk.rig.app, Method::PUT, "/v1/me/alias", &second, Some(named)).await?;
        assert_eq!(status, 200);
        let (_, listed) = talk.rig.get(&talk.rig.member("sub-owner")?, PATH).await?;
        assert_eq!(listed["items"][0]["other"], json!({ "kind": "business", "name": "합성 별명", "changed_at": null, "changed_to": null }));

        // Past the day's many, no new one; one already begun goes on.
        let id = talk.begun("합성 물음").await?;
        sqlx::query(
            "INSERT INTO member.conversation (conversation_id, listing_id, seeker_member_id, holder_organization_id) \
             SELECT gen_random_uuid(), gen_random_uuid(), $1, $2 FROM generate_series(1, 199)",
        )
        .bind(talk.buyer_id)
        .bind(talk.office)
        .execute(store)
        .await?;
        let many = talk.start(&talk.buyer, owners, Uuid::now_v7(), "합성").await?;
        assert_eq!(code(&many), (429, "too_many_conversations"));
        assert_eq!(talk.begun("합성 셋째 물음").await?, id);

        // Those whose business closed write no more, and are written to no more.
        rows::tax_office_says(store, firm, "closed").await?;
        let id = begun.1["conversation_id"].as_str().ok_or("no id")?;
        assert_eq!(code(&talk.say(&second, id, "합성").await?), (409, "conversation_paused"));
        Ok(())
    })
    .await
}

/// The owner's two temporary members write to each other about what one of them keeps private; it opens to no one else.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_temporary_members_private_listing_opens_to_the_other_alone() -> TestResult {
    run_in_production_database("talk_temporary", |admin| async move {
        let talk = &Talk::new(admin).await?;
        let store = &talk.rig.admin;
        let firm = rows::business(store, "9999900001", "sub-owner").await?;
        let owner: Uuid = sqlx::query_scalar(
            "SELECT member_id FROM member.member WHERE zitadel_sub = 'sub-owner'",
        )
        .fetch_one(store)
        .await?;
        let other = member(store, "sub-other", "합성 둘째").await?;
        let load = member(store, "sub-load", "합성 부하").await?;
        let secret = rows::out(store, (firm, "business"), "private", ("factory", 1)).await?;
        rows::pass(store, secret, None, owner).await?;
        let mark = |member_id: Uuid, kind: &'static str| {
            sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) VALUES ($1, $2)")
                .bind(member_id)
                .bind(kind)
                .execute(store)
        };
        let ask = |who: String| async move {
            talk.start(&who, secret, Uuid::now_v7(), "합성 물음").await
        };

        // Of a member who is no temporary one, it opens to no temporary member either.
        mark(other, "temporary").await?;
        mark(load, "load").await?;
        let hidden = (404, "no_such_listing");
        assert_eq!(code(&ask(talk.rig.member("sub-other")?).await?), hidden);

        mark(owner, "temporary").await?;
        for who in [talk.buyer.clone(), talk.rig.member("sub-load")?] {
            assert_eq!(code(&ask(who).await?), hidden);
        }
        let (status, begun) = ask(talk.rig.member("sub-other")?).await?;
        assert_eq!(status, 200, "{begun}");
        let id = begun["conversation_id"].as_str().ok_or("no id")?;
        let answered = talk
            .say(&talk.rig.member("sub-owner")?, id, "합성 답")
            .await?;
        assert_eq!(answered.0, 200, "{}", answered.1);
        Ok(())
    })
    .await
}

/// Who joins a second business, as by its head office's number, is written to and answers about what each has.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_of_two_businesses_answers_about_what_each_has() -> TestResult {
    run_in_production_database("talk_two_businesses", |admin| async move {
        let talk = Talk::new(admin).await?;
        let store = &talk.rig.admin;
        let first = rows::business(store, "9999900001", "sub-owner").await?;
        let second = rows::organization(store, Kind::Business, "9999900002").await?;
        rows::tax_office_says(store, second, "open").await?;
        let owner_id = sqlx::query_scalar(
            "SELECT member_id FROM member.member WHERE zitadel_sub = 'sub-owner'",
        )
        .fetch_one(store)
        .await?;
        rows::place(store, second, owner_id, Role::Representative, "nts").await?;
        let owner = talk.rig.member("sub-owner")?;
        for organization in [first, second] {
            let listing =
                rows::out(store, (organization, "business"), "public", ("factory", 1)).await?;
            let told = talk.told("sub-owner").await?;
            let (status, begun) = talk
                .start(&talk.buyer, listing, Uuid::now_v7(), "합성 물음")
                .await?;
            assert_eq!(status, 200, "{begun}");
            assert_eq!(talk.told("sub-owner").await?, told + 1);
            let id = begun["conversation_id"].as_str().ok_or("no id")?;
            assert_eq!(talk.say(&owner, id, "합성 답").await?.0, 200);
        }
        let (_, listed) = talk.rig.get(&owner, PATH).await?;
        assert_eq!(listed["items"].as_array().map(Vec::len), Some(2));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn photos_are_sent_with_a_message_and_seen_by_its_two_sides_alone() -> TestResult {
    run_in_production_database("talk_photos", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let (buyer, broker) = (talk.buyer.as_str(), talk.broker.as_str());
        let id = talk.begun("합성 물음").await?;
        let photos = format!("{PATH}/{id}/photos");
        let messages = format!("{PATH}/{id}/messages");
        let upload = |who: &str, file: Vec<u8>| {
            let (who, photos) = (who.to_owned(), &photos);
            async move { send(&rig.app, Method::POST, photos, &who, ("image/jpeg", file)).await }
        };
        let say = |who: &str, key: Uuid, text: &str, photo_ids: &[&Value]| {
            let (who, messages) = (who.to_owned(), &messages);
            let new = json!({ "text": text, "photo_ids": photo_ids });
            async move { written(rig, &who, (Method::POST, messages, None, Some(key)), &new).await }
        };

        // Each is drawn again in two sizes, and is no one's to see until it is sent.
        let (status, wide) = upload(buyer, photo(3000, 1500)?).await?;
        assert_eq!(
            (status, &wide["width"], &wide["height"]),
            (200, &json!(2400), &json!(1200)),
            "{wide}"
        );
        // One a phone took held upright stands upright.
        let taken = photo_held_upright()?;
        assert!(says_where(&taken));
        let (_, turned) = upload(buyer, taken).await?;
        assert_eq!(
            (&turned["width"], &turned["height"]),
            (&json!(300), &json!(600))
        );
        let [wide_id, tall_id] = [&wide, &turned].map(|photo| photo["photo_id"].clone());
        let one = format!("{photos}/{}", wide_id.as_str().ok_or("no id")?);
        assert_eq!(code(&rig.get(buyer, &one).await?), (404, "no_such_photo"));
        let files = rig.papers.names(Area::Said);
        assert!(files.len() == 4 && files.iter().all(|(owner, _)| *owner == talk.buyer_id));
        // Nor does what is seen say where or with what it was taken.
        for (owner, name) in &files {
            let file = rig
                .papers
                .get(Area::Said, *owner, name)
                .await?
                .ok_or("no file")?;
            assert!(!says_where(&file), "{name}");
            if name.starts_with(tall_id.as_str().ok_or("no id")?) {
                assert!(stands_upright(&file)?, "{name}");
            }
        }
        assert_eq!(code(&upload(buyer, Vec::new()).await?), (422, "empty"));
        for file in [&b"%PDF-1.7"[..], b"synthetic"] {
            assert_eq!(
                code(&upload(buyer, file.to_vec()).await?),
                (422, "not_a_photo")
            );
        }

        // Sent together without a word, in the order asked for; sent again it is the same message.
        let key = Uuid::now_v7();
        let both = [&tall_id, &wide_id];
        let (status, sent) = say(buyer, key, "", &both).await?;
        assert_eq!(
            (status, &sent["photos"]),
            (200, &json!([turned, wide])),
            "{sent}"
        );
        assert_eq!(say(buyer, key, "", &both).await?.1, sent);
        assert_eq!(
            code(&say(buyer, key, "", &[&tall_id]).await?),
            (409, "message_differs")
        );
        for (who, photo_id) in [(buyer, &wide_id), (broker, &wide_id)] {
            assert_eq!(
                code(&say(who, Uuid::now_v7(), "합성", &[photo_id]).await?),
                (422, "photo_not_ready"),
                "sent already, or another's"
            );
        }
        let many = vec![&wide_id; 31];
        assert_eq!(
            code(&say(buyer, Uuid::now_v7(), "", &many).await?),
            (422, "too_many_photos")
        );
        let (_, page) = rig.get(broker, &messages).await?;
        assert_eq!(
            page["messages"][1]["photos"],
            json!([turned, wide]),
            "{page}"
        );
        assert_eq!(page["messages"].as_array().map(Vec::len), Some(2));
        let (_, listed) = rig.get(broker, PATH).await?;
        let last = &listed["items"][0]["last_message"];
        assert_eq!((&last["text"], &last["photos"]), (&json!(""), &json!(2)));

        // Both sides see it, blocked or not, and nobody else does.
        member(&rig.admin, "sub-stranger", "합성 남").await?;
        assert_eq!(talk.does(broker, &id, "block").await?.0, 200);
        for who in [buyer, broker] {
            // Its browser keeps the small one, and asks for the large one each time.
            for (size, kept) in [
                ("small", "private, max-age=43200, immutable"),
                ("large", "private, no-store"),
            ] {
                let asked = Request::get(format!("{one}?size={size}"))
                    .header(AUTHORIZATION, format!("Bearer {who}"))
                    .body(Body::empty())?;
                let answer = rig.app.clone().oneshot(asked).await?;
                assert_eq!(answer.status().as_u16(), 200);
                assert_eq!(answer.headers()[CACHE_CONTROL], kept);
            }
        }
        assert_eq!(
            code(&rig.get(&rig.member("sub-stranger")?, &one).await?),
            (404, "no_such_conversation")
        );
        assert_eq!(
            code(&upload(buyer, photo(8, 8)?).await?),
            (409, "conversation_blocked")
        );

        // An assistant of the office sees it and uploads none.
        let assistant_id = member(&rig.admin, "sub-assistant", "합성 보조").await?;
        rows::place(
            &rig.admin,
            talk.office,
            assistant_id,
            Role::Assistant,
            "staff",
        )
        .await?;
        let assistant = rig.member("sub-assistant")?;
        assert_eq!(rig.get(&assistant, &one).await?.0, 200);
        assert_eq!(
            code(&upload(&assistant, photo(8, 8)?).await?),
            (403, "brokers_only")
        );
        Ok(())
    })
    .await
}

/// Whether who reads `message` is told that they may take it back, until a day after it was sent.
fn day_after(message: &Value) -> TestResult<bool> {
    let at = |key: &str| {
        message[key]
            .as_str()
            .map(DateTime::parse_from_rfc3339)
            .transpose()
    };
    let (sent, until) = (at("sent_at")?.ok_or("not sent")?, at("unsend_until")?);
    assert!(until.is_none_or(|until| until - sent == TimeDelta::hours(24)));
    Ok(until.is_some())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn a_message_taken_back_is_shut_to_both_sides_and_staff_see_it_once_reported() -> TestResult {
    run_in_production_database("talk_reports", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let (buyer, broker) = (talk.buyer.as_str(), talk.broker.as_str());
        let id = talk.begun("합성 물음").await?;
        let messages = format!("{PATH}/{id}/messages");
        let photos = format!("{PATH}/{id}/photos");
        let file = ("image/jpeg", photo(8, 4)?);
        let (_, sent) = send(&rig.app, Method::POST, &photos, broker, file).await?;
        let photo_id = sent["photo_id"].as_str().ok_or("no photo")?;
        let new = json!({ "text": "합성 미끼", "photo_ids": [photo_id] });
        let write = (Method::POST, messages.as_str(), None, Some(Uuid::now_v7()));
        assert_eq!(written(rig, broker, write, &new).await?.0, 200);
        for text in ["합성 뒤", "합성 끝"] {
            assert_eq!(talk.say(broker, &id, text).await?.0, 200);
        }
        let unsend = |who: &str, number: i32| {
            let (who, path) = (who.to_owned(), format!("{messages}/{number}"));
            async move { ask(&rig.app, Method::DELETE, &path, &who, None).await }
        };
        let report = |who: &str, number: i32| {
            let (who, path) = (who.to_owned(), format!("{messages}/{number}/report"));
            let new = json!({ "reason": "other", "memo": " 합성 까닭 " });
            async move { rig.post(&who, &path, new).await }
        };

        // Who wrote one is told so, and another of their office that their side did.
        for (who, mine, by_me) in [
            (broker, true, true),
            (talk.colleague.as_str(), true, false),
            (buyer, false, false),
        ] {
            let (_, page) = rig.get(who, &messages).await?;
            let one = &page["messages"][1];
            assert_eq!((&one["mine"], &one["by_me"]), (&json!(mine), &json!(by_me)));
            assert_eq!(day_after(one)?, by_me, "only who wrote it is told until when");
        }
        // Who wrote one takes it back within a day, and neither side reads it again.
        for who in [buyer, talk.colleague.as_str()] {
            assert_eq!(code(&unsend(who, 2).await?), (404, "no_such_message"));
        }
        for _ in 0..2 {
            assert_eq!(unsend(broker, 2).await?.0, 204);
        }
        let taken_back = format!("{photos}/{photo_id}");
        for who in [buyer, broker] {
            let (_, page) = rig.get(who, &messages).await?;
            let one = &page["messages"][1];
            assert_eq!(
                (&one["text"], &one["photos"], &one["unsent"]),
                (&json!(""), &json!([]), &json!(true))
            );
            assert_eq!(one["unsend_until"], json!(null));
            assert_eq!(page["messages"][2]["unsent"], json!(false));
            let (_, after) = rig.get(who, &format!("{messages}?after=3")).await?;
            assert_eq!(after["unsent"], json!([2]), "told with every answer");
            assert_eq!(code(&rig.get(who, &taken_back).await?), (404, "no_such_photo"));
        }
        assert_eq!(unsend(broker, 4).await?.0, 204);
        let (_, one) = rig.get(buyer, &format!("{PATH}/{id}")).await?;
        let last = &one["last_message"];
        assert_eq!((&last["text"], &last["unsent"]), (&json!(""), &json!(true)));
        assert_eq!(one["unread"], 1, "what was taken back waits for no one");
        sqlx::query(
            "UPDATE member.conversation_message SET recorded_at = now() - interval '25 hours' WHERE number = 3",
        )
        .execute(&rig.admin)
        .await?;
        assert_eq!(code(&unsend(broker, 3).await?), (409, "unsend_too_late"));

        // The other side reports it once, taken back or not; nobody else does.
        member(&rig.admin, "sub-stranger", "합성 남").await?;
        assert_eq!(code(&report(broker, 2).await?), (422, "own_message"));
        assert_eq!(code(&report(buyer, 9).await?), (404, "no_such_message"));
        assert_eq!(
            code(&report(&rig.member("sub-stranger")?, 2).await?),
            (404, "no_such_conversation")
        );
        let (status, filed) = report(buyer, 2).await?;
        assert_eq!(status, 200, "{filed}");
        assert_eq!(report(buyer, 2).await?.1, filed);
        // With a word beside the reason or none, and not one too long.
        let third = format!("{messages}/3/report");
        let long = json!({ "reason": "other", "memo": "가".repeat(1001) });
        assert_eq!(rig.post(buyer, &third, long).await?.0, 422);

        // Staff who suspend see it as it was sent, and around it what is not taken back; each look is on record.
        let reports = "/v1/staff/conversation-reports";
        let staff = rig.staff_as("staff-1", "Operator")?;
        let agent = rig.staff_as("agent-1", "DealAgent")?;
        assert_eq!(rig.get(&agent, reports).await?.0, 403);
        let (_, waiting) = rig.get(&staff, reports).await?;
        assert_eq!(waiting["items"].as_array().map(Vec::len), Some(1), "{waiting}");
        let one = format!("{reports}/{}", filed["report_id"].as_str().ok_or("no id")?);
        let (_, case) = rig.get(&staff, &one).await?;
        assert_eq!(case["report"], waiting["items"][0]);
        assert_eq!((&case["report"]["reason"], &case["memo"]), (&json!("other"), &json!("합성 까닭")));
        assert!(!waiting.to_string().contains("합성 까닭"));
        assert_eq!(
            (&case["report"]["number"], &case["report"]["reports_of_writer"]),
            (&json!(2), &json!(1))
        );
        // What staff wrote is counted by who of them wrote it.
        sqlx::query(
            "INSERT INTO member.conversation_report \
                 (report_id, conversation_id, message_id, number, reason, reporter_member_id, side, writer_staff_id) \
             SELECT gen_random_uuid(), gen_random_uuid(), gen_random_uuid(), 1, 'other', $1, 'seeker', staff \
             FROM unnest(ARRAY['agent-8', 'agent-9', 'agent-9']) staff",
        )
        .bind(talk.buyer_id)
        .execute(&rig.admin)
        .await?;
        let (_, waiting) = rig.get(&staff, reports).await?;
        let mut counted: Vec<_> = waiting["items"]
            .as_array()
            .ok_or("no reports")?
            .iter()
            .map(|one| (one["writer_staff_id"].as_str(), one["reports_of_writer"].as_i64()))
            .collect();
        counted.sort_unstable();
        let (eight, nine) = ((Some("agent-8"), Some(1)), (Some("agent-9"), Some(2)));
        assert_eq!(counted, [(None, Some(1)), eight, nine, nine]);
        sqlx::query("DELETE FROM member.conversation_report WHERE writer_staff_id IS NOT NULL")
            .execute(&rig.admin)
            .await?;
        let shown: Vec<_> = case["messages"]
            .as_array()
            .ok_or("no messages")?
            .iter()
            .map(|one| (one["text"].clone(), one["mine"].clone(), one["unsent"].clone()))
            .collect();
        assert_eq!(
            shown,
            [
                (json!("합성 물음"), json!(true), json!(false)),
                (json!("합성 미끼"), json!(false), json!(true)),
                (json!("합성 뒤"), json!(false), json!(false)),
                (json!(""), json!(false), json!(true)),
            ]
        );
        assert_eq!(case["messages"][1]["photos"], json!([sent]));
        let large = format!("{one}/photos/{photo_id}?size=large");
        assert_eq!(rig.get(&staff, &large).await?.0, 200);
        let looks: Vec<Value> = sqlx::query_scalar(
            "SELECT after FROM member.audit_event WHERE action = 'staff.conversation_report_read' ORDER BY event_id",
        )
        .fetch_all(&rig.admin)
        .await?;
        let [case, photo] = looks.as_slice() else {
            return Err("a look is not on record".into());
        };
        let seen: BTreeSet<Uuid> = serde_json::from_value(case["member_ids"].clone())?;
        assert!(seen.len() == 2 && seen.contains(&talk.buyer_id), "whose words it shows: {seen:?}");
        assert!(seen.iter().any(|one| photo["member_id"] == json!(one)), "{photo}");

        // Thirty days after it was taken back it goes with its photos, but not while its report waits.
        let eraser = login(&rig.admin, "foundation_member_erase").await?;
        let keep = [
            ("consent_record", 1095),
            ("rejoin_check", 365),
            ("ownership_document", 30),
            ("access_record", 730),
            ("dispute_record", 1095),
        ]
        .map(|(kind, days)| (kind.to_owned(), days));
        let kept = || async {
            erasure::end_past(&eraser, rig.papers.as_ref(), &keep).await?;
            let numbers: Vec<i32> =
                sqlx::query_scalar("SELECT number FROM member.conversation_message ORDER BY number")
                    .fetch_all(&rig.admin)
                    .await?;
            TestResult::Ok((numbers, rig.papers.names(Area::Said).len()))
        };
        assert_eq!(kept().await?, (vec![1, 2, 3, 4], 2));
        sqlx::query("UPDATE member.conversation_message SET unsent_at = unsent_at - interval '31 days'")
            .execute(&rig.admin)
            .await?;
        assert_eq!(kept().await?, (vec![1, 2, 3], 2));
        let decision = format!("{one}/decision");
        let acted = || rig.post(&staff, &decision, json!({ "decision": "acted" }));
        let (status, decided) = acted().await?;
        assert_eq!((status, &decided["decision"]["decided_by"]), (200, &json!("staff-1")));
        assert_eq!(code(&acted().await?), (409, "report_decided"));
        assert_eq!(rig.get(&staff, reports).await?.1["items"], json!([]));
        assert_eq!(kept().await?, (vec![1, 3], 0));
        let (_, case) = rig.get(&staff, &one).await?;
        assert_eq!(case["messages"].as_array().map(Vec::len), Some(2));
        assert_eq!(code(&rig.get(&staff, &large).await?), (404, "no_such_photo"));

        // The report itself, which holds no words, goes by its own days.
        sqlx::query("UPDATE member.conversation_report_decision SET decided_at = now() - interval '1096 days'")
            .execute(&rig.admin)
            .await?;
        kept().await?;
        assert_eq!(code(&rig.get(&staff, &one).await?), (404, "no_such_report"));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn two_sides_agree_to_meet_and_are_reminded_and_either_calls_it_off() -> TestResult {
    run_in_production_database("talk_visits", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let (buyer, broker) = (talk.buyer.as_str(), talk.broker.as_str());
        let id = talk.begun("합성 물음").await?;
        let day = |days: i64| (Utc::now() + TimeDelta::days(days)).trunc_subsecs(0);
        let (key, first) = (Uuid::now_v7(), day(3));

        // A time that is past or too far, and no place, is none to meet at.
        for (when, place) in [(day(-1), "합성 공장"), (day(400), "합성 공장"), (first, " ")] {
            let refused = talk.proposes(buyer, &id, (when, place), key).await?;
            assert_eq!(code(&refused), (422, "visit_invalid"));
        }

        // The proposal is a message whose words are the place, written once.
        let (status, proposed) = talk.proposes(buyer, &id, (first, " 합성 공장 "), key).await?;
        assert_eq!(status, 200, "{proposed}");
        assert_eq!((&proposed["number"], &proposed["text"]), (&json!(2), &json!("합성 공장")));
        assert_eq!(
            (&proposed["visit"]["number"], &proposed["visit"]["step"]),
            (&json!(2), &json!("proposed"))
        );
        let again = talk.proposes(buyer, &id, (first, "합성 공장"), key).await?;
        assert_eq!(again.1, proposed);
        let moved = talk.proposes(buyer, &id, (day(4), "합성 공장"), key).await?;
        assert_eq!(code(&moved), (409, "message_differs"));
        assert_eq!(talk.visits(broker, &id).await?, (vec![json!([2, "proposed"])], Value::Null));

        // The other side agrees, once.
        let agree = |number: i32| format!("visits/{number}/agree");
        let cancel = |number: i32| format!("visits/{number}/cancel");
        assert_eq!(code(&talk.does(buyer, &id, &agree(2)).await?), (422, "own_visit"));
        assert_eq!(code(&talk.does(broker, &id, &agree(1)).await?), (404, "no_such_visit"));
        for _ in 0..2 {
            let (status, one) = talk.does(broker, &id, &agree(2)).await?;
            assert_eq!(status, 200, "{one}");
            assert_eq!(
                (&one["visit"]["number"], &one["visit"]["place"]),
                (&json!(2), &json!("합성 공장"))
            );
        }
        let (_, one) = rig.get(buyer, &format!("{PATH}/{id}")).await?;
        let last = &one["last_message"];
        assert_eq!(
            (&last["text"], &last["visit"]["number"], &last["visit"]["step"], &one["unread"]),
            (&json!(""), &json!(2), &json!("agreed"), &json!(1))
        );
        // What says a visit was agreed to is no words of anyone's to take back or report.
        let agreed = format!("{PATH}/{id}/messages/3");
        let unsaid = ask(&rig.app, Method::DELETE, &agreed, broker, None).await?;
        assert_eq!(code(&unsaid), (404, "no_such_message"));
        let fraud = json!({ "reason": "fraud" });
        let reported = rig.post(buyer, &format!("{agreed}/report"), fraud).await?;
        assert_eq!(code(&reported), (404, "no_such_message"));

        // Another time stands beside it until agreed to, and then instead of it.
        let (_, other) = talk.proposes(broker, &id, (day(5), "합성 정문"), Uuid::now_v7()).await?;
        assert_eq!(other["number"], 4);
        let stands = talk.visits(buyer, &id).await?;
        assert_eq!(stands.0, [json!([2, "agreed"]), json!([4, "proposed"])]);
        assert_eq!(stands.1["number"], 2);
        assert_eq!(talk.does(buyer, &id, &agree(4)).await?.0, 200);
        let stands = talk.visits(buyer, &id).await?;
        assert_eq!(stands.0, [json!([2, "changed"]), json!([4, "agreed"])]);
        assert_eq!(stands.1["place"], "합성 정문");
        assert_eq!(code(&talk.does(buyer, &id, &cancel(2)).await?), (409, "visit_over"));

        // Both are reminded a day and an hour before, once each.
        let starts_in = |hours: i32| {
            sqlx::query(
                "UPDATE member.conversation_visit SET starts_at = now() + make_interval(hours => $1, mins => -5), \
                     agreed_at = now() - interval '2 days' WHERE state = 'agreed'",
            )
            .bind(hours)
            .execute(&rig.admin)
        };
        assert_eq!(visit::remind(&rig.state.pool).await?, 0);
        for (hours, kind) in [(24, "visit_in_a_day"), (1, "visit_in_an_hour")] {
            starts_in(hours).await?;
            assert_eq!(visit::remind(&rig.state.pool).await?, 2, "{kind}");
            assert_eq!(visit::remind(&rig.state.pool).await?, 0);
            for who in [buyer, broker] {
                let (_, told) = rig.get(who, "/v1/me/notifications").await?;
                assert_eq!(told.to_string().matches(kind).count(), 1, "{told}");
            }
        }

        // Either calls it off; so do taking the proposal back and closing the conversation.
        for _ in 0..2 {
            let (status, one) = talk.does(broker, &id, &cancel(4)).await?;
            assert_eq!((status, &one["visit"]), (200, &Value::Null), "{one}");
        }
        assert_eq!(code(&talk.does(buyer, &id, &agree(4)).await?), (409, "visit_over"));
        let (_, third) = talk.proposes(buyer, &id, (day(6), "합성 후문"), Uuid::now_v7()).await?;
        assert_eq!(third["number"], 7);
        let third = format!("{PATH}/{id}/messages/7");
        assert_eq!(ask(&rig.app, Method::DELETE, &third, buyer, None).await?.0, 204);
        let (_, fourth) = talk.proposes(buyer, &id, (day(7), "합성 옆문"), Uuid::now_v7()).await?;
        assert_eq!(fourth["number"], 9);
        assert_eq!(talk.does(broker, &id, &agree(9)).await?.0, 200);
        assert_eq!(talk.does(broker, &id, "close").await?.0, 200);
        let stands = talk.visits(buyer, &id).await?;
        assert_eq!(
            stands.0,
            [
                json!([2, "changed"]),
                json!([4, "cancelled"]),
                json!([7, "cancelled"]),
                json!([9, "cancelled"]),
            ]
        );
        assert_eq!(stands.1, Value::Null);
        let shut = talk.proposes(buyer, &id, (day(8), "합성"), Uuid::now_v7()).await?;
        assert_eq!(code(&shut), (409, "conversation_closed"));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_message_shows_a_listing_the_other_side_may_open_and_answers_another() -> TestResult {
    run_in_production_database("talk_cards", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let (buyer, broker) = (talk.buyer.as_str(), talk.broker.as_str());
        let id = talk.begun("합성 물음").await?;
        let messages = format!("{PATH}/{id}/messages");
        let says = |who: &str, new: Value| {
            let (who, path) = (who.to_owned(), messages.clone());
            let key = Some(Uuid::now_v7());
            async move { written(rig, &who, (Method::POST, &path, None, key), &new).await }
        };

        // The office shows another of its listings, with a word or none; not one the buyer may not open, nor another's.
        let theirs = (talk.office, "brokerage");
        let open = rows::out(&rig.admin, theirs, "public", ("warehouse", 2)).await?;
        let shut = rows::out(&rig.admin, theirs, "private", ("warehouse", 3)).await?;
        let (status, shown) = says(broker, json!({ "text": "", "listing_id": open })).await?;
        assert_eq!(status, 200, "{shown}");
        assert_eq!(
            (&shown["listing"]["listing_id"], &shown["listing"]["category"]),
            (&json!(open), &json!("warehouse"))
        );
        for (who, listing_id) in [(broker, shut), (broker, Uuid::now_v7()), (buyer, open)] {
            let refused = says(who, json!({ "text": "합성", "listing_id": listing_id })).await?;
            assert_eq!(code(&refused), (422, "listing_not_shown"));
        }
        let (_, one) = rig.get(buyer, &format!("{PATH}/{id}")).await?;
        let last = &one["last_message"];
        assert_eq!((&last["text"], &last["listing"]), (&json!(""), &json!(true)));

        // The buyer answers it, and the office reads what was answered.
        let (_, answer) = says(buyer, json!({ "text": "합성 답", "reply_to": 2 })).await?;
        assert_eq!(answer["reply_to"]["listing"], json!(true), "{answer}");
        let long = "가".repeat(150);
        assert_eq!(talk.say(buyer, &id, &long).await?.0, 200);
        assert_eq!(says(broker, json!({ "text": "합성 둘째", "reply_to": 4 })).await?.0, 200);
        let nothing = says(broker, json!({ "text": "합성", "reply_to": 9 })).await?;
        assert_eq!(code(&nothing), (404, "no_such_message"));
        let quoted = |page: &Value| page["messages"][4]["reply_to"].clone();
        let (_, page) = rig.get(broker, &messages).await?;
        assert_eq!(
            quoted(&page),
            json!({ "number": 4, "mine": false, "text": "가".repeat(100), "photos": 0, "listing": false, "unsent": false })
        );
        // Taken back it says nothing there either, and gone it is answered by none.
        let fourth = format!("{messages}/4");
        assert_eq!(ask(&rig.app, Method::DELETE, &fourth, buyer, None).await?.0, 204);
        let (_, page) = rig.get(broker, &messages).await?;
        assert_eq!((&quoted(&page)["text"], &quoted(&page)["unsent"]), (&json!(""), &json!(true)));
        sqlx::query("DELETE FROM member.conversation_message WHERE number = 4")
            .execute(&rig.admin)
            .await?;
        let (_, page) = rig.get(broker, &messages).await?;
        assert_eq!(
            (&page["messages"][3]["number"], &page["messages"][3]["reply_to"]),
            (&json!(5), &Value::Null)
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_address_of_a_listing_the_buyer_may_no_longer_open_is_the_offices_alone() -> TestResult
{
    run_in_production_database("talk_address", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let (buyer, broker) = (talk.buyer.as_str(), talk.broker.as_str());
        let id = talk.begun("합성 물음").await?;
        let messages = format!("{PATH}/{id}/messages");
        let shown = json!({ "text": "", "listing_id": talk.listing_id });
        let new = (Method::POST, messages.as_str(), None, Some(Uuid::now_v7()));
        assert_eq!(written(rig, broker, new, &shown).await?.0, 200);

        // The address over the conversation, the one on the card, and how many conversations "예시동" finds.
        let reads = |who: &str| {
            let (who, one) = (who.to_owned(), format!("{PATH}/{id}"));
            let (messages, named) = (
                messages.clone(),
                format!("{PATH}?q=%EC%98%88%EC%8B%9C%EB%8F%99"),
            );
            async move {
                let (_, one) = rig.get(&who, &one).await?;
                let (_, page) = rig.get(&who, &messages).await?;
                let (_, found) = rig.get(&who, &named).await?;
                let card = &page["messages"][1]["listing"];
                assert_eq!(card["category"], json!("factory"), "{page}");
                TestResult::Ok((
                    one["listing"]["address"].clone(),
                    card["address"].clone(),
                    found["items"].as_array().map(Vec::len),
                ))
            }
        };
        let address = json!("예시도 예시시 예시동 1");
        let told = (address.clone(), address, Some(1));
        assert_eq!(reads(buyer).await?, told);

        sqlx::query("UPDATE listing.listing SET visibility = 'private' WHERE listing_id = $1")
            .bind(talk.listing_id)
            .execute(&rig.admin)
            .await?;
        assert_eq!(reads(buyer).await?, (Value::Null, Value::Null, Some(0)));
        assert_eq!(reads(broker).await?, told);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_conversation_is_found_by_its_name_and_a_message_by_its_words() -> TestResult {
    run_in_production_database("talk_found", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let (buyer, broker) = (talk.buyer.as_str(), talk.broker.as_str());
        let id = talk.begun("합성 Synthetic 물음").await?;

        // By the name of the other side, "합성" here, and by no word that was said.
        for (q, count) in [("%ED%95%A9%EC%84%B1", 1), ("%20", 1), ("synthetic", 0)] {
            let (_, page) = rig.get(buyer, &format!("{PATH}?q={q}")).await?;
            assert_eq!(
                page["items"].as_array().map(Vec::len),
                Some(count),
                "{q}: {page}"
            );
        }

        let found = |who: &str, q: &str| {
            let (who, path) = (who.to_owned(), format!("{PATH}/{id}/messages/search?q={q}"));
            async move {
                let (status, found) = rig.get(&who, &path).await?;
                let messages = found["messages"].as_array().ok_or("no messages")?;
                let numbers: Vec<_> = messages
                    .iter()
                    .filter_map(|one| one["number"].as_i64())
                    .collect();
                TestResult::Ok((status, numbers, found["more"].clone()))
            }
        };
        assert_eq!(talk.say(broker, &id, "합성 답 SYNTHETIC").await?.0, 200);
        assert_eq!(talk.say(buyer, &id, "합성 다른 글").await?.0, 200);
        for who in [buyer, broker] {
            assert_eq!(
                found(who, "%20synthetic%20").await?,
                (200, vec![1, 2], json!(false))
            );
            assert_eq!(found(who, "").await?, (200, vec![], json!(false)));
        }
        // What was taken back is found by no one, nor anything by who is on no side of it.
        let first = format!("{PATH}/{id}/messages/1");
        assert_eq!(
            ask(&rig.app, Method::DELETE, &first, buyer, None).await?.0,
            204
        );
        assert_eq!(found(broker, "synthetic").await?.1, [2]);
        member(&rig.admin, "sub-stranger", "합성 남").await?;
        let search = format!("{PATH}/{id}/messages/search?q=synthetic");
        let refused = rig.get(&rig.member("sub-stranger")?, &search).await?;
        assert_eq!(code(&refused), (404, "no_such_conversation"));
        // Fifty of the newest, and whether there are older.
        for _ in 0..50 {
            assert_eq!(talk.say(buyer, &id, "synthetic").await?.0, 200);
        }
        let (_, numbers, more) = found(buyer, "synthetic").await?;
        assert_eq!((numbers.len(), numbers[0], more), (50, 4, json!(true)));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_a_member_and_an_agent_often_write_is_each_ones_own() -> TestResult {
    run_in_production_database("talk_saved", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let agent = rig.agent("agent-1", "합성담당")?;
        let another = rig.agent("agent-2", "합성담당")?;
        let (mine, staffs) = ("/v1/me/saved-replies", "/v1/staff/saved-replies");
        for (path, who, other) in [
            (mine, &talk.buyer, &talk.broker),
            (staffs, &agent, &another),
        ] {
            assert_eq!(rig.get(who, path).await?, (200, json!({ "texts": [] })));
            for texts in [
                json!([" 합성 첫째 ", "합성 둘째"]),
                json!(["합성 둘째"]),
                json!([]),
            ] {
                let new = Some(json!({ "texts": texts }));
                assert_eq!(ask(&rig.app, Method::PUT, path, who, new).await?.0, 200);
                let trimmed = texts.to_string().replace(" 합성 첫째 ", "합성 첫째");
                let kept: Value = serde_json::from_str(&trimmed)?;
                assert_eq!(rig.get(who, path).await?.1["texts"], kept);
                assert_eq!(rig.get(other, path).await?.1["texts"], json!([]));
            }
            let empty = Some(json!({ "texts": [" "] }));
            assert_eq!(ask(&rig.app, Method::PUT, path, who, empty).await?.0, 422);
        }
        // A member's are sealed.
        let new = Some(json!({ "texts": ["synthetic words"] }));
        assert_eq!(
            ask(&rig.app, Method::PUT, mine, &talk.buyer, new).await?.0,
            200
        );
        let sealed: Vec<u8> = sqlx::query_scalar("SELECT texts FROM member.saved_reply")
            .fetch_one(&rig.admin)
            .await?;
        assert!(!sealed.windows(9).any(|at| at == b"synthetic"));
        assert_ne!(rig.get(&talk.broker, staffs).await?.0, 200);
        Ok(())
    })
    .await
}

/// Ends the connection each of `servers` hears the store's rings by.
async fn lose_the_store(admin: &PgPool, servers: i64) -> TestResult {
    let lost: i64 = sqlx::query_scalar(
        "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity \
         WHERE datname = current_database() AND query LIKE 'SELECT member.rung(%'",
    )
    .fetch_one(admin)
    .await?;
    assert_eq!(lost, servers);
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_pass_opens_a_members_news_once_and_signing_out_ends_what_they_have_open() -> TestResult {
    run_in_production_database("talk_passes", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        let give = |who: &str| {
            let who = who.to_owned();
            async move {
                let (status, given) = rig.post(&who, "/v1/me/stream-passes", json!({})).await?;
                assert_eq!(status, 200, "{given}");
                TestResult::Ok(given["pass"].as_str().ok_or("no pass")?.to_owned())
            }
        };
        let refused = |pass: String| async move {
            let answer = rig.get(&pass, "/v1/stream").await?;
            assert_eq!(code(&answer), (401, "signed_out"));
            TestResult::Ok(())
        };
        let (first, other) = (give(&talk.buyer).await?, give(&talk.broker).await?);
        // The buyer's screen is open on another server than the one that gave the pass and hears what they do.
        let second = Rig::on(rig.admin.clone(), rig.state.pool.clone(), |_| ()).await?;
        let mut buyer = Screen::open(&second.app, &first, "/v1/stream").await?;
        let mut broker = Screen::open(&rig.app, &other, "/v1/stream").await?;
        // Neither a pass that was used, nor one that is over, nor what is no pass opens another.
        refused(first).await?;
        refused(talk.buyer.clone()).await?;
        let late = give(&talk.buyer).await?;
        sqlx::query("UPDATE member.stream_pass SET expires_at = now()")
            .execute(&rig.admin)
            .await?;
        refused(late).await?;

        let stores = [rig, &second].map(|on| {
            let (pool, bell) = (on.state.pool.clone(), on.state.live.clone());
            tokio::spawn(follow_the_store(pool, bell))
        });
        for screen in [&mut buyer, &mut broker] {
            screen.hears("again", &json!({})).await?;
            screen.hears("again", &json!({})).await?;
        }
        let conversation = talk.begun("합성 물음").await?;
        buyer.reads(rig, &talk.buyer, &conversation).await?;
        broker.reads(rig, &talk.broker, &conversation).await?;
        for screen in [&mut buyer, &mut broker] {
            assert_eq!(screen.rung(Duration::from_secs(1)).await?, None, "once");
        }

        let unused = give(&talk.buyer).await?;
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM member.stream_pass")
            .fetch_one(&rig.admin)
            .await?;
        assert_eq!(kept, 1, "the one that was over is gone");
        let out = json!({ "sub": "sub-buyer" });
        assert_eq!(
            rig.post(GONGZZANG_SECRET, "/v1/sign-out", out).await?.0,
            204
        );
        assert_eq!(
            buyer.rung(Duration::from_secs(10)).await?.as_deref(),
            Some("event: over\ndata: {}")
        );
        refused(unused).await?;
        // Another's goes on, until they sign out too: said while the store was not heard, it is heard after.
        assert_eq!(broker.rung(Duration::from_secs(1)).await?, None);
        sqlx::query("INSERT INTO member.access_record (access_id, kind, zitadel_sub) VALUES ($1, 'logout', 'sub-broker')")
            .bind(Uuid::now_v7())
            .execute(&rig.admin)
            .await?;
        assert_eq!(broker.rung(Duration::from_secs(1)).await?, None);
        lose_the_store(&rig.admin, 2).await?;
        assert_eq!(
            broker.rung(Duration::from_secs(10)).await?.as_deref(),
            Some("event: over\ndata: {}")
        );
        for store in stores {
            store.abort();
        }
        Ok(())
    })
    .await
}

/// A screen that a server going away, or a new one, moves to another.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_screen_that_moves_to_another_server_reads_what_the_first_never_heard() -> TestResult {
    run_in_production_database("talk_moves", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        member(&rig.admin, "sub-stranger", "합성 남").await?;
        let stranger = rig.member("sub-stranger")?;
        let other = Rig::on(rig.admin.clone(), rig.state.pool.clone(), |_| ()).await?;
        let follows = |on: &Rig| {
            tokio::spawn(follow_the_store(
                on.state.pool.clone(),
                on.state.live.clone(),
            ))
        };
        let (here, there) = (follows(rig), follows(&other));
        let moved = |who: String, heard_to: String| {
            let app = other.app.clone();
            async move {
                let (_, given) = rig.post(&who, "/v1/me/stream-passes", json!({})).await?;
                let pass = given["pass"].as_str().ok_or("no pass")?;
                Screen::open(&app, pass, &format!("/v1/stream?last_event_id={heard_to}")).await
            }
        };
        let conversation = talk.begun("합성 물음").await?;
        let mut buyer = Screen::of(rig, &talk.buyer, "").await?;
        while (buyer.rung(Duration::from_secs(1)).await?).is_some() {}

        // The first hears the store no more and does not know it yet, as when their connection dies without a word.
        here.abort();
        let said = talk
            .say(&talk.broker, &conversation, "합성 놓친 글")
            .await?;
        assert_eq!(said.0, 200);
        // Long enough that a number by the clock would be past it.
        tokio::time::sleep(Duration::from_secs(11)).await;
        let mut late = Screen::of(rig, &talk.buyer, "").await?;
        late.hears("again", &json!({})).await?;
        let mut cut = Screen::of(rig, &stranger, "").await?;
        cut.hears("again", &json!({})).await?;
        let mut buyer = moved(talk.buyer.clone(), late.heard_to).await?;
        buyer.hears("again", &json!({})).await?;
        // Who missed nothing reads nothing again, there as here.
        moved(stranger, cut.heard_to)
            .await?
            .hears("still", &json!({}))
            .await?;
        there.abort();
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_change_rings_the_screens_of_both_sides_and_one_that_missed_some_is_told_which(
) -> TestResult {
    run_in_production_database("talk_rings", |admin| async move {
        let talk = Talk::new(admin).await?;
        let rig = &talk.rig;
        member(&rig.admin, "sub-stranger", "합성 남").await?;
        let stranger = rig.member("sub-stranger")?;
        let mut screens = Vec::new();
        for who in [&talk.buyer, &talk.colleague, &stranger] {
            screens.push(Screen::of(rig, who, "").await?);
        }
        let store = tokio::spawn(follow_the_store(
            rig.state.pool.clone(),
            rig.state.live.clone(),
        ));
        // Opened, and then the store is heard: each time they read everything.
        for screen in &mut screens {
            screen.hears("again", &json!({})).await?;
            screen.hears("again", &json!({})).await?;
        }
        let conversation = talk.begun("합성 물음").await?;
        let changed = json!({ "conversation_id": conversation });
        let read_path = format!("{PATH}/{conversation}/read");
        let first = format!("{PATH}/{conversation}/messages/1");
        for step in ["written", "read", "taken back"] {
            if step == "read" {
                let body = json!({ "number": 1 });
                assert_eq!(rig.post(&talk.broker, &read_path, body).await?.0, 204);
            }
            if step == "taken back" {
                let (status, _) = ask(&rig.app, Method::DELETE, &first, &talk.buyer, None).await?;
                assert_eq!(status, 204);
            }
            for (screen, who) in screens.iter_mut().zip([&talk.buyer, &talk.colleague]) {
                screen.reads(rig, who, &conversation).await?;
            }
        }
        for screen in &mut screens {
            assert_eq!(
                screen.rung(Duration::from_secs(1)).await?,
                None,
                "each change once, and the stranger none"
            );
        }

        // That one side writes is told to the other alone, and to nobody who comes back.
        for (who, hears) in [(&talk.broker, 0), (&talk.buyer, 1)] {
            assert_eq!(talk.does(who, &conversation, "typing").await?.0, 204);
            screens[hears].typed(&conversation).await?;
        }
        let refused = talk.does(&stranger, &conversation, "typing").await?;
        assert_eq!(code(&refused), (404, "no_such_conversation"));
        let mut back = Screen::of(rig, &talk.buyer, "").await?;
        back.hears("again", &json!({})).await?;
        for screen in screens.iter_mut().chain([&mut back]) {
            assert_eq!(screen.rung(Duration::from_secs(1)).await?, None);
        }
        drop(back);

        lose_the_store(&rig.admin, 1).await?;
        // What changed about when it was lost is said again, once.
        screens[0].reads(rig, &talk.buyer, &conversation).await?;
        assert_eq!(
            talk.say(&talk.broker, &conversation, "합성 답").await?.0,
            200
        );
        screens[0].reads(rig, &talk.buyer, &conversation).await?;

        // The stranger's was cut off too, and missed nothing of theirs: they read nothing again.
        let back = |heard_to: &str| format!("?last_event_id={heard_to}");
        let cut = screens.remove(2);
        let mut opened = Screen::of(rig, &stranger, &back(&cut.heard_to)).await?;
        opened.hears("still", &json!({})).await?;
        // A number nobody gave says nothing of what was heard.
        let mut opened = Screen::of(rig, &stranger, &back("none")).await?;
        opened.hears("again", &json!({})).await?;

        // One that hears for the first time says how long ago it read: nothing changed for the stranger, and one that was
        // refused for a while is told what changed meanwhile, however late it is. Of too long ago nobody knows.
        let read = |ms_ago: u32| format!("?read_ms_ago={ms_ago}");
        let mut opened = Screen::of(rig, &stranger, &read(60_000)).await?;
        opened.hears("still", &json!({})).await?;
        let mut opened = Screen::of(rig, &talk.buyer, &read(60_000)).await?;
        opened.reads(rig, &talk.buyer, &conversation).await?;
        let mut opened = Screen::of(rig, &talk.buyer, &read(600_000)).await?;
        opened.hears("again", &json!({})).await?;

        // Written while a screen was cut off, it is told of once the screen is open again.
        let cut = screens.remove(0);
        let missed = talk
            .say(&talk.broker, &conversation, "합성 놓친 글")
            .await?;
        assert_eq!(missed.0, 200);
        let mut opened = Screen::of(rig, &talk.buyer, &back(&cut.heard_to)).await?;
        opened.reads(rig, &talk.buyer, &conversation).await?;

        // One who left the office is told of what they knew by its id alone, and one who left us of nothing more.
        let mut colleague = screens.remove(0);
        while (colleague.rung(Duration::from_secs(1)).await?).is_some() {}
        rows::end(&rig.admin, talk.office, talk.colleague_id).await?;
        let broker_reads = |number: i32| {
            let body = json!({ "number": number });
            rig.post(&talk.broker, &read_path, body)
        };
        assert_eq!(broker_reads(2).await?.0, 204);
        colleague.hears("conversation", &changed).await?;
        opened.reads(rig, &talk.buyer, &conversation).await?;
        left(&rig.admin, talk.buyer_id).await?;
        assert_eq!(broker_reads(3).await?.0, 204);
        assert_eq!(
            opened.rung(Duration::from_secs(10)).await?.as_deref(),
            Some("event: over\ndata: {}")
        );
        store.abort();
        Ok(())
    })
    .await
}
