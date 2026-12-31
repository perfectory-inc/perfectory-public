//! What waits for staff, on the migrated store as production's own logins: each number is the rows of its list, a member
//! of staff gets those they may open, and a mail they are done with is no longer in it.

mod shared;

use std::{collections::BTreeSet, sync::Arc};

use axum::http::Method;
use chrono::{TimeDelta, Utc};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{erasure, organization::Kind};
use serde_json::{json, Value};
use shared::{
    rows,
    service::{ask, code, left, member, Rig},
    MemoryPapers, TwoMails,
};
use sqlx::PgPool;
use uuid::Uuid;

const WAITING: &str = "/v1/staff/waiting/members";

/// Of claims, reports, papers and requests two each that wait, and beside them the ones that do not.
async fn fill(admin: &PgPool) -> TestResult {
    let load = rows::load(admin).await?;
    rows::roster_office(admin, load, "99999-2099-00001", "영업중").await?;
    let brokerage = rows::organization(admin, Kind::Brokerage, "99999-2099-00001").await?;
    rows::fee(admin, 1, (brokerage, "recipient-a")).await?;
    let terms = rows::third_party("third-party-now", "2001-01-01");
    rows::publish(admin, &json!([terms])).await?;
    let (one, other, gone, load) = (
        member(admin, "sub-1", "합성 하나").await?,
        member(admin, "sub-2", "합성 둘").await?,
        member(admin, "sub-3", "합성 셋").await?,
        member(admin, "sub-4", "합성 넷").await?,
    );
    left(admin, gone).await?;
    sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) VALUES ($1, 'load')")
        .bind(load)
        .execute(admin)
        .await?;
    let sent = rows::asked(admin, one, "power_of_attorney", 2).await?;
    for who in [one, other, gone, load] {
        sqlx::raw_sql(&format!(
            "INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, state_reason, recorded_at) VALUES
                 (gen_random_uuid(), '{who}', 'brokerage', '99999-2099-00001', 'waiting', 'named_by_two', now() - interval '3 days'),
                 (gen_random_uuid(), '{who}', 'brokerage', '99999-2099-00001', 'refused', 'named_by_two', now());",
        ))
        .execute(admin)
        .await?;
    }
    // The one paper is to be painted; the other was not read, and the claim that waits was sent with it.
    rows::paper(admin, other, "seal_certificate", Some("unread")).await?;
    rows::asked(admin, other, "title_deed", 2).await?;
    sqlx::raw_sql(&format!(
        "UPDATE member.claim SET power_of_attorney_id = '{sent}', seal_certificate_id = '{sent}'
             WHERE member_id = '{one}' AND state = 'waiting';
         INSERT INTO member.deal_request (request_id, member_id, version, purpose, conditions, status, end_reason, ended_at,
                 assigned_to, notice_version, terms_id, idempotency_key)
         SELECT gen_random_uuid(), who, 1, 'own_use', '{{}}', status, reason, CASE WHEN reason IS NOT NULL THEN now() END,
                agent, 1, 'third-party-now', gen_random_uuid()
           FROM (VALUES ('{one}'::uuid, 'received', NULL, NULL), ('{other}', 'received', NULL, NULL),
                        ('{one}', 'working', NULL, 'agent-1'), ('{one}', 'ended', 'withdrawn', NULL),
                        ('{gone}', 'received', NULL, NULL)) AS r (who, status, reason, agent);
         INSERT INTO member.conversation_report (report_id, conversation_id, message_id, number, reason, reporter_member_id,
                 side, writer_member_id)
         SELECT gen_random_uuid(), '{one}', gen_random_uuid(), n, 'other', '{one}', 'seeker', '{other}' FROM generate_series(1, 3) n;
         INSERT INTO member.conversation_report_decision (report_id, decision, decided_by)
         SELECT report_id, 'no_problem', 's1' FROM member.conversation_report WHERE number = 3;",
    ))
    .execute(admin)
    .await?;
    Ok(())
}

/// How many wait in each list the holder of `token` may open.
async fn numbers(rig: &Rig, token: &str) -> TestResult<Value> {
    let (status, told) = rig.get(token, WAITING).await?;
    assert_eq!(status, 200, "{told}");
    let queues = told["queues"].as_array().ok_or("no queues")?;
    assert!(
        queues
            .iter()
            .all(|one| one["since"].is_null() == (one["waiting"] == 0)),
        "{told}"
    );
    Ok(queues
        .iter()
        .map(|one| json!([one["queue"], one["waiting"]]))
        .collect())
}

/// The rows of `list`, a row a page, each once.
async fn paged(rig: &Rig, token: &str, list: &str, id: &str) -> TestResult<usize> {
    let mut seen = BTreeSet::new();
    let mut path = format!("{list}page_size=1");
    loop {
        let (status, page) = rig.get(token, &path).await?;
        assert_eq!(status, 200, "{list}: {page}");
        for row in page["items"].as_array().ok_or("no items")? {
            assert!(seen.insert(row[id].to_string()), "{list}: {row} twice");
        }
        let Some(next) = page["next_page_token"].as_str() else {
            return Ok(seen.len());
        };
        path = format!("{list}page_size=1&page_token={next}");
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn each_number_is_the_rows_of_its_list_and_staff_get_those_they_may_open() -> TestResult {
    run_in_production_database("member_staff_waiting", |admin| async move {
        let rig = Rig::new(admin, |state| state.mailbox = Some(Arc::new(TwoMails))).await?;
        let (papers, all, none) = (
            rig.staff("s1")?,
            rig.staff_as("s2", "Admin")?,
            rig.staff_as("s3", "synthetic-role")?,
        );
        assert_eq!(
            numbers(&rig, &papers).await?,
            json!([["claim", 0], ["document", 0]])
        );
        fill(&rig.admin).await?;

        assert_eq!(
            numbers(&rig, &none).await?,
            json!([]),
            "who may open nothing is told of nothing"
        );
        assert_eq!(
            numbers(&rig, &papers).await?,
            json!([["claim", 2], ["document", 2]])
        );
        assert_eq!(
            numbers(&rig, &all).await?,
            json!([
                ["conversation_report", 2],
                ["deal_request", 2],
                ["inquiry", 2]
            ])
        );
        for (token, list, id) in [
            (&papers, "/v1/staff/claims?", "claim_id"),
            (&papers, "/v1/staff/documents?", "document_id"),
            (&all, "/v1/staff/conversation-reports?", "report_id"),
            (
                &all,
                "/v1/staff/deal-requests?assigned=nobody&",
                "request_id",
            ),
        ] {
            assert_eq!(paged(&rig, token, list, id).await?, 2, "{list}");
        }
        let (_, told) = rig.get(&papers, WAITING).await?;
        let since = told["queues"][0]["since"].as_str().ok_or("since no time")?;
        assert!(
            since.parse::<chrono::DateTime<Utc>>()? < Utc::now() - TimeDelta::days(2),
            "{told}"
        );
        let member = rig.member("sub-1")?;
        assert_eq!(
            rig.get(&member, WAITING).await?.0,
            401,
            "a member is no staff"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_mail_staff_are_done_with_leaves_the_number_and_its_line_goes_with_the_mail() -> TestResult
{
    run_in_production_database("member_inquiry_done", |admin| async move {
        let rig = Rig::new(admin, |state| state.mailbox = Some(Arc::new(TwoMails))).await?;
        let staff = rig.staff_as("s1", "Operator")?;
        let say = |id: &'static str, done: bool| {
            let (app, staff) = (&rig.app, &staff);
            async move {
                let path = format!("/v1/staff/inquiries/{id}/done");
                ask(app, Method::PUT, &path, staff, Some(json!({ "done": done }))).await
            }
        };
        let waits = || async {
            let (_, told) = rig.get(&staff, "/v1/staff/inquiries?show=waiting").await?;
            let listed: Vec<Value> = told["inquiries"].as_array().ok_or("no mails")?.iter()
                .map(|mail| mail["inquiry_id"].clone()).collect();
            let numbers = numbers(&rig, &staff).await?;
            assert_eq!(numbers[1], json!(["inquiry", listed.len()]), "{numbers}");
            TestResult::Ok(json!(listed))
        };
        assert_eq!(waits().await?, json!(["b", "a"]));
        assert_eq!(code(&say("gone", true).await?), (404, "no_such_inquiry"));
        let (status, done) = say("a", true).await?;
        assert_eq!((status, &done["done_by_staff_id"]), (200, &json!("s1")), "{done}");
        // Said again it changes nothing.
        assert_eq!(say("a", true).await?.1, done);
        assert_eq!(waits().await?, json!(["b"]));
        let (_, every) = rig.get(&staff, "/v1/staff/inquiries").await?;
        assert_eq!((&every["inquiries"][1]["done_at"], &every["inquiries"][0]["done_at"]), (&done["done_at"], &json!(null)));
        assert_eq!(rig.get(&staff, "/v1/staff/inquiries/a").await?.1["done_at"], done["done_at"]);
        assert_eq!(say("a", false).await?, (200, json!({ "done_at": null, "done_by_staff_id": null })));
        assert_eq!(waits().await?, json!(["b", "a"]));
        let said: Vec<(String, Value)> = sqlx::query_as(
            "SELECT object_id, after->'done' FROM audit.event WHERE action = 'inquiry.done' ORDER BY event_id",
        )
        .fetch_all(&rig.admin)
        .await?;
        assert_eq!(said, [("a".to_owned(), json!(true)), ("a".to_owned(), json!(false))]);

        // The mail's days are over, and with the mail go the lines of it.
        let recent = Uuid::now_v7().to_string();
        sqlx::query("INSERT INTO member.inquiry_done (inquiry_id, received_at, done, staff_id) VALUES ($1, now(), true, 's1')")
            .bind(&recent)
            .execute(&rig.admin)
            .await?;
        let keep = [("consent_record", 1095), ("rejoin_check", 365), ("ownership_document", 30), ("access_record", 730), ("dispute_record", 1095)]
            .map(|(kind, days)| (kind.to_owned(), days));
        let eraser = login(&rig.admin, "foundation_member_erase").await?;
        erasure::end_past(&eraser, &MemoryPapers::default(), &keep).await?;
        let lines: Vec<String> = sqlx::query_scalar("SELECT inquiry_id FROM member.inquiry_done").fetch_all(&rig.admin).await?;
        assert_eq!(lines, [recent]);
        Ok(())
    })
    .await
}
