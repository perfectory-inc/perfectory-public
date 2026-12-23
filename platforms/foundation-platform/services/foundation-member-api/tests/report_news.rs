//! What a member hears of listings. A review tells its owner. A report's decision, read from the report decision events in the member service's inbox alone, tells its reporter and, unless it
//! dismisses, the listing's owner, each what came of it; never who reported, never one who left, and a second look adds none. A listing with
//! no owner who is still a member tells its office's 대표, or with none its longest-standing 소속 공인중개사, never an
//! 중개보조원.

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{schema, tell_decided_reports, tell_reviewed_listings, Queries};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

/// A synthetic member with a contact of placeholder bytes, left when `left`.
async fn member(pool: &PgPool, sub: &str, left: bool) -> TestResult<Uuid> {
    let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup)
         VALUES ($1, 1, $2, $3, $3, $3, 'lookup:01000000000')",
    )
    .bind(contact_id)
    .bind(member_id)
    .bind(b"sealed".to_vec())
    .execute(pool)
    .await?;
    for (version, left_at) in [(1, false), (2, true)]
        .into_iter()
        .filter(|(_, l)| !*l || left)
    {
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at)
             VALUES ($1, $2, 'person', $3, CASE WHEN $4 THEN now() END)",
        )
        .bind(member_id)
        .bind(version)
        .bind(contact_id)
        .bind(left_at)
        .execute(pool)
        .await?;
    }
    Ok(member_id)
}

/// One report decision event in the member service's inbox, as the outbox relay delivers it.
async fn report_decided(
    pool: &PgPool,
    decision: &str,
    reporter: Uuid,
    owner: Option<Uuid>,
    office: Option<Uuid>,
) -> TestResult {
    sqlx::query(
        "INSERT INTO member.listing_report_event \
         (event_id, report_id, listing_id, decision, reporter_member_id, owner_member_id, brokerage_id, listing_closed, \
          reason, restrict_until, occurred_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $4 = 'take_down', 'wrong_price', \
             CASE WHEN $4 = 'restrict' THEN '2099-01-01T00:00:00Z'::timestamptz END, now())",
    )
    .bind(Uuid::now_v7())
    .bind(Uuid::now_v7())
    .bind(format!("l-{decision}"))
    .bind(decision)
    .bind(reporter)
    .bind(owner)
    .bind(office)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_reports_decision_tells_its_reporter_and_unless_dismissed_the_listings_owner(
) -> TestResult {
    run_in_production_database("member_report_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let reporter = member(&admin, "synthetic-sub-reporter", false).await?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let left = member(&admin, "synthetic-sub-left", true).await?;
        for decision in ["dismiss", "take_down", "warn", "restrict"] {
            report_decided(&admin, decision, reporter, Some(owner), None).await?;
        }
        // An owner who left, and a listing that named no owner, tell only the reporter.
        report_decided(&admin, "take_down", reporter, Some(left), None).await?;
        report_decided(&admin, "warn", reporter, None, None).await?;

        assert_eq!(tell_decided_reports(&pool).await?, 9);
        assert_eq!(tell_decided_reports(&pool).await?, 0, "a second look adds none");
        let told = |member: Uuid| {
            let admin = admin.clone();
            async move {
                sqlx::query_as::<_, (String, String, Option<Uuid>)>(
                    "SELECT kind, target_id, actor_member_id FROM member.notification WHERE member_id = $1 \
                     ORDER BY kind, target_id",
                )
                .bind(member)
                .fetch_all(&admin)
                .await
            }
        };
        assert_eq!(told(reporter).await?.len(), 6, "the reporter hears every decision");
        assert!(told(reporter).await?.iter().all(|(kind, _, actor)| kind == "listing_report_decided" && actor.is_none()));
        let to_owner: Vec<(String, String, Option<Uuid>)> = told(owner).await?;
        assert_eq!(
            to_owner,
            vec![
                ("listing_taken_down".to_owned(), "l-take_down".to_owned(), None),
                ("listing_warned".to_owned(), "l-warn".to_owned(), None),
                ("posting_restricted".to_owned(), "l-restrict".to_owned(), None),
            ],
            "never a dismissal, never who reported"
        );
        assert!(told(left).await?.is_empty());
        // Each hears what came of it: the reporter the outcome, the owner why and until when.
        let details = |member: Uuid| {
            let admin = admin.clone();
            async move {
                sqlx::query_scalar::<_, serde_json::Value>(
                    "SELECT jsonb_object_agg(target_id, detail) FROM member.notification WHERE member_id = $1",
                )
                .bind(member)
                .fetch_one(&admin)
                .await
            }
        };
        assert_eq!(
            details(reporter).await?,
            json!({"l-dismiss": {"outcome": "no_problem"}, "l-take_down": {"outcome": "taken_down"},
                   "l-warn": {"outcome": "acted"}, "l-restrict": {"outcome": "acted"}})
        );
        let heard = details(owner).await?;
        assert_eq!(heard["l-take_down"], json!({"reason": "wrong_price"}));
        assert_eq!(heard["l-warn"], json!({"reason": "wrong_price"}));
        assert!(heard["l-restrict"]["until"].as_str().is_some_and(|until| until.starts_with("2099-01-01")));

        // A take-down that found the listing closed already took nothing down: only its reporter hears of it.
        report_decided(&admin, "take_down", reporter, Some(owner), None).await?;
        sqlx::query("UPDATE member.listing_report_event SET listing_closed = false WHERE event_id = (SELECT max(event_id::text)::uuid FROM member.listing_report_event)")
            .execute(&admin)
            .await?;
        assert_eq!(tell_decided_reports(&pool).await?, 1);
        assert_eq!(told(owner).await?.len(), 3);
        let already_down: i64 = sqlx::query_scalar("SELECT count(*) FROM member.notification WHERE detail->>'outcome' = 'already_down'")
            .fetch_one(&admin)
            .await?;
        assert_eq!(already_down, 1);
        Ok(())
    })
    .await
}

/// An office of `staff`, each joining in turn with their role, all active.
async fn office(pool: &PgPool, registration_no: &str, staff: &[(Uuid, &str)]) -> TestResult<Uuid> {
    let brokerage_id = Uuid::now_v7();
    sqlx::query("INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, '99999', $2)")
        .bind(brokerage_id)
        .bind(registration_no)
        .execute(pool)
        .await?;
    for (member_id, role) in staff {
        sqlx::query(
            "INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active, pending, \
             verified_by, staff_subject, staff_evidence) VALUES ($1, $2, 1, $3, true, false, 'staff', 'staff-sub', '합성')",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .bind(role)
        .execute(pool)
        .await?;
    }
    Ok(brokerage_id)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_decision_on_a_listing_with_no_owner_tells_its_offices_representative_or_longest_broker(
) -> TestResult {
    run_in_production_database("member_report_news_office", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let reporter = member(&admin, "synthetic-sub-reporter", false).await?;
        let left = member(&admin, "synthetic-sub-left", true).await?;
        let mut people = Vec::new();
        for n in 0..7 {
            people.push(member(&admin, &format!("synthetic-sub-staff-{n}"), false).await?);
        }
        let [older_broker, representative, assistant, first_broker, second_broker, lone_assistant, stayed]: [Uuid; 7] =
            people.try_into().map_err(|_| "seven staff")?;
        let with_representative = office(
            &admin,
            "99999-2026-00001",
            &[(older_broker, "broker"), (representative, "representative"), (assistant, "assistant")],
        )
        .await?;
        let brokers_only =
            office(&admin, "99999-2026-00002", &[(assistant, "assistant"), (first_broker, "broker"), (second_broker, "broker")]).await?;
        let assistants_only = office(&admin, "99999-2026-00003", &[(lone_assistant, "assistant")]).await?;
        // A 대표 who left the platform is passed over for the broker.
        let rep_left = office(&admin, "99999-2026-00004", &[(left, "representative"), (stayed, "broker")]).await?;

        report_decided(&admin, "warn", reporter, None, Some(with_representative)).await?;
        report_decided(&admin, "take_down", reporter, Some(left), Some(brokers_only)).await?;
        report_decided(&admin, "restrict", reporter, None, Some(assistants_only)).await?;
        sqlx::query("UPDATE member.listing_report_event SET listing_id = 'l-assistants-only' WHERE listing_id = 'l-restrict'")
            .execute(&admin)
            .await?;
        report_decided(&admin, "restrict", reporter, None, Some(rep_left)).await?;

        // The reporter hears all four; a restriction holds the whole office, so its 중개보조원 hears that one too.
        assert_eq!(tell_decided_reports(&pool).await?, 8);
        assert_eq!(tell_decided_reports(&pool).await?, 0, "a second look adds none");
        let told: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT member_id, kind, target_id FROM member.notification WHERE member_id <> $1 ORDER BY target_id",
        )
        .bind(reporter)
        .fetch_all(&admin)
        .await?;
        assert_eq!(
            told,
            vec![
                (lone_assistant, "posting_restricted".to_owned(), "l-assistants-only".to_owned()),
                (stayed, "posting_restricted".to_owned(), "l-restrict".to_owned()),
                (first_broker, "listing_taken_down".to_owned(), "l-take_down".to_owned()),
                (representative, "listing_warned".to_owned(), "l-warn".to_owned()),
            ]
        );
        Ok(())
    })
    .await
}

/// One version event of the listing service, as the outbox relay delivers it to the member service's inbox.
async fn listing_event(
    pool: &PgPool,
    listing_id: &str,
    version: i32,
    status: &str,
    owner: Uuid,
) -> TestResult {
    sqlx::query(
        "INSERT INTO member.listing_event (event_id, listing_id, version, status, owner_member_id, visibility, occurred_at) \
         VALUES ($1, $2, $3, $4, $5, 'private', now())",
    )
    .bind(Uuid::now_v7())
    .bind(listing_id)
    .bind(version)
    .bind(status)
    .bind(owner)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listings_owner_hears_its_review_from_its_version_events_and_no_interest() -> TestResult {
    run_in_production_database("member_listing_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let fan = member(&admin, "synthetic-sub-fan", false).await?;
        let left = member(&admin, "synthetic-sub-left", true).await?;
        let (approved, rejected, edited, gone) = ("l-approved", "l-rejected", "l-edited", "l-gone");
        for (listing, owner, last) in [
            (approved, owner, "published"),
            (rejected, owner, "rejected"),
            (gone, left, "published"),
        ] {
            listing_event(&admin, listing, 1, "draft", owner).await?;
            listing_event(&admin, listing, 2, "in_review", owner).await?;
            listing_event(&admin, listing, 3, last, owner).await?;
        }
        // A published listing edited and rejected again: the version before stays shown.
        for (version, status) in [(4, "draft"), (5, "in_review"), (6, "rejected")] {
            listing_event(&admin, approved, version, status, owner).await?;
        }
        // Published, then closed by its owner: no review in between, nothing to tell of the closing.
        listing_event(&admin, edited, 1, "published", owner).await?;
        listing_event(&admin, edited, 2, "closed", owner).await?;

        assert_eq!(tell_reviewed_listings(&pool).await?, 3);
        assert_eq!(
            tell_reviewed_listings(&pool).await?,
            0,
            "a second look adds none"
        );
        let told: Vec<(String, String, serde_json::Value)> = sqlx::query_as(
            "SELECT kind, target_id, detail FROM member.notification WHERE member_id = $1 ORDER BY kind, target_id",
        )
        .bind(owner)
        .fetch_all(&admin)
        .await?;
        assert_eq!(
            told,
            vec![
                (
                    "listing_approved".to_owned(),
                    approved.to_owned(),
                    json!({"visibility": "private"})
                ),
                (
                    "listing_rejected".to_owned(),
                    approved.to_owned(),
                    json!({"still_shown": true})
                ),
                (
                    "listing_rejected".to_owned(),
                    rejected.to_owned(),
                    json!({"still_shown": false})
                )
            ]
        );

        // An interest tells no one: who is interested, or how many, is never the owner's to hear (owner 2026-12-02).
        queries
            .take_interest(&pool, fan, "listing", approved)
            .await?;
        let notifications: i64 = sqlx::query_scalar("SELECT count(*) FROM member.notification")
            .fetch_one(&admin)
            .await?;
        assert_eq!(notifications, 3);
        Ok(())
    })
    .await
}
