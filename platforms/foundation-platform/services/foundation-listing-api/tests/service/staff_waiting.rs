//! What waits for staff of the listings: each number is the rows of its list, and staff get those they may open.

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use serde_json::{json, Value};

use crate::stage::{land, As, Stage};

const WAITING: &str = "/v1/staff/waiting/listings";
const LISTINGS: &str = "/v1/staff/listings";

/// How many wait in each list `who` may open.
async fn numbers(stage: &Stage, who: As) -> TestResult<Value> {
    let told = stage.get(who, WAITING).await?.ok()?;
    let queues = told["queues"].as_array().ok_or("no queues")?;
    Ok(queues
        .iter()
        .map(|one| json!([one["queue"], one["waiting"]]))
        .collect())
}

/// The value at `id` of each row of `list`, a row a page, in its order.
async fn paged(stage: &Stage, list: &str, id: &str) -> TestResult<Vec<Value>> {
    let mut rows = Vec::new();
    let mut path = format!("{list}?page_size=1");
    loop {
        let page = stage.get(As::Reviewer, &path).await?.ok()?;
        rows.extend(page.pointer(&format!("/items/0{id}")).cloned());
        let Some(next) = page["next_page_token"].as_str() else {
            return Ok(rows);
        };
        path = format!("{list}?page_size=1&page_token={next}");
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn each_number_is_the_rows_of_its_list_and_a_listing_waits_since_it_was_sent() -> TestResult {
    run_in_production_database("listing_staff_waiting", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, partner, reporter) =
            (stage.member().await?, stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner, partner]).await?;
        let stopped = stage.business(&[owner]).await?;
        assert_eq!(numbers(&stage, As::Reviewer).await?, json!([["listing_review", 0], ["listing_report", 0]]));

        // Two wait, the first handed to another since; one was taken back, and one is of a business that stopped.
        let mut sent = Vec::new();
        for lister in [firm, firm, firm, stopped] {
            let listing = stage.draft(owner, lister, &land()).await?;
            stage.step(owner, listing, "submit", None).await?.ok()?;
            sent.push(listing);
        }
        let (first, second) = (sent[0], sent[1]);
        stage.step(owner, sent[2], "withdraw", None).await?.ok()?;
        stage.stands(stopped, "paused").await?;
        let hand_over = format!("/v1/organizations/{firm}/listing-hand-overs");
        let to_partner = json!({ "to": partner, "listing_ids": [first] });
        stage.post(As::Member(owner), &hand_over, &to_partner).await?.ok()?;
        // Of two reports one is decided.
        let mut reports = Vec::new();
        for _ in 0..2 {
            let shown = stage.shown(owner, firm, &land()).await?;
            reports.push((shown, stage.report(reporter, shown, "fake_listing").await?));
        }
        let (gone, decided) = reports[1];
        let take_down = json!({ "action": "decide_report", "report_id": decided, "decision": "take_down" });
        stage.decide(gone, &take_down, Some("없는 매물")).await?.ok()?;

        assert_eq!(numbers(&stage, As::Reviewer).await?, json!([["listing_review", 2], ["listing_report", 1]]));
        assert_eq!(paged(&stage, LISTINGS, "/listing/listing_id").await?, [json!(first), json!(second)]);
        assert_eq!(paged(&stage, "/v1/staff/reports", "/report_id").await?, [json!(reports[0].1)]);
        let since: DateTime<Utc> = sqlx::query_scalar(
            "SELECT min(recorded_at) FROM listing.listing_version WHERE listing_id = $1 AND revision = 'in_review'",
        )
        .bind(first)
        .fetch_one(&stage.admin)
        .await?;
        let told = stage.get(As::Reviewer, WAITING).await?.ok()?;
        assert_eq!(told["queues"][0]["since"], json!(since), "not since it was handed over");
        assert_eq!(numbers(&stage, As::Agent).await?, json!([]), "who may open neither is told of neither");
        assert_eq!(stage.get(As::Member(owner), WAITING).await?.status, StatusCode::UNAUTHORIZED);

        // The list goes on after a row that was decided on meanwhile.
        let page = stage.get(As::Reviewer, &format!("{LISTINGS}?page_size=1")).await?.ok()?;
        let next = page["next_page_token"].as_str().ok_or("no next page")?;
        let reject = json!({ "action": "reject", "reason": "다른 땅" });
        stage.decide(first, &reject, None).await?.ok()?;
        let rest = stage.get(As::Reviewer, &format!("{LISTINGS}?page_token={next}")).await?;
        assert_eq!(rest.listed(), [second]);

        // The morning's letter asks as the code server's login.
        let code_server = login(&stage.admin, "foundation_operator_requests").await?;
        let counted: Vec<(String, i64)> =
            sqlx::query_as("SELECT queue, waiting FROM listing.staff_waiting_counts() ORDER BY queue")
                .fetch_all(&code_server)
                .await?;
        assert_eq!(counted, [("listing_report".to_owned(), 1), ("listing_review".to_owned(), 1)]);
        Ok(())
    })
    .await
}
