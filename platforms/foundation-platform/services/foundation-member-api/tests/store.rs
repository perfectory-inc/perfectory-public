//! The member reads on the migrated schema with synthetic people and a synthetic roster office
//! (root ADR-0664 §3): a member reads their own card and offices, a left member reads as none, an
//! office reads its name from the roster's current row, and a membership answers while it holds.

use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::{schema, PersonalReadError, Queries};
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

const ROSTER_KEY: (&str, &str) = ("99999", "99999-2099-00001");

async fn roster_office(pool: &PgPool) -> TestResult {
    let load: i64 = sqlx::query_scalar(
        "INSERT INTO catalog.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id,
             office_watermark, member_watermark, changed_offices, inserted_rows, retired_rows, completes_load)
         VALUES (1, 1, '2099-01-01 00:00:00', '2099-01-01 00:00:00', 1, 1, 0, true) RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    sqlx::query(
        "INSERT INTO catalog.real_estate_broker_office (sigungu_code, registration_no, registration_key,
             office_name, status_code, status_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), '합성 중개사무소', '1', '영업중', $3)",
    )
    .bind(ROSTER_KEY.0)
    .bind(ROSTER_KEY.1)
    .bind(load)
    .execute(pool)
    .await?;
    Ok(())
}

async fn member(pool: &PgPool, sub: &str, left: bool) -> TestResult<Uuid> {
    let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone)
         VALUES ($1, 1, $2, '합성 회원', 'member@example.com', '010-0000-0000')",
    )
    .bind(contact_id)
    .bind(member_id)
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id)
         VALUES ($1, 1, 'person', $2)",
    )
    .bind(member_id)
    .bind(contact_id)
    .execute(pool)
    .await?;
    if left {
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at)
             VALUES ($1, 2, 'person', $2, now())",
        )
        .bind(member_id)
        .bind(contact_id)
        .execute(pool)
        .await?;
    }
    Ok(member_id)
}

async fn brokerage(pool: &PgPool, key: (&str, &str)) -> TestResult<Uuid> {
    let brokerage_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, $2, $3)",
    )
    .bind(brokerage_id)
    .bind(key.0)
    .bind(key.1)
    .execute(pool)
    .await?;
    Ok(brokerage_id)
}

async fn hold(
    pool: &PgPool,
    brokerage_id: Uuid,
    member_id: Uuid,
    version: i32,
    active: bool,
) -> TestResult {
    sqlx::query(
        "INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active)
         VALUES ($1, $2, $3, 'broker', $4)",
    )
    .bind(brokerage_id)
    .bind(member_id)
    .bind(version)
    .bind(active)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn members_offices_and_memberships_read_by_the_contract() -> TestResult {
    run_in_disposable_database("member_reads", |pool| async move {
        MIGRATOR.run(&pool).await?;
        roster_office(&pool).await?;
        let queries = Queries::from_contract(&schema()?)?;
        let member_id = member(&pool, "synthetic-sub-1", false).await?;
        member(&pool, "synthetic-sub-left", true).await?;
        let office = brokerage(&pool, ROSTER_KEY).await?;
        let unlisted = brokerage(&pool, ("99999", "99999-2099-09999")).await?;
        hold(&pool, office, member_id, 1, true).await?;
        // Without its audit event there is no answer: a login that may not write source member reads nothing.
        assert!(matches!(
            queries.member(&pool, "synthetic-sub-1").await,
            Err(PersonalReadError::Audit(_))
        ));
        // Now the test's login writes the member service's audit source here, as foundation_member does on AWS
        // (audit.source is append-only: a row is added, none rewritten).
        sqlx::query(
            "INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES ('member', session_user, true)",
        )
        .execute(&pool)
        .await?;

        let me = queries
            .member(&pool, "synthetic-sub-1")
            .await?
            .ok_or("no member")?;
        assert_eq!(me["member_id"], member_id.to_string());
        assert_eq!(me["kind"], "person");
        assert_eq!(me["contact"]["email"], "member@example.com");
        assert_eq!(me["brokerages"][0]["brokerage_id"], office.to_string());
        assert_eq!(me["brokerages"][0]["role"], "broker");
        assert!(queries.member(&pool, "synthetic-sub-left").await?.is_none());
        assert!(queries.member(&pool, "no-such-sub").await?.is_none());
        // One audit event for the one answer that held a person's values, naming the member, never a value.
        let audited: Vec<(String, String, String, serde_json::Value)> = sqlx::query_as(
            "SELECT action, actor_subject, object_id, after FROM audit.event WHERE source = 'member'",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(
            audited,
            vec![(
                "member.read".to_owned(),
                format!("member:{member_id}"),
                member_id.to_string(),
                serde_json::json!({ "attributes": ["contact"] }),
            )]
        );

        let read = queries.brokerage(&pool, office).await?.ok_or("no office")?;
        assert_eq!(read["in_roster"], true);
        assert_eq!(read["office_name"], "합성 중개사무소");
        assert_eq!(read["members"][0]["member_id"], member_id.to_string());
        let read = queries
            .brokerage(&pool, unlisted)
            .await?
            .ok_or("no office")?;
        assert_eq!(read["in_roster"], false);
        assert!(read["office_name"].is_null());
        assert!(queries.brokerage(&pool, Uuid::now_v7()).await?.is_none());

        let held = queries
            .membership(&pool, office, member_id)
            .await?
            .ok_or("not held")?;
        assert_eq!(held["role"], "broker");
        hold(&pool, office, member_id, 2, false).await?;
        assert!(queries
            .membership(&pool, office, member_id)
            .await?
            .is_none());
        assert!(queries
            .membership(&pool, unlisted, member_id)
            .await?
            .is_none());
        Ok(())
    })
    .await
}
