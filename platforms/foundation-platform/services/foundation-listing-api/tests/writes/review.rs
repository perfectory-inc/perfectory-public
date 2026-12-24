//! What review decides: a listing closes whatever its newest version waits for, a reviewer publishes nothing its lister
//! may not post now, and only what every owner of the title deed staff opened agreed to.

use axum::{
    http::{Method, StatusCode},
    Router,
};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use serde_json::json;
use uuid::Uuid;
use wiremock::{
    matchers::{method, path, path_regex},
    Mock, MockServer, ResponseTemplate,
};

use super::{
    acts, agreed, app, ask, fields, issuer, members, represents, title_deeds, token, LISTING,
};

/// What the public shows is taken down whatever its newest version waits for, and what was never published is given up
/// the same way: neither its owner's edit nor a review keeps a listing out of reach.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_closes_whatever_its_newest_version_waits_for() -> TestResult<()> {
    run_in_production_database("listing_close", |admin| async move {
        let pool = login(&admin, LISTING).await?;
        let issuer = issuer().await;
        let (owner, reporter, firm) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        acts(&admin, owner, None).await?;
        let owner_token = token(&issuer.uri(), "owner-sub", &[])?;
        let reporter_token = token(&issuer.uri(), "reporter-sub", &[])?;
        let reviewer_token = token(&issuer.uri(), "reviewer-sub", &["Operator"])?;
        let members =
            members(&[(owner_token.as_str(), owner), (reporter_token.as_str(), reporter)], Uuid::now_v7(), &[]).await;
        represents(&members, firm, owner).await;
        let app = app(pool.clone(), &issuer, &members)?;
        let (owner_t, reporter_t, reviewer_t) =
            (Some(owner_token.as_str()), Some(reporter_token.as_str()), Some(reviewer_token.as_str()));
        let act = |one: &str, action: &str, token, version: i64| {
            let (app, uri, body) = (app.clone(), format!("{one}:{action}"), (action == "publish").then(agreed));
            async move { ask(&app, Method::POST, &uri, token, Some(&format!("\"{version}\"")), body.as_ref()).await }
        };
        let reject = json!({ "reason": "등기부가 다른 땅입니다" });
        let mut moved = fields();
        moved["primary_pnu"] = json!("9999910100100020000");
        moved["assets"][0]["pnu"] = json!("9999910100100020000");

        // Each waits with an older version still shown: in review again, rejected, and a draft after the rejection.
        for (waiting, steps) in [("in_review", 1), ("rejected", 2), ("draft", 3)] {
            let (_, _, draft) =
                ask(&app, Method::POST, &format!("/v1/listings?business_id={firm}"), owner_t, None, Some(&fields())).await?;
            let one = format!("/v1/listings/{}", draft["listing_id"].as_str().ok_or("no id")?);
            assert_eq!(act(&one, "submit", owner_t, 1).await?.0, StatusCode::OK);
            assert_eq!(act(&one, "publish", reviewer_t, 2).await?.0, StatusCode::OK);
            let mut newest = json!({});
            for step in 0..steps {
                newest = match step {
                    1 => ask(&app, Method::POST, &format!("{one}:reject"), reviewer_t, Some("\"4\""), Some(&reject)).await?.2,
                    _ => ask(&app, Method::PUT, &one, owner_t, Some(&format!("\"{}\"", 3 + step)), Some(&moved)).await?.2,
                };
            }
            assert_eq!(newest["status"].as_str(), Some(waiting));
            assert_eq!(ask(&app, Method::GET, &one, None, None, None).await?.0, StatusCode::OK, "{waiting}: still shown");

            let (_, _, report) = ask(&app, Method::POST, &format!("{one}/reports"), reporter_t, None,
                Some(&json!({ "reason": "fake_listing" }))).await?;
            let decide = format!("/v1/review/reports/{}:decide", report["report_id"].as_str().ok_or("no report id")?);
            let (decided, _, taken) = ask(&app, Method::POST, &decide, reviewer_t, None,
                Some(&json!({ "decision": "take_down", "note": "없는 매물" }))).await?;
            assert_eq!((decided, taken["listing"]["status"].as_str()), (StatusCode::OK, Some("closed")), "{waiting}");
            assert_eq!(ask(&app, Method::GET, &one, None, None, None).await?.0, StatusCode::NOT_FOUND, "{waiting}: gone");
            let version = taken["listing"]["version"].as_i64().ok_or("no version")?;
            let (status, _, said) =
                ask(&app, Method::PUT, &one, owner_t, Some(&format!("\"{version}\"")), Some(&moved)).await?;
            assert_eq!((status, said["reason"].as_str()), (StatusCode::FORBIDDEN, Some("taken_down")), "{waiting}: stays down");
        }
        let closed: Vec<bool> = sqlx::query_scalar(
            "SELECT (payload->>'listing_closed')::boolean FROM listing.outbox_event WHERE type = 'listing_report.decided.v1'",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(closed, [true, true, true]);
        let told_from: Vec<(String, String)> = sqlx::query_as(
            "SELECT DISTINCT payload->>'reason', payload->>'business_id' FROM listing.outbox_event WHERE type = 'listing_report.decided.v1'",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(told_from, [("fake_listing".to_owned(), firm.to_string())]);

        // Its owner gives up a draft, a listing waiting for its first review and a rejected one; none was ever shown.
        for (waiting, version) in [("draft", 1), ("in_review", 2), ("rejected", 3)] {
            let (_, _, draft) =
                ask(&app, Method::POST, &format!("/v1/listings?business_id={firm}"), owner_t, None, Some(&fields())).await?;
            let one = format!("/v1/listings/{}", draft["listing_id"].as_str().ok_or("no id")?);
            if version > 1 {
                assert_eq!(act(&one, "submit", owner_t, 1).await?.0, StatusCode::OK);
            }
            if version > 2 {
                assert_eq!(
                    ask(&app, Method::POST, &format!("{one}:reject"), reviewer_t, Some("\"2\""), Some(&reject)).await?.0,
                    StatusCode::OK
                );
            }
            assert_eq!(act(&one, "close", reporter_t, version).await?.0, StatusCode::NOT_FOUND, "a stranger's");
            let (status, _, given_up) = act(&one, "close", owner_t, version).await?;
            assert_eq!((status, given_up["status"].as_str()), (StatusCode::OK, Some("closed")), "{waiting}");
            assert_eq!(ask(&app, Method::GET, &one, None, None, None).await?.0, StatusCode::NOT_FOUND);
            // What its owner closed, its owner lists again; a decision on a report of it ends that.
            let (status, _, again) =
                ask(&app, Method::PUT, &one, owner_t, Some(&format!("\"{}\"", version + 1)), Some(&fields())).await?;
            assert_eq!((status, again["status"].as_str()), (StatusCode::OK, Some("draft")), "{waiting}: listed again");
            assert_eq!(act(&one, "close", owner_t, version + 2).await?.0, StatusCode::OK);
        }
        let (_, _, public) = ask(&app, Method::GET, "/v1/listings", None, None, None).await?;
        assert_eq!(public["listings"].as_array().map(Vec::len), Some(0));
        let (_, _, queue) = ask(&app, Method::GET, "/v1/review/listings", reviewer_t, None, None).await?;
        assert_eq!(queue["listings"].as_array().map(Vec::len), Some(0), "nothing given up waits for a reviewer");
        Ok(())
    })
    .await
}

/// A reviewer's word does not go around a restriction or a stopped business: the listing's owner, office and business
/// are asked again as it is published, not the reviewer.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_review_publishes_nothing_of_a_restricted_owner_or_a_business_that_stopped(
) -> TestResult<()> {
    run_in_production_database("listing_review_standing", |admin| async move {
        let pool = login(&admin, LISTING).await?;
        let issuer = issuer().await;
        let (owner, reporter, firm, resting) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        acts(&admin, owner, None).await?;
        let owner_token = token(&issuer.uri(), "owner-sub", &[])?;
        let reporter_token = token(&issuer.uri(), "reporter-sub", &[])?;
        let reviewer_token = token(&issuer.uri(), "reviewer-sub", &["Operator"])?;
        let members = members(
            &[
                (owner_token.as_str(), owner),
                (reporter_token.as_str(), reporter),
            ],
            Uuid::now_v7(),
            &[],
        )
        .await;
        for business in [firm, resting] {
            represents(&members, business, owner).await;
        }
        let app = app(pool.clone(), &issuer, &members)?;
        let (owner_t, reporter_t, reviewer_t) = (
            Some(owner_token.as_str()),
            Some(reporter_token.as_str()),
            Some(reviewer_token.as_str()),
        );
        let mut submitted = Vec::new();
        for business in [firm, firm, resting] {
            let (_, _, draft) = ask(
                &app,
                Method::POST,
                &format!("/v1/listings?business_id={business}"),
                owner_t,
                None,
                Some(&fields()),
            )
            .await?;
            let one = format!(
                "/v1/listings/{}",
                draft["listing_id"].as_str().ok_or("no id")?
            );
            assert_eq!(
                ask(
                    &app,
                    Method::POST,
                    &format!("{one}:submit"),
                    owner_t,
                    Some("\"1\""),
                    None
                )
                .await?
                .0,
                StatusCode::OK
            );
            submitted.push(one);
        }
        let publish = |one: &str| {
            let (app, uri, token) = (
                app.clone(),
                format!("{one}:publish"),
                reviewer_token.clone(),
            );
            async move {
                ask(
                    &app,
                    Method::POST,
                    &uri,
                    Some(token.as_str()),
                    Some("\"2\""),
                    Some(&agreed()),
                )
                .await
            }
        };
        assert_eq!(publish(&submitted[0]).await?.0, StatusCode::OK);

        // The business stopped after it submitted.
        Mock::given(method("GET"))
            .and(path(format!("/v1/members/{owner}/memberships/{resting}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "kind": "business", "role": "representative", "standing": "paused",
                "representative_member_ids": [owner] })))
            .with_priority(1)
            .mount(&members)
            .await;
        let (refused, _, why) = publish(&submitted[2]).await?;
        assert_eq!(
            (refused, why["reason"].as_str()),
            (StatusCode::FORBIDDEN, Some("business_suspended"))
        );

        // The owner was restricted after they submitted.
        let (_, _, report) = ask(
            &app,
            Method::POST,
            &format!("{}/reports", submitted[0]),
            reporter_t,
            None,
            Some(&json!({ "reason": "wrong_price" })),
        )
        .await?;
        let decide = format!(
            "/v1/review/reports/{}:decide",
            report["report_id"].as_str().ok_or("no report id")?
        );
        assert_eq!(
            ask(
                &app,
                Method::POST,
                &decide,
                reviewer_t,
                None,
                Some(&json!({ "decision": "restrict", "note": "반복 위반", "days": 7 }))
            )
            .await?
            .0,
            StatusCode::OK
        );
        let (refused, _, why) = publish(&submitted[1]).await?;
        assert_eq!(
            (refused, why["reason"].as_str()),
            (StatusCode::FORBIDDEN, Some("posting_restricted"))
        );
        assert!(why["until"].is_string());
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.listing_current WHERE status = 'in_review'",
        )
        .fetch_one(&admin)
        .await?;
        assert_eq!(waiting, 2, "both wait as they were");
        Ok(())
    })
    .await
}

/// Publishing and rejecting the listing `one` are both refused while a paper of it is not painted.
async fn nothing_is_decided_unpainted(
    app: &Router,
    members: &MockServer,
    one: &str,
    reviewer_t: Option<&str>,
) -> TestResult {
    Mock::given(method("GET"))
        .and(path_regex("/ownership/opened$"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "title_deed": true, "unpainted": true, "owners": 1,
                                       "powers_of_attorney": [], "seal_certificates": [] })),
        )
        .with_priority(1)
        .up_to_n_times(2)
        .mount(members)
        .await;
    for (action, body) in [
        ("publish", None),
        ("reject", Some(json!({ "reason": "합성" }))),
    ] {
        let (status, _, said) = ask(
            app,
            Method::POST,
            &format!("{one}:{action}"),
            reviewer_t,
            Some("\"2\""),
            body.as_ref(),
        )
        .await?;
        assert_eq!(
            (status, said["reason"].as_str()),
            (StatusCode::CONFLICT, Some("paper_unpainted")),
            "{action}"
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One review, read top to bottom.
#[allow(clippy::too_many_lines)]
async fn a_direct_listing_is_published_only_when_every_owner_of_its_opened_title_deed_agreed(
) -> TestResult {
    run_in_production_database("listing_ownership", |admin| async move {
        let pool = login(&admin, LISTING).await?;
        let (owner, firm) = (Uuid::now_v7(), Uuid::now_v7());
        let issuer = issuer().await;
        let (owner_token, reviewer_token) = (
            token(&issuer.uri(), "owner-sub", &[])?,
            token(&issuer.uri(), "reviewer-sub", &["Operator"])?,
        );
        let members = members(&[(&owner_token, owner)], Uuid::now_v7(), &[]).await;
        represents(&members, firm, owner).await;
        let app = app(pool.clone(), &issuer, &members)?;
        let (owner_t, reviewer_t) = (Some(owner_token.as_str()), Some(reviewer_token.as_str()));
        for opened in [true, false] {
            if !opened {
                title_deeds(&members, (false, false), 2).await;
            }
            let (_, _, draft) = ask(
                &app,
                Method::POST,
                &format!("/v1/listings?business_id={firm}"),
                owner_t,
                None,
                Some(&fields()),
            )
            .await?;
            let one = format!(
                "/v1/listings/{}",
                draft["listing_id"].as_str().ok_or("no id")?
            );
            let (_, _, waiting) = ask(
                &app,
                Method::POST,
                &format!("{one}:submit"),
                owner_t,
                Some("\"1\""),
                None,
            )
            .await?;
            nothing_is_decided_unpainted(&app, &members, &one, reviewer_t).await?;
            let publish = |body: serde_json::Value| {
                let (app, uri) = (app.clone(), format!("{one}:publish"));
                async move {
                    ask(
                        &app,
                        Method::POST,
                        &uri,
                        reviewer_t,
                        Some("\"2\""),
                        Some(&body),
                    )
                    .await
                }
            };
            let refused = |answer: &(StatusCode, Option<String>, serde_json::Value)| {
                (answer.0, answer.2["reason"].as_str().map(str::to_owned))
            };
            let because = |why: &str| (StatusCode::CONFLICT, Some(why.to_owned()));
            if opened {
                // One owner the reviewer names no word of, then the lister's own.
                assert_eq!(
                    refused(&publish(json!({})).await?),
                    because("owner_uncovered")
                );
                let (status, _, shown) = publish(agreed()).await?;
                assert_eq!(
                    (status, &shown["real_ownership_verified"]),
                    (StatusCode::OK, &json!(true))
                );
                let said: serde_json::Value = sqlx::query_scalar(
                    "SELECT after FROM listing.audit_event WHERE action = 'listing.publish'",
                )
                .fetch_one(&admin)
                .await?;
                assert_eq!(said["owners"], json!(["self"]));
            } else {
                assert_eq!(
                    refused(&publish(agreed()).await?),
                    because("title_deed_unopened")
                );
            }
            // Asked of the version under review: a look before it was sent there is none of it.
            let since: chrono::DateTime<chrono::Utc> =
                serde_json::from_value(waiting["updated_at"].clone())?;
            let asked = members
                .received_requests()
                .await
                .ok_or("no requests kept")?;
            let asked = asked
                .iter()
                .rfind(|ask| ask.url.path().ends_with("/ownership/opened"))
                .ok_or("not asked")?;
            let given = asked
                .url
                .query_pairs()
                .find(|(name, _)| name == "since")
                .ok_or("no since")?
                .1
                .into_owned();
            // The store rounds the answer's nanoseconds to the microsecond.
            let apart = given.parse::<chrono::DateTime<chrono::Utc>>()? - since;
            assert!(apart.abs() <= chrono::TimeDelta::microseconds(1), "{apart}");
        }
        Ok(())
    })
    .await
}
