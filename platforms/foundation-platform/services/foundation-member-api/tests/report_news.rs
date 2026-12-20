//! A report's decision, read from the listing service's report events alone, tells its reporter and, unless it
//! dismisses, the listing's owner; never who reported, never one who left, and a second look adds none.

use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::tell_decided_reports;
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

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

/// One report decision event of the listing service, as its decide writes it (the fields the member service reads).
async fn report_decided(
    pool: &PgPool,
    decision: &str,
    reporter: Uuid,
    owner: Option<Uuid>,
) -> TestResult {
    sqlx::query(
        "INSERT INTO listing.outbox_event (event_id, type, payload) VALUES ($1, 'listing_report.decided.v1', \
         jsonb_build_object('report_id', $2::uuid, 'listing_id', $3::text, 'decision', $4::text, \
         'reporter_member_id', $5::uuid, 'owner_member_id', $6::uuid))",
    )
    .bind(Uuid::now_v7())
    .bind(Uuid::now_v7())
    .bind(format!("l-{decision}"))
    .bind(decision)
    .bind(reporter)
    .bind(owner)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_reports_decision_tells_its_reporter_and_unless_dismissed_the_listings_owner(
) -> TestResult {
    run_in_disposable_database("member_report_news", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let reporter = member(&pool, "synthetic-sub-reporter", false).await?;
        let owner = member(&pool, "synthetic-sub-owner", false).await?;
        let left = member(&pool, "synthetic-sub-left", true).await?;
        for decision in ["dismiss", "take_down", "warn", "restrict"] {
            report_decided(&pool, decision, reporter, Some(owner)).await?;
        }
        // An owner who left, and a listing that named no owner, tell only the reporter.
        report_decided(&pool, "take_down", reporter, Some(left)).await?;
        report_decided(&pool, "warn", reporter, None).await?;

        assert_eq!(tell_decided_reports(&pool).await?, 9);
        assert_eq!(tell_decided_reports(&pool).await?, 0, "a second look adds none");
        let told = |member: Uuid| {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, (String, String, Option<Uuid>)>(
                    "SELECT kind, target_id, actor_member_id FROM member.notification WHERE member_id = $1 \
                     ORDER BY kind, target_id",
                )
                .bind(member)
                .fetch_all(&pool)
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
        Ok(())
    })
    .await
}
