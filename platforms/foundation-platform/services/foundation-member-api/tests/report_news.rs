//! A report's decision, read from the report decision events in the member service's inbox alone, tells its reporter and, unless it
//! dismisses, the listing's owner; never who reported, never one who left, and a second look adds none. A listing with
//! no owner who is still a member tells its office's 대표, or with none its longest-standing 소속 공인중개사, never an
//! 중개보조원.

use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::{synthetic, tell_decided_reports};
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
         (event_id, report_id, listing_id, decision, reporter_member_id, owner_member_id, brokerage_id, occurred_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now())",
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
    run_in_disposable_database("member_report_news", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let reporter = member(&pool, "synthetic-sub-reporter", false).await?;
        let owner = member(&pool, "synthetic-sub-owner", false).await?;
        let left = member(&pool, "synthetic-sub-left", true).await?;
        for decision in ["dismiss", "take_down", "warn", "restrict"] {
            report_decided(&pool, decision, reporter, Some(owner), None).await?;
        }
        // An owner who left, and a listing that named no owner, tell only the reporter.
        report_decided(&pool, "take_down", reporter, Some(left), None).await?;
        report_decided(&pool, "warn", reporter, None, None).await?;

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
    run_in_disposable_database("member_report_news_office", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let reporter = member(&pool, "synthetic-sub-reporter", false).await?;
        let left = member(&pool, "synthetic-sub-left", true).await?;
        let mut people = Vec::new();
        for n in 0..7 {
            people.push(member(&pool, &format!("synthetic-sub-staff-{n}"), false).await?);
        }
        let [older_broker, representative, assistant, first_broker, second_broker, lone_assistant, stayed]: [Uuid; 7] =
            people.try_into().map_err(|_| "seven staff")?;
        let with_representative = office(
            &pool,
            "99999-2026-00001",
            &[(older_broker, "broker"), (representative, "representative"), (assistant, "assistant")],
        )
        .await?;
        let brokers_only =
            office(&pool, "99999-2026-00002", &[(assistant, "assistant"), (first_broker, "broker"), (second_broker, "broker")]).await?;
        let assistants_only = office(&pool, "99999-2026-00003", &[(lone_assistant, "assistant")]).await?;
        // A 대표 who left the platform is passed over for the broker.
        let rep_left = office(&pool, "99999-2026-00004", &[(left, "representative"), (stayed, "broker")]).await?;

        report_decided(&pool, "warn", reporter, None, Some(with_representative)).await?;
        report_decided(&pool, "take_down", reporter, Some(left), Some(brokers_only)).await?;
        report_decided(&pool, "restrict", reporter, None, Some(assistants_only)).await?;
        sqlx::query("UPDATE member.listing_report_event SET listing_id = 'l-assistants-only' WHERE listing_id = 'l-restrict'")
            .execute(&pool)
            .await?;
        report_decided(&pool, "restrict", reporter, None, Some(rep_left)).await?;

        // The reporter hears all four; three offices have someone to tell.
        assert_eq!(tell_decided_reports(&pool).await?, 7);
        let told: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT member_id, kind, target_id FROM member.notification WHERE member_id <> $1 ORDER BY target_id",
        )
        .bind(reporter)
        .fetch_all(&pool)
        .await?;
        assert_eq!(
            told,
            vec![
                (stayed, "posting_restricted".to_owned(), "l-restrict".to_owned()),
                (first_broker, "listing_taken_down".to_owned(), "l-take_down".to_owned()),
                (representative, "listing_warned".to_owned(), "l-warn".to_owned()),
            ]
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_flow_probes_members_hear_their_news_and_share_one_business_no_one_is_asked_about(
) -> TestResult {
    run_in_disposable_database("member_flow_probe", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)")
            .execute(&pool)
            .await?;
        let lister = member(&pool, "synthetic-sub-lister", false).await?;
        let reporter = member(&pool, "synthetic-sub-reporter", false).await?;
        let load = member(&pool, "synthetic-sub-load", false).await?;
        for (member_id, kind) in [(lister, "probe"), (reporter, "probe"), (load, "load")] {
            sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) VALUES ($1, $2)")
                .bind(member_id)
                .bind(kind)
                .execute(&pool)
                .await?;
        }
        assert!(synthetic::is_probe(&pool, lister).await?);
        assert!(!synthetic::is_probe(&pool, load).await?);

        // A load member hears nothing; the probe's two do.
        report_decided(&pool, "take_down", reporter, Some(lister), None).await?;
        report_decided(&pool, "warn", load, Some(load), None).await?;
        assert_eq!(tell_decided_reports(&pool).await?, 2);

        // Both hold the one business, each once however often they sign in, and the daily standing leaves it out.
        for member_id in [lister, reporter, lister, reporter] {
            synthetic::join_probe_business(&pool, member_id).await?;
        }
        let held: Vec<(i32, bool)> = sqlx::query_as(
            "SELECT version, active FROM member.business_membership_version v JOIN member.business b USING (business_id) \
             WHERE b.business_no = '0000000000'",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(held, [(1, true), (1, true)]);
        Ok(())
    })
    .await
}
