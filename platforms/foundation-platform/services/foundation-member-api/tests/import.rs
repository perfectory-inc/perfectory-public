//! The old Gongzzang members' import on the migrated schema, with synthetic people in a synthetic copy: the copy's
//! columns are checked against a contract and its members read with their newest verification and marketing
//! agreement; an active member with an e-mail becomes a Zitadel user and a person with a sealed contact, a CI HMAC and
//! a marketing consent, once; a second run finds them unchanged, a changed e-mail is a new contact version, and a
//! member the copy no longer holds as active is a leaving written to the ledger first, once.

use std::collections::BTreeMap;

use tokio::sync::Mutex;

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::{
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
    for grant in GRANTS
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

/// Seals by flipping bytes behind the column and contact; a CI's HMAC is its bytes folded into 32.
struct TestVault;

#[async_trait]
impl Vault for TestVault {
    async fn seal(&self, column: &str, contact_id: Uuid, value: &str) -> anyhow::Result<Vec<u8>> {
        let mut sealed = format!("{column}:{contact_id}:").into_bytes();
        sealed.extend(value.bytes().map(|byte| !byte));
        Ok(sealed)
    }

    async fn open(&self, column: &str, contact_id: Uuid, sealed: &[u8]) -> anyhow::Result<String> {
        let value = sealed
            .strip_prefix(format!("{column}:{contact_id}:").as_bytes())
            .ok_or_else(|| anyhow::anyhow!("sealed to another column or contact"))?;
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

/// Zitadel: takes every user once, refuses `taken@example.com`.
#[derive(Default)]
struct TestDirectory(Mutex<Vec<String>>);

#[async_trait]
impl Directory for TestDirectory {
    async fn ensure(
        &self,
        user_id: &str,
        _member: &OldMember,
        email: &str,
    ) -> anyhow::Result<bool> {
        if email == "taken@example.com" {
            return Ok(false);
        }
        let mut users = self.0.lock().await;
        if !users.iter().any(|user| user == user_id) {
            users.push(user_id.to_owned());
        }
        drop(users);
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

const TERMS: &str = "gongzzang-marketing-legacy";

fn person(n: u128, active: bool, email: Option<&str>) -> OldMember {
    OldMember {
        user_id: Uuid::from_u128(n),
        active,
        name: Some("홍길동".to_owned()),
        email: email.map(str::to_owned),
        phone: Some("010-0000-0000".to_owned()),
        ci: Some((
            "synthetic-ci-0001".to_owned(),
            Utc.with_ymd_and_hms(2099, 1, 1, 0, 0, 0).unwrap(),
        )),
        marketing: Some(Utc.with_ymd_and_hms(2099, 1, 2, 0, 0, 0).unwrap()),
    }
}

fn counted(imported: u64, changed: u64, unchanged: u64, left: u64, compared: u64) -> Report {
    Report {
        imported,
        changed,
        unchanged,
        left,
        skipped: BTreeMap::from([
            ("email_taken_or_refused".to_owned(), 1),
            ("no_email".to_owned(), 1),
        ]),
        compared,
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_member_is_imported_once_and_follows_the_copy() -> TestResult {
    run_in_disposable_database("member_import", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let importer = as_import_role(&pool).await?;
        sqlx::query("INSERT INTO member.consent_terms (terms_id, kind, effective_from, body) VALUES ($1, 'marketing', '2099-01-01', '{}')")
            .bind(TERMS)
            .execute(&pool)
            .await?;
        let (vault, directory, ledger) = (TestVault, TestDirectory::default(), TestLedger::default());
        let mut members = vec![
            person(1, true, Some("member@example.com")),
            person(2, true, None),
            person(3, true, Some("taken@example.com")),
            person(4, false, Some("left@example.com")),
        ];

        let report = import::import(&importer, &vault, &directory, &ledger, &members, TERMS).await?;
        assert_eq!(report, counted(1, 0, 0, 0, 1));
        assert_eq!(*directory.0.lock().await, ["1"]);
        let (sub, kind, ci, consents): (String, String, i64, i64) = sqlx::query_as(
            "SELECT m.zitadel_sub, v.kind, (SELECT count(*) FROM member.identity_verification), \
                    (SELECT count(*) FROM member.consent WHERE given) \
             FROM member.member m JOIN member.member_current v USING (member_id)",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!((sub.as_str(), kind.as_str(), ci, consents), ("1", "person", 1, 1));

        let report = import::import(&importer, &vault, &directory, &ledger, &members, TERMS).await?;
        assert_eq!(report, counted(0, 0, 1, 0, 1), "a second run finds them as they were");

        members[0].email = Some("moved@example.com".to_owned());
        let report = import::import(&importer, &vault, &directory, &ledger, &members, TERMS).await?;
        assert_eq!(report, counted(0, 1, 0, 0, 1));
        let versions: i64 = sqlx::query_scalar("SELECT count(*) FROM member.contact_version").fetch_one(&pool).await?;
        assert_eq!(versions, 2, "a changed e-mail is a new contact version");

        members[0].active = false;
        let report = import::import(&importer, &vault, &directory, &ledger, &members, TERMS).await?;
        assert_eq!(report, counted(0, 0, 0, 1, 0));
        let report = import::import(&importer, &vault, &directory, &ledger, &members, TERMS).await?;
        assert_eq!(report, counted(0, 0, 0, 0, 0), "a leaving is recorded once");
        let member_id: Uuid = sqlx::query_scalar("SELECT member_id FROM member.member_current WHERE left_at IS NOT NULL")
            .fetch_one(&pool)
            .await?;
        assert_eq!(*ledger.0.lock().await, [member_id], "the ledger first, once");
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT operation FROM audit.event WHERE source = 'member_import' AND object_id = $1 ORDER BY seq",
        )
        .bind(member_id.to_string())
        .fetch_all(&pool)
        .await?;
        assert_eq!(events, ["create", "modify", "modify"]);

        // Once they left, nothing of them is written again, though the copy holds them active and changed.
        members[0].active = true;
        members[0].email = Some("again@example.com".to_owned());
        let report = import::import(&importer, &vault, &directory, &ledger, &members, TERMS).await?;
        let mut skipped_left = counted(0, 0, 0, 0, 0);
        skipped_left.skipped.insert("left".to_owned(), 1);
        assert_eq!(report, skipped_left);
        let versions: i64 = sqlx::query_scalar("SELECT count(*) FROM member.contact_version").fetch_one(&pool).await?;
        assert_eq!(versions, 2, "a member who left gets no new contact version");
        let refused = sqlx::query(
            "INSERT INTO member.consent (consent_id, member_id, terms_id, given, recorded_at) VALUES ($1, $2, $3, true, now())",
        )
        .bind(Uuid::now_v7())
        .bind(member_id)
        .bind(TERMS)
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
                 realm text);
             CREATE TABLE gz_core.user_pass_verification (user_id uuid, version integer, ci text, verified_name text,
                 phone_number text, verified_at timestamptz);
             CREATE TABLE gz_core.terms_version (id uuid, type text);
             CREATE TABLE gz_core.user_terms_agreement (user_id uuid, terms_version_id uuid, agreed_at timestamptz);
             INSERT INTO gz_core.users VALUES
                 ('00000000-0000-0000-0000-000000000001', true, '길동', '홍', ' member@example.com ', 'Members'),
                 ('00000000-0000-0000-0000-000000000002', false, NULL, NULL, NULL, 'Members'),
                 ('00000000-0000-0000-0000-000000000003', true, NULL, NULL, 'staff@example.com', 'Staff');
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
                    "mapped": ["id", "active", "first_name", "last_name", "email_address", "realm"], "dropped": [] },
                "gz_core.user_pass_verification": {
                    "mapped": ["user_id", "version", "ci", "verified_name", "phone_number"], "dropped": ["verified_at"] },
                "gz_core.terms_version": { "mapped": ["id", "type"], "dropped": [] },
                "gz_core.user_terms_agreement": { "mapped": ["user_id", "terms_version_id", "agreed_at"], "dropped": [] }
            },
            "terms_types": { "marketing": ["MARKETING"], "not_moved": [] },
            "realms": { "members": "Members", "staff": [] }
        });
        import::check_columns(&pool, &contract).await?;
        contract["tables"]["gz_core.users"]["mapped"] = json!(["id", "active", "first_name", "last_name"]);
        assert!(import::check_columns(&pool, &contract).await.is_err(), "a column nobody names fails");
        assert!(import::read_members(&pool, &contract).await.is_err(), "a terms type nobody sorts fails");

        contract["terms_types"]["not_moved"] = json!(["SERVICE"]);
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
        assert_eq!(member.marketing, Some(Utc.with_ymd_and_hms(2099, 1, 3, 0, 0, 0).unwrap()), "marketing only");
        assert!(!members[1].active && members[1].email.is_none(), "the staff's realm is not read");
        Ok(())
    })
    .await
}
