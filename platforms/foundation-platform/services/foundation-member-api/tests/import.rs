//! The old Gongzzang members' import on the migrated schema, with synthetic people in a synthetic copy, run as the
//! import role: the copy's columns are checked against a contract and its members read with their newest
//! verification; an active member becomes a Zitadel user and a person with a sealed contact and a CI HMAC, once; one
//! person (one CI) is one member and a shared e-mail one member's; a second run finds them unchanged, a changed e-mail
//! is a new contact version, a member the copy no longer holds as active is a leaving written to the ledger first,
//! once, and nothing of a member who left is written again.

use std::collections::{BTreeMap, BTreeSet};

use tokio::sync::Mutex;

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::{
    canary,
    erasure::ErasureLedger,
    import::{self, Directory, OldMember, Report},
    vault::{phone_digits, Vault},
};
use serde_json::json;
use sqlx::{postgres::PgPoolOptions, Executor, PgPool};
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");
const GRANTS: &str = include_str!("../../../infra/aws/foundation-runtime-grants-aws.sql");

/// A pool whose one session is the import role, holding the grants the platform gives it and no more, so the triggers
/// that read `session_user` hold it as they do in production.
async fn as_import_role(pool: &PgPool) -> anyhow::Result<PgPool> {
    sqlx::raw_sql(
        "DO $$ BEGIN CREATE ROLE foundation_member_import; EXCEPTION WHEN duplicate_object THEN NULL; END $$",
    )
    .execute(pool)
    .await?;
    // Comments go first: one may hold a `;`.
    let statements: String = GRANTS
        .lines()
        .map(|line| line.split("--").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    for grant in statements
        .split(';')
        .filter(|statement| statement.contains("TO foundation_member_import"))
    {
        sqlx::raw_sql(grant).execute(pool).await?;
    }
    Ok(PgPoolOptions::new()
        .max_connections(1)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET SESSION AUTHORIZATION foundation_member_import")
                    .await?;
                Ok(())
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await?)
}

/// Seals by flipping bytes behind the column, contact and member; a CI's HMAC is its bytes folded into 32.
struct TestVault;

#[async_trait]
impl Vault for TestVault {
    async fn seal(
        &self,
        member_id: Uuid,
        column: &str,
        contact_id: Uuid,
        value: &str,
    ) -> anyhow::Result<Vec<u8>> {
        let mut sealed = format!("{column}:{contact_id}:{member_id}:").into_bytes();
        sealed.extend(value.bytes().map(|byte| !byte));
        Ok(sealed)
    }

    async fn open(
        &self,
        member_id: Uuid,
        column: &str,
        contact_id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<String> {
        let value = sealed
            .strip_prefix(format!("{column}:{contact_id}:{member_id}:").as_bytes())
            .ok_or_else(|| anyhow::anyhow!("sealed to another member, column or contact"))?;
        Ok(String::from_utf8(value.iter().map(|byte| !byte).collect())?)
    }

    async fn lookup(&self, phone: &str) -> anyhow::Result<Vec<u8>> {
        Ok(format!("lookup:{}", phone_digits(phone)).into_bytes())
    }

    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>> {
        let mut hmac = [0_u8; 32];
        for (at, byte) in ci.bytes().enumerate() {
            hmac[at % 32] ^= byte;
        }
        Ok(hmac.to_vec())
    }
}

/// Zitadel: takes every user once, refuses the e-mail `taken@example.com`.
#[derive(Default)]
struct TestDirectory(Mutex<BTreeSet<String>>);

#[async_trait]
impl Directory for TestDirectory {
    async fn ensure(
        &self,
        user_id: &str,
        _member: &OldMember,
        email: Option<&str>,
    ) -> anyhow::Result<bool> {
        if email == Some("taken@example.com") {
            return Ok(false);
        }
        self.0.lock().await.insert(user_id.to_owned());
        Ok(true)
    }
}

#[derive(Default)]
struct TestLedger(Mutex<Vec<Uuid>>);

#[async_trait]
impl ErasureLedger for TestLedger {
    async fn request(&self, member_id: Uuid) -> anyhow::Result<()> {
        self.0.lock().await.push(member_id);
        Ok(())
    }
}

/// An old member `n`, their CI `ci`, changed last on day `day` of 2099.
fn person(n: u128, active: bool, email: Option<&str>, ci: u32, day: u32) -> OldMember {
    OldMember {
        user_id: Uuid::from_u128(n),
        active,
        name: Some("홍길동".to_owned()),
        email: email.map(str::to_owned),
        phone: Some("010-0000-0000".to_owned()),
        ci: Some((
            format!("synthetic-ci-{ci:04}"),
            Utc.with_ymd_and_hms(2099, 1, 1, 0, 0, 0).unwrap(),
        )),
        last_active: Some(Utc.with_ymd_and_hms(2099, 1, day, 0, 0, 0).unwrap()),
    }
}

/// A run's counts with the copy's one merged person and two members held without their e-mail.
const fn counted(imported: u64, changed: u64, unchanged: u64, left: u64, compared: u64) -> Report {
    Report {
        imported,
        changed,
        unchanged,
        left,
        merged: 1,
        email_dropped: 2,
        skipped: BTreeMap::new(),
        compared,
    }
}

async fn count(pool: &PgPool, query: &str) -> sqlx::Result<i64> {
    sqlx::query_scalar(query).fetch_one(pool).await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_member_is_imported_once_and_follows_the_copy() -> TestResult {
    run_in_disposable_database("member_import", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let importer = as_import_role(&pool).await?;
        let (vault, directory, ledger) = (TestVault, TestDirectory::default(), TestLedger::default());
        // The canary is in the store, as the service makes it at its start: the import neither counts nor touches it.
        canary::make(&pool, &vault).await?;
        let mut members = vec![
            person(1, true, Some("member@example.com"), 1, 9),
            // No e-mail in the copy: made without one, not counted as dropped.
            person(2, true, None, 2, 9),
            // Zitadel holds this e-mail for someone else: made without it.
            person(3, true, Some("taken@example.com"), 3, 9),
            person(4, false, Some("left@example.com"), 4, 9),
            // Member 1's e-mail, another person, changed earlier: made without it.
            person(5, true, Some("MEMBER@example.com"), 5, 2),
            // Member 1's CI, changed earlier: the same person, merged into member 1.
            person(6, true, Some("other@example.com"), 1, 1),
        ];

        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(4, 0, 0, 0, 4));
        assert_eq!(
            directory.0.lock().await.iter().map(String::as_str).collect::<Vec<_>>(),
            ["1", "2", "3", "5"]
        );
        assert_eq!(count(&pool, "SELECT count(*) FROM member.identity_verification").await?, 4);
        assert_eq!(count(&pool, "SELECT count(*) FROM member.consent").await?, 0, "no consent moves");
        let sub: String = sqlx::query_scalar(
            "SELECT m.zitadel_sub FROM member.member m JOIN member.gongzzang_import g USING (member_id) \
             WHERE g.gongzzang_user_id = $1",
        )
        .bind(Uuid::from_u128(1))
        .fetch_one(&pool)
        .await?;
        assert_eq!(sub, "1");

        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 0, 4, 0, 4), "a second run finds them as they were");

        // Member 1 moves away from the shared e-mail; member 5 stays without one until they confirm theirs.
        members[0].email = Some("moved@example.com".to_owned());
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 1, 3, 0, 4));
        assert_eq!(count(&pool, "SELECT count(*) FROM member.contact_version").await?, 6, "a new version for one, beside the canary's");

        // Member 1 leaves; their CI is still held, so member 6 is not made in their place.
        members[0].active = false;
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 0, 3, 1, 3));
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 0, 3, 0, 3), "a leaving is recorded once");
        let member_id: Uuid = sqlx::query_scalar("SELECT member_id FROM member.member_current WHERE left_at IS NOT NULL")
            .fetch_one(&pool)
            .await?;
        assert_eq!(*ledger.0.lock().await, [member_id], "the ledger first, once");
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT operation FROM member.audit_event WHERE source = 'member_import' AND object_id = $1 ORDER BY event_id",
        )
        .bind(member_id.to_string())
        .fetch_all(&pool)
        .await?;
        assert_eq!(events, ["create", "modify", "modify"]);

        // Once they left, nothing of them is written again, though the copy holds them active and changed.
        members[0].active = true;
        members[0].email = Some("again@example.com".to_owned());
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        let mut skipped_left = counted(0, 0, 3, 0, 3);
        skipped_left.skipped.insert("left".to_owned(), 1);
        assert_eq!(report, skipped_left);
        assert_eq!(count(&pool, "SELECT count(*) FROM member.contact_version").await?, 6, "none for who left");
        let refused = sqlx::query("INSERT INTO member.contact_version (contact_id, version, member_id) VALUES ($1, 1, $2)")
            .bind(Uuid::now_v7())
            .bind(member_id)
            .execute(&importer)
            .await;
        assert!(refused.is_err(), "the import role writes nothing of a member who left");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_user_is_bound_only_to_a_member_the_import_makes() -> TestResult {
    run_in_disposable_database("member_import_bind", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let importer = as_import_role(&pool).await?;
        // A member who signed up on the new service: a member and their first version.
        let signed_up = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, 'sub-signed-up')",
        )
        .bind(signed_up)
        .execute(&pool)
        .await?;
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind) VALUES ($1, 1, 'person')",
        )
        .bind(signed_up)
        .execute(&pool)
        .await?;
        let bound = sqlx::query(
            "INSERT INTO member.gongzzang_import (gongzzang_user_id, member_id) VALUES ($1, $2)",
        )
        .bind(Uuid::from_u128(9))
        .bind(signed_up)
        .execute(&importer)
        .await;
        assert!(
            bound.is_err(),
            "a member who already is one is not tied to an old user"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_copy_is_read_as_the_contract_says_or_not_at_all() -> TestResult {
    run_in_disposable_database("member_import_copy", |pool| async move {
        sqlx::raw_sql(
            "CREATE SCHEMA gz_core;
             CREATE TABLE gz_core.users (id uuid, active boolean, first_name text, last_name text, email_address text,
                 realm text, last_modified_at timestamptz);
             CREATE TABLE gz_core.user_pass_verification (user_id uuid, version integer, ci text, verified_name text,
                 phone_number text, verified_at timestamptz);
             CREATE TABLE gz_core.terms_version (id uuid, type text);
             CREATE TABLE gz_core.user_terms_agreement (user_id uuid, terms_version_id uuid, agreed_at timestamptz);
             INSERT INTO gz_core.users VALUES
                 ('00000000-0000-0000-0000-000000000001', true, '길동', '홍', ' member@example.com ', 'Members', '2099-01-05'),
                 ('00000000-0000-0000-0000-000000000002', false, NULL, NULL, NULL, 'Members', NULL),
                 ('00000000-0000-0000-0000-000000000003', true, NULL, NULL, 'staff@example.com', 'Staff', NULL);
             INSERT INTO gz_core.user_pass_verification VALUES
                 ('00000000-0000-0000-0000-000000000001', 1, 'old-ci', '홍길동', '010-0000-0000', '2099-01-01'),
                 ('00000000-0000-0000-0000-000000000001', 2, 'synthetic-ci', '홍길동', '010-0000-0000', '2099-01-02');
             INSERT INTO gz_core.terms_version VALUES
                 ('00000000-0000-0000-0000-0000000000a1', 'MARKETING'), ('00000000-0000-0000-0000-0000000000a2', 'SERVICE');
             INSERT INTO gz_core.user_terms_agreement VALUES
                 ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-0000000000a1', '2099-01-03'),
                 ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-0000000000a2', '2099-01-04');",
        )
        .execute(&pool)
        .await?;
        let mut contract = json!({
            "tables": {
                "gz_core.users": {
                    "mapped": ["id", "active", "first_name", "last_name", "email_address", "realm", "last_modified_at"],
                    "dropped": [] },
                "gz_core.user_pass_verification": {
                    "mapped": ["user_id", "version", "ci", "verified_name", "phone_number"], "dropped": ["verified_at"] },
                "gz_core.terms_version": { "mapped": ["id", "type"], "dropped": [] },
                "gz_core.user_terms_agreement": { "mapped": ["user_id", "terms_version_id", "agreed_at"], "dropped": [] }
            },
            "terms_types": { "not_moved": ["MARKETING"] },
            "realms": { "members": "Members", "staff": [] }
        });
        import::check_columns(&pool, &contract).await?;
        contract["tables"]["gz_core.users"]["mapped"] = json!(["id", "active", "first_name", "last_name"]);
        assert!(import::check_columns(&pool, &contract).await.is_err(), "a column nobody names fails");
        assert!(import::read_members(&pool, &contract).await.is_err(), "a terms type nobody sorts fails");

        contract["terms_types"]["not_moved"] = json!(["MARKETING", "SERVICE"]);
        assert!(import::read_members(&pool, &contract).await.is_err(), "a realm nobody sorts fails");

        contract["realms"]["staff"] = json!(["Staff"]);
        let members = import::read_members(&pool, &contract).await?;
        assert_eq!(members.len(), 2);
        let member = &members[0];
        assert!(member.active);
        assert_eq!(member.name.as_deref(), Some("홍길동"));
        assert_eq!(member.email.as_deref(), Some("member@example.com"));
        assert_eq!(member.phone.as_deref(), Some("010-0000-0000"));
        assert_eq!(member.ci.as_ref().map(|(ci, _)| ci.as_str()), Some("synthetic-ci"), "the newest verification");
        assert_eq!(member.last_active, Some(Utc.with_ymd_and_hms(2099, 1, 5, 0, 0, 0).unwrap()));
        assert!(!members[1].active && members[1].email.is_none(), "the staff's realm is not read");
        Ok(())
    })
    .await
}
