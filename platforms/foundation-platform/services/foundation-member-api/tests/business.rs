//! A business claim on the migrated schema with a synthetic member and a fake tax office: the member's own identity
//! verification and an open business make them its 대표 once; another person, a malformed number, the wrong 대표 and a
//! closed or suspended business are refused and counted with office claims toward one daily limit. Staff put a member
//! in a business on documents they checked, and take them out, each with one audit event and never the memo.

use async_trait::async_trait;
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::business::{
    BusinessClaim, BusinessClaimed, BusinessRefusal, BusinessRegistry, Registered,
    StaffBusinessPlacement,
};
use foundation_member_api::identity::{IdentityError, IdentityVerifier, Started, VerifiedPerson};
use foundation_member_api::vault::Vault;
use foundation_member_api::{schema, Queries};
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// A vault that only makes a CI's keyed hash; a business claim seals and opens no contact.
struct TestVault;

#[async_trait]
impl Vault for TestVault {
    async fn seal(&self, _: Uuid, _: &str, _: Uuid, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("a business claim seals nothing")
    }
    async fn open(&self, _: Uuid, _: &str, _: Uuid, _: &[u8]) -> anyhow::Result<String> {
        anyhow::bail!("a business claim opens nothing")
    }
    async fn lookup(&self, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("a business claim looks up no phone")
    }
    // 32 bytes, the stored hash's length, folded from the CI.
    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>> {
        let mut hmac = [0_u8; 32];
        for (at, byte) in ci.bytes().enumerate() {
            hmac[at % 32] ^= byte;
        }
        Ok(hmac.to_vec())
    }
}

/// A verification agency without the agency: a token `<ci>|<name>` names that person, any other is refused.
struct FakeIdentity;

#[async_trait]
impl IdentityVerifier for FakeIdentity {
    async fn start(&self, _subject: &str, return_url: &str) -> Result<Started, IdentityError> {
        Ok(Started {
            auth_url: format!("{return_url}#window"),
            handle: "handle".to_owned(),
        })
    }

    async fn verify(&self, _subject: &str, token: &str) -> Result<VerifiedPerson, IdentityError> {
        let (ci, name) = token.split_once('|').ok_or(IdentityError::Refused)?;
        Ok(VerifiedPerson {
            ci: ci.to_owned(),
            name: name.to_owned(),
        })
    }
}

/// A member signed in as `sub` whose identity verification on record is `ci`'s (their contact is not read here).
async fn member(pool: &PgPool, sub: &str, ci: &str) -> TestResult<Uuid> {
    let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup)
         VALUES ($1, 1, $2, 'x', 'x', 'x', 'lookup:01000000000')",
    )
    .bind(contact_id)
    .bind(member_id)
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id) VALUES ($1, 1, 'person', $2)",
    )
    .bind(member_id)
    .bind(contact_id)
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) VALUES ($1, $2, now())",
    )
    .bind(member_id)
    .bind(TestVault.identity(ci).await?)
    .execute(pool)
    .await?;
    Ok(member_id)
}

/// A tax office without the tax office: `99999000NN` opened 2020-01-01 under `합성 대표` stands as its last digit says
/// (1 open, 2 suspended, 3 closed), anything else is no match.
struct FakeRegistry;

#[async_trait]
impl BusinessRegistry for FakeRegistry {
    async fn validate(
        &self,
        business_no: &str,
        start_date: chrono::NaiveDate,
        name: &str,
    ) -> anyhow::Result<Registered> {
        let opened =
            chrono::NaiveDate::from_ymd_opt(2020, 1, 1).ok_or_else(|| anyhow::anyhow!("a date"))?;
        Ok(
            match (
                business_no.strip_prefix("99999000"),
                start_date == opened && name == "합성 대표",
            ) {
                (Some("01"), true) => Registered::Open,
                (Some("02"), true) => Registered::Suspended,
                (Some("03"), true) => Registered::Closed,
                _ => Registered::NoMatch,
            },
        )
    }
}

/// Another member the old Gongzzang's import placed as the 대표 of business `business_no`: the member and the business.
async fn imported_representative(pool: &PgPool, business_no: &str) -> TestResult<(Uuid, Uuid)> {
    let imported = member(pool, "synthetic-sub-2", "synthetic-ci-2").await?;
    let business = Uuid::now_v7();
    sqlx::query("INSERT INTO member.business (business_id, business_no) VALUES ($1, $2)")
        .bind(business)
        .bind(business_no)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.business_membership_version (business_id, member_id, version, active, verified_by) \
         VALUES ($1, $2, 1, true, 'gongzzang-import')",
    )
    .bind(business)
    .bind(imported)
    .execute(pool)
    .await?;
    Ok((imported, business))
}

fn business_claim(business_no: &str, start_date: &str, token: &str) -> BusinessClaim {
    BusinessClaim {
        business_no: business_no.to_owned(),
        start_date: start_date.to_owned(),
        identity_token: token.to_owned(),
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_business_is_claimed_by_its_verified_owner_while_the_tax_office_finds_it_open(
) -> TestResult {
    run_in_disposable_database("member_business_claim", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        let claim = |sub: &'static str, no: &'static str, date: &'static str, token: &'static str| {
            let (queries, pool) = (&queries, &pool);
            async move {
                queries
                    .claim_business(pool, Some(&FakeRegistry), Some(&FakeIdentity), &TestVault, sub, &business_claim(no, date, token))
                    .await
            }
        };
        assert!(matches!(
            queries
                .claim_business(&pool, None, Some(&FakeIdentity), &TestVault, "synthetic-sub-1", &business_claim("9999900001", "2020-01-01", "x"))
                .await?,
            BusinessClaimed::Unavailable
        ));
        assert!(matches!(claim("no-such-sub", "9999900001", "2020-01-01", "synthetic-ci-1|합성 대표").await?, BusinessClaimed::NotAMember));
        // Another person's verification, a malformed number, the wrong 대표 and a closed business are refused.
        assert!(matches!(
            claim("synthetic-sub-1", "9999900001", "2020-01-01", "synthetic-ci-2|합성 대표").await?,
            BusinessClaimed::Refused(BusinessRefusal::IdentityMismatch)
        ));
        assert!(matches!(
            claim("synthetic-sub-1", "99999-00001", "2020-01-01", "synthetic-ci-1|합성 대표").await?,
            BusinessClaimed::Refused(BusinessRefusal::Invalid)
        ));
        assert!(matches!(
            claim("synthetic-sub-1", "9999900001", "2020-01-01", "synthetic-ci-1|다른 이름").await?,
            BusinessClaimed::Refused(BusinessRefusal::NoMatch)
        ));
        assert!(matches!(
            claim("synthetic-sub-1", "9999900003", "2020-01-01", "synthetic-ci-1|합성 대표").await?,
            BusinessClaimed::Refused(BusinessRefusal::Closed)
        ));
        // The old Gongzzang's import placed another member as this business's 대표 without its opening date.
        let (imported, business) = imported_representative(&pool, "9999900001").await?;
        for _ in 0..2 {
            let BusinessClaimed::Joined(membership) =
                claim("synthetic-sub-1", "9999900001", "2020-01-01", "synthetic-ci-1|합성 대표").await?
            else {
                return Err("the open business's owner did not join".into());
            };
            assert_eq!(membership["member_id"], owner.to_string());
            assert_eq!(membership["business_no"], "9999900001");
            assert_eq!(membership["verified_by"], "nts");
        }
        // The second claim added nothing; the verified claim took the imported member's place, once.
        let versions: Vec<(i32, bool, String)> = sqlx::query_as(
            "SELECT version, active, verified_by FROM member.business_membership_version WHERE member_id = $1",
        )
        .bind(owner)
        .fetch_all(&pool)
        .await?;
        assert_eq!(versions, vec![(1, true, "nts".to_owned())]);
        let superseded: Vec<(i32, bool, String)> = sqlx::query_as(
            "SELECT version, active, verified_by FROM member.business_membership_current WHERE member_id = $1",
        )
        .bind(imported)
        .fetch_all(&pool)
        .await?;
        assert_eq!(superseded, vec![(2, false, "nts".to_owned())]);
        assert!(queries.business_membership(&pool, business, owner).await?.is_some());
        assert!(queries.business_membership(&pool, business, Uuid::now_v7()).await?.is_none());
        let mine = queries.businesses(&pool, "synthetic-sub-1").await?.ok_or("no member")?;
        assert_eq!(mine.len(), 1);
        assert!(queries.businesses(&pool, "no-such-sub").await?.is_none());

        // The four refusals count with office claims toward one limit: the next refusal stops the member first.
        claim("synthetic-sub-1", "9999900002", "2020-01-01", "synthetic-ci-1|합성 대표").await?;
        assert!(matches!(
            claim("synthetic-sub-1", "9999900001", "2020-01-01", "synthetic-ci-1|합성 대표").await?,
            BusinessClaimed::TooManyFailures
        ));
        let audited: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM member.audit_event WHERE source = 'member' AND action LIKE 'business.%' ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(
            audited,
            [
                "business.claim_refused", "business.claim_refused", "business.claim_refused", "business.claim_refused",
                "business.claim", "business.import_superseded", "business.claim_refused",
            ]
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_put_a_member_in_a_business_and_take_them_out_on_the_documents_they_checked(
) -> TestResult {
    run_in_disposable_database("member_staff_business", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)")
            .execute(&pool)
            .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        let placement = StaffBusinessPlacement {
            business_no: "9999900009".to_owned(),
            evidence: "합성 사업자등록증 사본 확인".to_owned(),
        };
        assert!(queries.staff_place_business(&pool, "staff-1", Uuid::now_v7(), &placement).await?.is_none());
        for _ in 0..2 {
            let membership = queries
                .staff_place_business(&pool, "staff-1", owner, &placement)
                .await?
                .ok_or("the member was not placed")?;
            assert_eq!(membership["verified_by"], "staff");
            assert_eq!(membership["business_no"], "9999900009");
        }
        let business: Uuid = sqlx::query_scalar("SELECT business_id FROM member.business").fetch_one(&pool).await?;
        assert_eq!(queries.staff_businesses(&pool, owner).await?.map(|b| b.len()), Some(1));
        assert!(queries.business_membership(&pool, business, owner).await?.is_some());
        assert!(queries.staff_remove_business(&pool, "staff-1", owner, business, "합성 폐업 확인").await?);
        assert!(!queries.staff_remove_business(&pool, "staff-1", owner, business, "합성 폐업 확인").await?);
        assert!(queries.business_membership(&pool, business, owner).await?.is_none());
        let versions: Vec<(i32, bool, Option<String>)> = sqlx::query_as(
            "SELECT version, active, staff_subject FROM member.business_membership_version ORDER BY version",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(versions, [(1, true, Some("staff-1".to_owned())), (2, false, Some("staff-1".to_owned()))]);
        // The audit names who, which business and the version holding the memo, never the memo.
        let audited: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT action, after::text, after->>'version', after->>'evidence' FROM member.audit_event \
             WHERE source = 'member' AND action LIKE 'business.%' ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        let actions: Vec<(&str, Option<&str>, Option<&str>)> =
            audited.iter().map(|(action, _, v, e)| (action.as_str(), v.as_deref(), e.as_deref())).collect();
        assert_eq!(
            actions,
            [("business.staff_place", Some("1"), Some("true")), ("business.staff_remove", Some("2"), Some("true"))]
        );
        assert!(audited.iter().all(|(_, after, _, _)| !after.contains("합성")));
        Ok(())
    })
    .await
}
