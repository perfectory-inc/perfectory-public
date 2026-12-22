//! The member flow probe's listings: shown to no one, and its reviewer and members touch no other.

use super::*;
use foundation_listing_api::photo::shown_photos;

/// The member service's answer that `token` is `member`, the member flow probe's.
async fn probe(server: &MockServer, token: &str, member: Uuid) {
    Mock::given(method("GET"))
        .and(path("/v1/members/me/id"))
        .and(with_header(
            "authorization",
            format!("Bearer {token}").as_str(),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "member_id": member, "probe": true })),
        )
        .mount(server)
        .await;
}

// One story, read top to bottom: the member flow probe lists, reports and takes down while no one else sees any of it,
// and its reviewer and its members touch no customer's listing.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_probes_listing_is_seen_by_no_one_and_a_probe_touches_no_other() -> TestResult<()> {
    run_in_disposable_database("listing_probe", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO listing.audit_writer (source, writer_role) VALUES ('listing', session_user)")
            .execute(&pool)
            .await?;
        let issuer = issuer().await;
        let (customer, lister, reporter) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let customer_token = token(&issuer.uri(), "customer-sub", &[])?;
        let lister_token = token(&issuer.uri(), "probe-lister-sub", &[])?;
        let reporter_token = token(&issuer.uri(), "probe-reporter-sub", &[])?;
        let staff_token = token(&issuer.uri(), "staff-sub", &["Operator"])?;
        let checker_token = token(&issuer.uri(), "probe-reviewer-sub", &["ListingProbe"])?;
        let members = members(&[(customer_token.as_str(), customer)], Uuid::now_v7(), &[]).await;
        probe(&members, &lister_token, lister).await;
        probe(&members, &reporter_token, reporter).await;
        let (firm, probes_firm) = (Uuid::now_v7(), Uuid::now_v7());
        represents(&members, firm, customer).await;
        represents(&members, probes_firm, lister).await;
        // The customer is shown the quiet lots too.
        businesses(&members, &customer_token, &[firm]).await;
        offices(&members, &customer_token, &[]).await;
        let app = app(pool.clone(), &issuer, &members)?;
        let (customer_t, lister_t, reporter_t, staff_t, checker_t) = (
            Some(customer_token.as_str()),
            Some(lister_token.as_str()),
            Some(reporter_token.as_str()),
            Some(staff_token.as_str()),
            Some(checker_token.as_str()),
        );
        let fake = json!({ "reason": "fake_listing" });
        let decision = json!({ "decision": "take_down", "note": "synthetic" });

        // A listing of each, in review; a request that says it is a probe's, or not, changes nothing.
        let mut ids = Vec::new();
        let photo = format!("media/listing-photo/sha256/{}.png", "a".repeat(64));
        for (who, business) in [(customer_t, firm), (lister_t, probes_firm)] {
            let direct = format!("/v1/listings?business_id={business}");
            let mut listing = fields();
            if business == probes_firm {
                listing["photos"] = json!([photo]);
            }
            let (_, _, draft) = ask(&app, Method::POST, &direct, who, None, Some(&listing)).await?;
            let one = format!("/v1/listings/{}", draft["listing_id"].as_str().ok_or("no id")?);
            assert_eq!(ask(&app, Method::POST, &format!("{one}:submit"), who, Some("\"1\""), None).await?.0, StatusCode::OK);
            ids.push(one);
        }
        let (theirs, probes) = (ids[0].clone(), ids[1].clone());
        let marked: Vec<Uuid> = sqlx::query_scalar("SELECT listing_id FROM listing.probe_listing").fetch_all(&pool).await?;
        assert_eq!(marked.iter().map(|id| format!("/v1/listings/{id}")).collect::<Vec<_>>(), std::slice::from_ref(&probes));

        // Staff find the customer's alone waiting, the probe's reviewer the probe's alone.
        for (who, waiting) in [(staff_t, &theirs), (checker_t, &probes)] {
            let (_, _, queue) = ask(&app, Method::GET, "/v1/review/listings", who, None, None).await?;
            let found = queue["listings"].as_array().ok_or("no queue")?;
            assert_eq!(found.len(), 1);
            assert!(waiting.ends_with(found[0]["listing_id"].as_str().ok_or("no id")?));
        }

        // The customer's listing is 403 to the probe's reviewer whatever it asks: read, contacts, publish, reject.
        let review = |one: &str| one.replace("/v1/listings", "/v1/review/listings");
        for uri in [review(&theirs), format!("{theirs}/newest")] {
            assert_eq!(ask(&app, Method::GET, &uri, checker_t, None, None).await?.0, StatusCode::FORBIDDEN, "{uri}");
        }
        let because = json!({ "reason": "synthetic" });
        for action in ["publish", "reject", "close"] {
            let uri = format!("{theirs}:{action}");
            assert_eq!(ask(&app, Method::POST, &uri, checker_t, Some("\"2\""), Some(&because)).await?.0, StatusCode::FORBIDDEN, "{uri}");
        }
        assert_eq!(ask(&app, Method::POST, &format!("{theirs}:publish"), staff_t, Some("\"2\""), None).await?.0, StatusCode::OK);
        assert_eq!(ask(&app, Method::GET, &review(&probes), checker_t, None, None).await?.0, StatusCode::OK);
        assert_eq!(ask(&app, Method::POST, &format!("{probes}:publish"), checker_t, Some("\"2\""), None).await?.0, StatusCode::OK);

        // Published, the probe's is in no list, count, tile or read of anyone: a visitor, a member, the other probe.
        for who in [None, customer_t, reporter_t] {
            let (_, _, list) = ask(&app, Method::GET, "/v1/listings", who, None, None).await?;
            assert_eq!(list["listings"].as_array().map(Vec::len), Some(1));
            assert_eq!(list["number_matched"].as_i64(), Some(1));
            assert_eq!(ask(&app, Method::GET, &probes, who, None, None).await?.0, StatusCode::NOT_FOUND);
        }
        let kept: Option<String> = sqlx::query_scalar(
            "SELECT visibility FROM listing.shown_listing WHERE '/v1/listings/' || listing_id = $1",
        )
        .bind(&probes)
        .fetch_optional(&pool)
        .await?;
        assert_eq!(kept.as_deref(), Some("probe"));
        // Its photo alone answers at its address, which the probe knows, until the listing closes.
        assert_eq!(shown_photos(&pool, None).await?.into_iter().collect::<Vec<_>>(), [photo]);

        // A probe's report of the customer's listing, and a customer's of the probe's, are of no listing.
        assert_eq!(ask(&app, Method::POST, &format!("{theirs}/reports"), reporter_t, None, Some(&fake)).await?.0, StatusCode::NOT_FOUND);
        assert_eq!(ask(&app, Method::POST, &format!("{probes}/reports"), customer_t, None, Some(&fake)).await?.0, StatusCode::NOT_FOUND);
        // A day's reports bind a member, not the probe, which walks after every deploy.
        sqlx::query(
            "INSERT INTO listing.listing_report (report_id, listing_id, listing_version, reporter_member_id, reason) \
             SELECT gen_random_uuid(), split_part($1, '/', 4)::uuid, 3, $2, 'fake_listing' FROM generate_series(1, 10)",
        )
        .bind(&theirs)
        .bind(reporter)
        .execute(&pool)
        .await?;
        let (filed, _, report) = ask(&app, Method::POST, &format!("{probes}/reports"), reporter_t, None, Some(&fake)).await?;
        assert_eq!(filed, StatusCode::CREATED);
        let report = report["report_id"].as_str().ok_or("no report id")?.to_owned();

        // The report waits for the probe's reviewer, not for staff, whose decision takes the listing down.
        for (who, waiting) in [(staff_t, 10), (checker_t, 1)] {
            let (_, _, queue) = ask(&app, Method::GET, "/v1/review/reports", who, None, None).await?;
            assert_eq!(queue["reports"].as_array().map(Vec::len), Some(waiting));
        }
        let customers: Uuid = theirs.rsplit('/').next().ok_or("no id")?.parse()?;
        let real = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO listing.listing_report (report_id, listing_id, listing_version, reporter_member_id, reason) \
             VALUES ($1, $2, 3, $3, 'fake_listing')",
        )
        .bind(real)
        .bind(customers)
        .bind(Uuid::now_v7())
        .execute(&pool)
        .await?;
        let real = format!("/v1/review/reports/{real}");
        assert_eq!(ask(&app, Method::GET, &real, checker_t, None, None).await?.0, StatusCode::FORBIDDEN);
        assert_eq!(ask(&app, Method::POST, &format!("{real}:decide"), checker_t, None, Some(&decision)).await?.0, StatusCode::FORBIDDEN);
        let decide = format!("/v1/review/reports/{report}:decide");
        let (decided, _, taken) = ask(&app, Method::POST, &decide, checker_t, None, Some(&decision)).await?;
        assert_eq!((decided, taken["listing"]["status"].as_str()), (StatusCode::OK, Some("closed")));
        assert!(shown_photos(&pool, None).await?.is_empty());

        // The customer's listing stands as staff published it.
        let (_, _, theirs) = ask(&app, Method::GET, &theirs, None, None, None).await?;
        assert_eq!((theirs["status"].as_str(), theirs["version"].as_i64()), (Some("published"), Some(3)));
        Ok(())
    })
    .await
}
