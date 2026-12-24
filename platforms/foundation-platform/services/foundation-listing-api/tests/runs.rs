//! The daily runs on the listing store, each as its own login: the erasure run closes a leaving member's open listings
//! once, audited by ids alone, and removes what is past its period; the daily hold pauses a stopped office's listings.
//! No login of the listing side rewrites or deletes a version, or reads a person.

mod support;

use axum::http::{Method, StatusCode};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::{
    append_in,
    erase::{erase_owners, photos_past_retention, Erased, EXPIRES, REPORTS_EXPIRE},
    hold::{count_for_move, hold, listers, Holding, Listers},
    schema,
    write::Lifecycle,
    Contract,
};
use serde_json::{json, Value};
use support::{acts, app_without_writes, ask, fields, ERASER, LISTING, SEEDED};
use uuid::Uuid;

/// The login production gives the daily hold.
const HOLDER: &str = "foundation_listing_holder";

/// The erasure run's `--keep`: the contract's `listing_advertisement` and `dispute_record` days.
fn keep() -> Vec<(String, u16)> {
    vec![(EXPIRES.to_owned(), 183), (REPORTS_EXPIRE.to_owned(), 1095)]
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_closed_past_its_period_leaves_with_its_events() -> TestResult<()> {
    run_in_production_database("listing_past_retention", |admin| async move {
        let pool = login(&admin, ERASER).await?;
        let contract = Contract::load()?;
        let lifecycle = Lifecycle::from_contract(&schema()?)?;
        let mut ids = Vec::new();
        let photo = |hex: char| format!("media/listing-photo/sha256/{}.jpg", hex.to_string().repeat(64));
        // Closed 200 days ago, closed today, open 200 days ago: only the first is past its period. It shares a photo
        // with the second, which keeps that one.
        for (status, age_days, photos) in [
            ("closed", 200, vec![photo('a'), photo('b')]),
            ("closed", 0, vec![photo('b')]),
            ("published", 200, vec![]),
        ] {
            let id = Uuid::now_v7();
            let now = json!(chrono::Utc::now());
            let mut listing = fields();
            listing["listing_id"] = json!(id);
            listing["version"] = json!(1);
            listing["status"] = json!(status);
            listing["updated_at"] = now.clone();
            listing["published_at"] = now;
            listing["photos"] = json!(photos);
            assert!(append_in(&mut *admin.acquire().await?, &contract, &listing, Some(Uuid::now_v7()), None, None, None, false, &SEEDED).await?);
            sqlx::query("UPDATE listing.listing_version SET recorded_at = now() - make_interval(days => $2) WHERE listing_id = $1")
                .bind(id)
                .bind(age_days)
                .execute(&admin)
                .await?;
            ids.push(id);
        }

        assert_eq!(photos_past_retention(&pool, &keep()).await?, vec![photo('a')], "the shared photo stays");
        let erased = erase_owners(&pool, &contract, &lifecycle, &[], &keep()).await?;
        assert_eq!(erased, Erased { listings_expired: 1, ..Erased::default() });
        assert_eq!(photos_past_retention(&pool, &keep()).await?, Vec::<String>::new());
        let left: Vec<Uuid> = sqlx::query_scalar("SELECT DISTINCT listing_id FROM listing.listing_version ORDER BY listing_id")
            .fetch_all(&admin)
            .await?;
        assert_eq!(left, ids[1..].to_vec());
        let events: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT (payload->>'listing_id')::uuid FROM listing.outbox_event WHERE type = $1 ORDER BY 1",
        )
        .bind(foundation_listing_api::VERSION_APPENDED)
        .fetch_all(&admin)
        .await?;
        assert_eq!(events, ids[1..].to_vec(), "its events go with it");
        let again = erase_owners(&pool, &contract, &lifecycle, &[], &keep()).await?;
        assert_eq!(again.listings_expired, 0);
        Ok(())
    })
    .await
}

// One story, read top to bottom.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_stopped_offices_listings_pause_and_show_again_when_it_opens() -> TestResult<()> {
    run_in_production_database("listing_hold", |admin| async move {
        let pool = login(&admin, HOLDER).await?;
        let contract = Contract::load()?;
        let lifecycle = Lifecycle::from_contract(&schema()?)?;
        let (office, firm, broker, owner) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        acts(&admin, broker, Some(office)).await?;
        acts(&admin, owner, None).await?;
        let mut ids = Vec::new();
        for (by, brokerage, business, status) in [
            (broker, Some(office), None, "published"),
            (owner, None, Some(firm), "published"),
            (broker, Some(office), None, "draft"),
            (owner, None, Some(firm), "in_review"),
            (owner, None, Some(firm), "rejected"),
        ] {
            let id = Uuid::now_v7();
            let now = json!(chrono::Utc::now());
            let mut listing = fields();
            listing["listing_id"] = json!(id);
            listing["version"] = json!(1);
            listing["status"] = json!(status);
            listing["updated_at"] = now.clone();
            listing["published_at"] = now;
            assert!(
                append_in(
                    &mut *admin.acquire().await?,
                    &contract,
                    &listing,
                    Some(by),
                    brokerage,
                    business,
                    None,
                    false,
                    &SEEDED
                )
                .await?
            );
            ids.push(id);
        }
        assert_eq!(
            listers(&pool).await?,
            Listers {
                brokerages: vec![office],
                businesses: vec![firm]
            }
        );
        assert!(
            hold(&pool, &contract, &lifecycle, &[office], &[], &[office])
                .await
                .is_err(),
            "stopped and open at once"
        );
        assert!(
            hold(&pool, &contract, &lifecycle, &[office], &[office], &[])
                .await
                .is_err(),
            "stopped and closed at once"
        );
        let app = app_without_writes(login(&admin, LISTING).await?)?;
        let (paused, other) = (
            format!("/v1/listings/{}", ids[0]),
            format!("/v1/listings/{}", ids[1]),
        );

        // The stopped office's listing pauses and is shown to no one; the open business's stays; again changes nothing.
        assert_eq!(
            hold(&pool, &contract, &lifecycle, &[office], &[], &[firm]).await?,
            Holding {
                paused: 1,
                ..Holding::default()
            }
        );
        assert_eq!(
            hold(&pool, &contract, &lifecycle, &[office], &[], &[firm]).await?,
            Holding::default()
        );
        assert_eq!(
            ask(&app, Method::GET, &paused, None, None, None).await?.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            ask(&app, Method::GET, &other, None, None, None).await?.0,
            StatusCode::OK
        );
        assert_eq!(
            listers(&pool).await?,
            Listers {
                brokerages: vec![office],
                businesses: vec![firm]
            },
            "a paused one too"
        );

        // What the move of the versions would find, as the hold's own login: a paused listing is published after, and
        // one the old service's staff listed has no office, no owner and the old service's own ownership mark.
        sqlx::query(
            r#"INSERT INTO listing.listing_version (listing_id, version, status, updated_at, contract, attributes)
               VALUES ($1, 1, 'published', now(), 'old', '{"listing_source": "admin", "real_ownership_verified": true}')"#,
        )
        .bind(Uuid::now_v7())
        .execute(&admin)
        .await?;
        assert_eq!(
            count_for_move(&pool).await?,
            json!({ "versions": 7, "cannot_move": 0, "published_now": 2, "paused_now": 1,
                    "published_or_paused_after": 3, "published_without_organization_or_owner": 1,
                    "published_without_organization_with_owner": 0, "published_without_organization_by_admin": 1,
                    "ownership_marks_from_import": 1, "ownership_marks_from_import_being_edited": 0 })
        );

        // Open again, it is published again.
        assert_eq!(
            hold(&pool, &contract, &lifecycle, &[], &[], &[office, firm]).await?,
            Holding {
                resumed: 1,
                ..Holding::default()
            }
        );
        assert_eq!(
            ask(&app, Method::GET, &paused, None, None, None).await?.0,
            StatusCode::OK
        );

        // Closed for good, their listings close whatever their status, once, and opening again brings neither back.
        hold(&pool, &contract, &lifecycle, &[office], &[], &[firm]).await?;
        assert_eq!(
            hold(&pool, &contract, &lifecycle, &[], &[office, firm], &[]).await?,
            Holding { closed: 5, ..Holding::default() }
        );
        assert_eq!(
            hold(&pool, &contract, &lifecycle, &[], &[office, firm], &[]).await?,
            Holding::default()
        );
        assert_eq!(
            hold(&pool, &contract, &lifecycle, &[], &[], &[office, firm]).await?,
            Holding::default()
        );
        for listing in [&paused, &other] {
            assert_eq!(ask(&app, Method::GET, listing, None, None, None).await?.0, StatusCode::NOT_FOUND);
        }
        let told: Vec<String> = sqlx::query_scalar(
            "SELECT payload->>'status' FROM listing.outbox_event WHERE payload->>'status' = 'closed'",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(told.len(), 5, "the member service hears of each close: a paper's days start at it");
        let actions: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM listing.audit_event WHERE source = 'standing' ORDER BY event_id",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(actions[..3], ["listing.pause", "listing.resume", "listing.pause"]);
        assert_eq!(actions[3..], ["listing.wind_up"; 5]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn erasure_closes_a_leaving_members_listings_hands_their_offices_over_once_and_audits_ids_only(
) -> TestResult<()> {
    run_in_production_database("listing_erase_owner", |admin| async move {
        let pool = login(&admin, ERASER).await?;
        let contract = Contract::load()?;
        let lifecycle = Lifecycle::from_contract(&schema()?)?;
        let (leaving, staying, office) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        acts(&admin, staying, Some(office)).await?;
        let mut ids = Vec::new();
        // Written under an older contract: the closed version keeps it.
        let older = format!("{}#older", contract.id);
        for (owner, status, brokerage) in [
            (leaving, "draft", None),
            (leaving, "published", None),
            (leaving, "closed", None),
            (staying, "draft", None),
            (leaving, "published", Some(office)),
        ] {
            let id = Uuid::now_v7();
            let now = json!(chrono::Utc::now());
            let mut listing = fields();
            listing["listing_id"] = json!(id);
            listing["version"] = json!(1);
            listing["status"] = json!(status);
            listing["updated_at"] = now.clone();
            if status != "draft" {
                listing["published_at"] = now;
            }
            assert!(append_in(&mut *admin.acquire().await?, &contract, &listing, Some(owner), brokerage, None, Some(&older), false, &SEEDED).await?);
            ids.push(id);
        }

        // The leaving member's open listings close and their office's is handed over to the office, still published;
        // the closed one and the other member's stay; a second run changes nothing.
        let erased = erase_owners(&pool, &contract, &lifecycle, &[leaving, leaving], &keep()).await?;
        assert_eq!(
            erased,
            Erased { owners: 1, listings_closed: 2, listings_handed_over: 1, already_closed: 1, ..Erased::default() }
        );
        let again = erase_owners(&pool, &contract, &lifecycle, &[leaving], &keep()).await?;
        assert_eq!(again, Erased { owners: 1, listings_closed: 0, already_closed: 3, ..Erased::default() });
        let kept: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.listing_version WHERE status = 'closed' AND version = 2 AND contract = $1",
        )
        .bind(&older)
        .fetch_one(&admin)
        .await?;
        assert_eq!(kept, 2, "a closed version keeps its listing's contract");
        let newest: Vec<(Uuid, String, i32, Option<Uuid>)> = sqlx::query_as(
            "SELECT listing_id, status, version, owner_member_id FROM listing.listing_current ORDER BY listing_id",
        )
        .fetch_all(&admin)
        .await?;
        let statuses = [
            ("closed", 2, Some(leaving)),
            ("closed", 2, Some(leaving)),
            ("closed", 1, Some(leaving)),
            ("draft", 1, Some(staying)),
            ("published", 2, None),
        ];
        let expected: Vec<_> = ids
            .iter()
            .zip(statuses)
            .map(|(id, (status, version, owner))| (*id, status.to_owned(), version, owner))
            .collect();
        assert_eq!(newest, expected);
        let (_, _, published) = ask(&app_without_writes(login(&admin, LISTING).await?)?, Method::GET, &format!("/v1/listings/{}", ids[1]), None, None, None).await?;
        assert_eq!(published, Value::Null, "a closed listing is shown to no one");
        let (_, _, handed) = ask(&app_without_writes(login(&admin, LISTING).await?)?, Method::GET, &format!("/v1/listings/{}", ids[4]), None, None, None).await?;
        assert_eq!(handed["version"].as_i64(), Some(2), "a handed-over listing stays shown");

        // Each close and hand-over is one audit event of source erasure naming its listing by id, with versions and
        // statuses only.
        let events: Vec<(String, String, String, Value, Value)> = sqlx::query_as(
            "SELECT action, actor_kind, object_id, before, after FROM listing.audit_event WHERE source = 'erasure' ORDER BY event_id",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(events.len(), 3);
        for (action, kind, object, before, after) in &events {
            let erased = if *object == ids[4].to_string() { "listing.hand_over" } else { "listing.erase" };
            assert_eq!((action.as_str(), kind.as_str()), (erased, "system"));
            assert!([ids[0], ids[1], ids[4]].iter().any(|id| id.to_string() == *object));
            let keys = |value: &Value| value.as_object().map(|map| map.keys().cloned().collect::<Vec<_>>());
            assert_eq!(keys(before), Some(vec!["status".to_owned(), "version".to_owned()]));
            assert_eq!(
                keys(after),
                Some(["brokerage_id", "business_id", "status", "version", "written_as", "written_by"].map(str::to_owned).to_vec())
            );
            // The system writes it: no member, nothing but ids.
            assert_eq!((&after["written_by"], &after["written_as"]), (&Value::Null, &json!("system")));
        }
        let closes: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.outbox_event WHERE type = $1 AND payload->>'status' = 'closed' AND (payload->>'version')::int = 2",
        )
        .bind(foundation_listing_api::VERSION_APPENDED)
        .fetch_one(&admin)
        .await?;
        assert_eq!(closes, 2);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn no_listing_role_rewrites_or_deletes_a_version_or_reads_a_person() -> TestResult<()> {
    run_in_production_database("listing_refused", |admin| async move {
        for role in [LISTING, ERASER, HOLDER] {
            let pool = login(&admin, role).await?;
            for statement in [
                "UPDATE listing.listing_version SET status = 'draft'",
                "DELETE FROM listing.listing_version",
                "DELETE FROM listing.outbox_event",
                "DELETE FROM listing.audit_event",
                "DELETE FROM listing.listing_report",
                "UPDATE listing.photo_upload SET asked_at = now()",
                "DELETE FROM listing.photo_upload",
                "SELECT FROM member.contact_version",
                "SELECT FROM member.identity_verification",
            ] {
                let refused = sqlx::query(statement).execute(&pool).await;
                let code = refused
                    .as_ref()
                    .err()
                    .and_then(|error| error.as_database_error()?.code());
                assert_eq!(
                    code.as_deref(),
                    Some("42501"),
                    "{role}: {statement}: {refused:?}"
                );
            }
        }
        Ok(())
    })
    .await
}
