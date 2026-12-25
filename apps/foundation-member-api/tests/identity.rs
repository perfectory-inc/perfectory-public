//! A member without an identity verification (imported from the old Gongzzang without a CI) records one at their
//! next sign-in: the same person again stays as it is, another person is refused, and a second account of a person
//! already verified moves its logins to that member and leaves; a holder who left today makes it wait for the erasure.

mod shared;

use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::erasure::Step;
use foundation_member_api::identity::{self, Recorded};
use foundation_member_api::link::Logins;
use shared::{
    rows::acting,
    service::{person, sealed, TestVault},
    MemoryLedger,
};
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

// Placeholder HMACs: the store keeps a CI only as its 32-byte keyed hash.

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

/// A sign-in directory without the directory: each move it is asked for, in order.
#[derive(Default)]
struct Moved(Mutex<Vec<(String, String)>>);

#[async_trait]
impl Logins for Moved {
    async fn move_to(&self, from: &str, to: &str) -> anyhow::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((from.to_owned(), to.to_owned()));
        Ok(())
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_without_a_verification_records_one_and_a_duplicate_joins_its_holder() -> TestResult
{
    run_in_disposable_database("member_record_identity", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let (logins, ledger) = (Moved::default(), MemoryLedger::default());
        let imported = member(&pool, "synthetic-imported", false).await?;
        assert_eq!(acting(&pool, "synthetic-imported").await?, Some((imported, false)));
        let named = |member_id: Uuid, sub: &'static str, ci_hmac: &'static [u8], name: &'static str| {
            let (pool, beyond) = (&pool, (&logins as _, &ledger as _));
            async move {
                identity::record(pool, &TestVault, beyond, member_id, sub, (ci_hmac, &person("", name))).await
            }
        };
        let record = |member_id, sub, ci_hmac| named(member_id, sub, ci_hmac, "합성 회원");
        assert_eq!(record(imported, "synthetic-imported", &[1_u8; 32]).await?, Recorded::Verified);
        assert_eq!(acting(&pool, "synthetic-imported").await?, Some((imported, true)));
        // Again with the same person: as it is; with another person: refused.
        assert_eq!(record(imported, "synthetic-imported", &[1_u8; 32]).await?, Recorded::Verified);
        assert_eq!(record(imported, "synthetic-imported", &[2_u8; 32]).await?, Recorded::Mismatch);
        // Again with another name (a change of name): it is their contact's from now on, and their e-mail stays.
        assert_eq!(named(imported, "synthetic-imported", &[1_u8; 32], "합성 새이름").await?, Recorded::Verified);
        let (contact_id, name, email): (Uuid, Vec<u8>, Vec<u8>) =
            sqlx::query_as("SELECT contact_id, name, email FROM member.contact_current WHERE member_id = $1")
                .bind(imported)
                .fetch_one(&pool)
                .await?;
        assert_eq!(name, sealed(imported, "name", contact_id, "합성 새이름"));
        assert_eq!(email, b"sealed");
        // Everything each verification gave is kept beside the earlier ones.
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM member.identity_record WHERE member_id = $1")
            .bind(imported)
            .fetch_one(&pool)
            .await?;
        assert_eq!(kept, 3);
        // A second imported account of the same person: its logins join the holder and it leaves, a duplicate.
        let duplicate = member(&pool, "synthetic-duplicate", false).await?;
        assert_eq!(record(duplicate, "synthetic-duplicate", &[1_u8; 32]).await?, Recorded::Linked);
        assert_eq!(
            *logins.0.lock().unwrap_or_else(PoisonError::into_inner),
            [("synthetic-duplicate".to_owned(), "synthetic-imported".to_owned())]
        );
        assert_eq!(ledger.steps(duplicate), [Step::Left]);
        assert!(acting(&pool, "synthetic-duplicate").await?.is_none());
        // The holder left today: the verification waits a day for the erasure run.
        let leaving = member(&pool, "synthetic-leaving", true).await?;
        sqlx::query(
            "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) VALUES ($1, $2, now())",
        )
        .bind(leaving)
        .bind([3_u8; 32].to_vec())
        .execute(&pool)
        .await?;
        let late = member(&pool, "synthetic-late", false).await?;
        assert_eq!(record(late, "synthetic-late", &[3_u8; 32]).await?, Recorded::Leaving);
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM member.audit_event WHERE source = 'member' AND action IN ('member.verify', 'member.link', 'member.withdraw') ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        let verified = ["member.verify"; 3];
        assert_eq!(events, [&verified[..], &["member.withdraw", "member.link"]].concat());
        Ok(())
    })
    .await
}
