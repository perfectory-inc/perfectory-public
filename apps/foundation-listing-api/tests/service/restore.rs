//! What staff took down by mistake comes back as it was, and what the decision brought ends with it.

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::stage::{approve, land, land_but, As, Stage, ERASER, OTHER_PNU};

const REASON: &str = "다른 매물의 신고였음";

fn restore() -> Value {
    json!({ "action": "restore", "reason": REASON })
}

fn decided(report: Uuid, decision: &str, days: Option<i64>) -> Value {
    let reasons: &[&str] = if days.is_some() {
        &["wrong_price"]
    } else {
        &[]
    };
    json!({ "action": "decide_report", "report_id": report, "decision": decision, "days": days, "reasons": reasons })
}

/// What `who` reads of `listing`, but its version and when it was last written.
async fn read(stage: &Stage, who: As, listing: Uuid) -> TestResult<Value> {
    let view = if matches!(who, As::Guest) {
        ""
    } else {
        "?view=mine"
    };
    let mut read = stage
        .get(who, &format!("/v1/listings/{listing}{view}"))
        .await?
        .ok()?;
    for (part, names) in [
        ("listing", ["version", "updated_at"].as_slice()),
        ("state", &["published_version"]),
    ] {
        if let Some(part) = read[part].as_object_mut() {
            part.retain(|name, _| !names.contains(&name.as_str()));
        }
    }
    Ok(read)
}

/// The actions staff may take of `listing` now.
async fn offered(stage: &Stage, listing: Uuid) -> TestResult<Vec<String>> {
    let case = stage
        .get(As::Reviewer, &format!("/v1/staff/cases/listing/{listing}"))
        .await?
        .ok()?;
    let actions = case["actions"].as_array().ok_or("no actions")?;
    Ok(actions
        .iter()
        .filter(|one| one["refused"].is_null())
        .filter_map(|one| one["action"].as_str().map(str::to_owned))
        .collect())
}

/// Whatever was being changed, both what was out and the change are read again as they were, by all who read them.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_a_report_took_down_comes_back_as_it_was() -> TestResult {
    run_in_production_database("listing_restore", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, reporter) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        let reject = json!({ "action": "reject", "reason": "다른 땅입니다", "to_mend": ["address"] });
        for changing in ["none", "in_review", "draft", "rejected", "mended"] {
            let listing = stage.shown(owner, firm, &land()).await?;
            if changing != "none" {
                stage.edit(owner, listing, &moved).await?.ok()?;
            }
            match changing {
                "draft" => {
                    stage.step(owner, listing, "withdraw", None).await?.ok()?;
                }
                "rejected" | "mended" => {
                    stage.decide(listing, &reject, None).await?.ok()?;
                }
                _ => {}
            }
            if changing == "mended" {
                stage.edit(owner, listing, &moved).await?.ok()?;
            }
            let was = (
                read(&stage, As::Member(owner), listing).await?,
                read(&stage, As::Guest, listing).await?,
            );
            assert_eq!(stage.decide(listing, &restore(), None).await?.refused().0, 409, "nothing was taken down");

            let report = stage.report(reporter, listing, "wrong_price").await?;
            stage.decide(listing, &decided(report, "take_down", None), Some("메모")).await?.ok()?;
            assert_eq!(offered(&stage, listing).await?, ["restore"]);
            let gone = read(&stage, As::Member(owner), listing).await?;
            let told = &gone["state"]["removed"];
            assert_eq!((&told["by_report"], &told["report_reason"], &told["reason"]), (&json!(true), &json!("wrong_price"), &Value::Null));
            let said = gone.to_string();
            assert!(!said.contains(&reporter.to_string()) && !said.contains(&report.to_string()) && !said.contains("메모"));

            let no_reason = json!({ "action": "restore", "reason": " " });
            assert_eq!(stage.decide(listing, &no_reason, None).await?.refused(), (422, "bad_decision"));
            let case = stage.decide(listing, &restore(), None).await?.ok()?;
            assert_eq!(case["reports"][0]["decision"]["undone"]["reason"], REASON);
            let now = (
                read(&stage, As::Member(owner), listing).await?,
                read(&stage, As::Guest, listing).await?,
            );
            assert_eq!(now, was, "{changing}");
            assert!(!offered(&stage, listing).await?.contains(&"restore".to_owned()), "once");
        }
        let audited = stage.audited().await?;
        for action in ["listing.restore", "listing.restore_draft", "listing_report.undo"] {
            assert!(audited.iter().any(|one| one == action), "{action} is on record");
        }
        stage.keeps_no_word(&["다른 땅입니다", "메모", REASON]).await?;
        // What came back from a review is no approval to its owner.
        let news: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.review_news n JOIN listing.listing_version v USING (listing_id, version) \
             WHERE v.action LIKE 'restore%'",
        )
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(news, 0);
        Ok(())
    })
    .await
}

/// Staff who take a listing down of themselves tell its lister why. What its lister changes meanwhile stays, beside what
/// was out; one its lister had sold comes back sold.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_its_lister_did_since_or_before_is_kept() -> TestResult {
    run_in_production_database("listing_restore_kept", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, reporter) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let listing = stage.shown(owner, firm, &land()).await?;
        let was = read(&stage, As::Guest, listing).await?;
        let why = "사진이 다른 땅이에요";
        let close = json!({ "action": "close", "reason": why });
        stage
            .decide(listing, &close, Some("직원끼리"))
            .await?
            .ok()?;
        let told = read(&stage, As::Member(owner), listing).await?["state"]["removed"].take();
        assert_eq!(
            (&told["by_report"], &told["reason"]),
            (&json!(false), &json!(why))
        );
        assert!(!told.to_string().contains("직원끼리"));

        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        stage.edit(owner, listing, &moved).await?.ok()?;
        let case = stage.decide(listing, &restore(), None).await?.ok()?;
        let once = &case["removals"][0];
        assert_eq!(
            (&once["reason"], &once["note"], &once["undone"]["reason"]),
            (&json!(why), &json!("직원끼리"), &json!(REASON))
        );
        assert_eq!(read(&stage, As::Guest, listing).await?, was);
        let mine = read(&stage, As::Member(owner), listing).await?;
        assert_eq!(
            (&mine["state"]["revision"], &mine["state"]["removed"]),
            (&json!("draft"), &Value::Null)
        );
        assert_eq!(mine["listing"]["parcels"][0]["pnu"], OTHER_PNU);

        // Taken back by its own lister, there is nothing staff did.
        stage
            .step(owner, listing, "close", Some(&json!({ "reason": "sold" })))
            .await?
            .ok()?;
        assert!(offered(&stage, listing).await?.is_empty());
        assert_eq!(
            read(&stage, As::Member(owner), listing).await?["state"]["removed"],
            Value::Null
        );

        let sold = stage.shown(owner, firm, &land()).await?;
        let report = stage.report(reporter, sold, "already_traded").await?;
        stage
            .step(owner, sold, "close", Some(&json!({ "reason": "sold" })))
            .await?
            .ok()?;
        stage
            .decide(sold, &decided(report, "take_down", None), Some("메모"))
            .await?
            .ok()?;
        assert_eq!(stage.state(sold).await?.2.as_deref(), Some("reported"));
        stage.decide(sold, &restore(), None).await?.ok()?;
        assert_eq!(
            stage.state(sold).await?,
            (
                "closed".to_owned(),
                "none".to_owned(),
                Some("sold".to_owned())
            )
        );
        assert!(!stage.sees(As::Guest, sold).await?);
        stage.keeps_no_word(&[why, "직원끼리", REASON]).await?;
        Ok(())
    })
    .await
}

/// A restriction ends with the listing brought back, or alone; another's holds on. Its report leaves all the same.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_restriction_staff_took_back_holds_no_one() -> TestResult {
    run_in_production_database("listing_restore_restriction", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, reporter, other) = (stage.member().await?, stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let (listing, another) = (stage.shown(owner, firm, &land()).await?, stage.shown(owner, firm, &land()).await?);
        let waiting = stage.draft(owner, firm, &land()).await?;
        stage.step(owner, waiting, "submit", None).await?.ok()?;
        let held = (403, "posting_restricted");

        let first = stage.report(reporter, listing, "fake_listing").await?;
        let second = stage.report(other, listing, "wrong_price").await?;
        let third = stage.report(other, another, "wrong_price").await?;
        stage.decide(listing, &decided(first, "restrict", Some(7)), Some("반복")).await?.ok()?;
        stage.decide(another, &decided(third, "restrict", Some(90)), Some("반복")).await?.ok()?;
        stage.decide(listing, &decided(second, "take_down", None), Some("가격")).await?.ok()?;

        // It comes back while another restriction holds, which keeps in only what is not out yet.
        let read = stage.get(As::Reviewer, &format!("/v1/staff/cases/listing/{listing}")).await?.ok()?["fingerprint"].take();
        let case = stage.decide(listing, &restore(), None).await?.ok()?;
        assert_ne!(case["fingerprint"], read);
        assert!(stage.sees(As::Guest, listing).await?);
        // Who reported it may again, and staff read with that why it went and why it came back.
        let again = stage.report(other, listing, "wrong_price").await?;
        let seen = stage.get(As::Reviewer, &format!("/v1/staff/cases/listing/{listing}")).await?.ok()?;
        let of = |report: Uuid| seen["reports"].as_array().and_then(|all| all.iter().find(|one| one["report_id"] == json!(report)));
        assert_eq!(of(again).ok_or("no new report")?["decision"], Value::Null);
        let before = &of(second).ok_or("no earlier report")?["decision"];
        assert_eq!((&before["note"], &before["undone"]["reason"]), (&json!("가격"), &json!(REASON)));
        let once = &seen["removals"][0];
        assert_eq!(
            (&once["by_report"], &once["report_reason"], &once["reason"], &once["note"], &once["undone"]["reason"]),
            (&json!(true), &json!("wrong_price"), &Value::Null, &json!("가격"), &json!(REASON))
        );
        assert_eq!(seen["removals"].as_array().map(Vec::len), Some(1));
        assert_eq!(case["facts"]["restrictions"].as_array().map(Vec::len), Some(1), "the other's");
        assert_eq!(stage.decide(waiting, &approve(), None).await?.refused(), held);

        let lift = |report: Uuid| json!({ "action": "lift_restriction", "report_id": report, "reason": REASON });
        assert_eq!(stage.decide(another, &lift(first), None).await?.refused(), (409, "not_restricting"));
        assert_eq!(offered(&stage, another).await?, ["close", "lift_restriction"]);
        stage.decide(another, &lift(third), None).await?.ok()?;
        assert_eq!(offered(&stage, another).await?, ["close"]);
        assert_eq!(stage.decide(another, &lift(third), None).await?.refused(), (409, "not_restricting"));
        assert!(stage.sees(As::Guest, another).await?);
        stage.decide(waiting, &approve(), None).await?.ok()?;

        sqlx::query("UPDATE listing.listing_report_decision SET decided_at = now() - interval '2 days'")
            .execute(&stage.admin)
            .await?;
        let eraser = login(&stage.admin, ERASER).await?;
        let ended: i32 = sqlx::query_scalar("SELECT listing.listing_reports_past_retention(1)").fetch_one(&eraser).await?;
        assert_eq!(ended, 3);
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM listing.listing_report_undone").fetch_one(&stage.admin).await?;
        assert_eq!(kept, 0);
        Ok(())
    })
    .await
}
