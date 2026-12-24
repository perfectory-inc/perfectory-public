//! The member reads on the migrated schema with synthetic people and a synthetic roster office: a member reads
//! their own card and offices, a left member reads as none, an office reads its name from the roster's current
//! row, and a membership answers while it holds; a sign-in signs up once, and a member joins the office the roster
//! finds them in, once. A member keeps and drops interests by adding versions, and reads, counts and marks the
//! notifications a service sends them. A contact's values are stored sealed to their column and contact, and a
//! phone beside its lookup value. A member consents to the current terms version only, and a recipient sees the
//! contacts of those whose consent to it stands. A leaving is appended once, and the erasure deletes what the
//! member left, restores a leaving a restore lost, and deletes nothing more the second time.

mod shared;

use std::sync::{Arc, PoisonError};

use async_trait::async_trait;
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::link::Logins;
use foundation_member_api::roster::PgRealEstateBrokerRoster;
use foundation_member_api::sign_in::Members;
use foundation_member_api::staff::StaffBrokeragePlacement;
use foundation_member_api::title_deed::name_hash;
use foundation_member_api::{
    canary,
    erasure::{self, ErasureLedger, Step, Stores, Terms},
    schema,
    vault::{phone_digits, Vault},
    Changed, Claim, Consented, Invited, MemberKind, NewConsent, NewContact, NewMember,
    PersonalReadError, Proof, Queries, Reason, Refusal, SignUp,
};
use shared::{MemoryLedger, MemoryPapers, Shredded};
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

const ROSTER_KEY: (&str, &str) = ("99999", "99999-2099-00001");

/// A vault without KMS: a value sealed to its member, column and contact (its bytes flipped, so the store never holds
/// the plaintext), which opens only for those.
struct TestVault;

fn sealed(member_id: Uuid, column: &str, contact_id: Uuid, value: &str) -> Vec<u8> {
    let mut sealed = format!("{column}:{contact_id}:{member_id}:").into_bytes();
    sealed.extend(value.bytes().map(|byte| !byte));
    sealed
}

#[async_trait]
impl Vault for TestVault {
    async fn seal(
        &self,
        member_id: Uuid,
        column: &str,
        contact_id: Uuid,
        value: &str,
    ) -> anyhow::Result<Vec<u8>> {
        Ok(sealed(member_id, column, contact_id, value))
    }

    async fn open(
        &self,
        member_id: Uuid,
        column: &str,
        contact_id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<String> {
        let to = format!("{column}:{contact_id}:{member_id}:");
        let value = sealed
            .strip_prefix(to.as_bytes())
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

async fn roster_office(pool: &PgPool) -> TestResult<i64> {
    let load: i64 = sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id,
             office_watermark, member_watermark, changed_offices, inserted_rows, retired_rows, completes_load)
         VALUES (1, 1, '2099-01-01 00:00:00', '2099-01-01 00:00:00', 1, 1, 0, true) RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key,
             office_name, status_code, status_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), '합성 중개사무소', '1', '영업중', $3)",
    )
    .bind(ROSTER_KEY.0)
    .bind(ROSTER_KEY.1)
    .bind(load)
    .execute(pool)
    .await?;
    Ok(load)
}

/// The office's 대표 on the roster, licence `LICENSE`: the roster row's id.
async fn roster_representative(pool: &PgPool, load: i64) -> TestResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_member (sigungu_code, registration_no, registration_key,
             member_name, name_key, member_kind_name, license_no, license_key, position_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), $3, $3, '공인중개사', $4, $4, '대표', $5) RETURNING id",
    )
    .bind(ROSTER_KEY.0)
    .bind(ROSTER_KEY.1)
    .bind(ROSTER_NAME)
    .bind(LICENSE)
    .bind(load)
    .fetch_one(pool)
    .await?)
}

const ROSTER_NAME: &str = "합성 중개사";

/// A 소속공인중개사 of the office on the roster.
async fn roster_broker(pool: &PgPool, load: i64) -> TestResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_member (sigungu_code, registration_no, registration_key,
             member_name, name_key, member_kind_name, license_no, license_key, position_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), '합성 소속', '합성 소속', '공인중개사', '209999998', '209999998', '일반', $3)
         RETURNING id",
    )
    .bind(ROSTER_KEY.0)
    .bind(ROSTER_KEY.1)
    .bind(load)
    .fetch_one(pool)
    .await?)
}

/// A 중개보조원 of the office on the roster.
async fn roster_assistant(pool: &PgPool, load: i64) -> TestResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_member (sigungu_code, registration_no, registration_key,
             member_name, name_key, member_kind_name, position_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), '합성 보조', '합성 보조', '중개보조원', '일반', $3)
         RETURNING id",
    )
    .bind(ROSTER_KEY.0)
    .bind(ROSTER_KEY.1)
    .bind(load)
    .fetch_one(pool)
    .await?)
}

/// The member's identity verification on record: the HMAC of `ci` and the hash of the name it gave, or none kept.
async fn verified(pool: &PgPool, member_id: Uuid, ci: &str, name: Option<&str>) -> TestResult {
    let name_hash = match name {
        Some(name) => Some(name_hash(&TestVault, name).await?),
        None => None,
    };
    sqlx::query(
        "INSERT INTO member.identity_verification (member_id, ci_hmac, name_hash, verified_at) VALUES ($1, $2, $3, now())",
    )
    .bind(member_id)
    .bind(TestVault.identity(ci).await?)
    .bind(name_hash)
    .execute(pool)
    .await?;
    Ok(())
}

/// A sign-in directory without the directory: each move it is asked for, in order.
#[derive(Default)]
struct Moved(std::sync::Mutex<Vec<(String, String)>>);

impl Moved {
    fn taken(&self) -> Vec<(String, String)> {
        let mut asked = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *asked)
    }
}

#[async_trait]
impl Logins for Moved {
    async fn move_to(&self, from: &str, to: &str) -> anyhow::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((from.to_owned(), to.to_owned()));
        Ok(())
    }

    async fn set_active(&self, _user: &str, _active: bool) -> anyhow::Result<()> {
        Ok(())
    }
}

/// A sign-up's body; its verification token is the HTTP route's, and the store's call takes the CI's HMAC itself.
fn new_person() -> NewMember {
    NewMember {
        kind: MemberKind::Person,
        contact: NewContact {
            name: Some("합성 회원".to_owned()),
            email: Some("member@example.com".to_owned()),
            phone: None,
        },
        identity_token: String::new(),
        consents: Vec::new(),
    }
}

const LICENSE: &str = "209999999";

async fn member(pool: &PgPool, sub: &str, left: bool) -> TestResult<Uuid> {
    let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup)
         VALUES ($1, 1, $2, $3, $4, $5, 'lookup:01000000000')",
    )
    .bind(contact_id)
    .bind(member_id)
    .bind(sealed(member_id, "name", contact_id, "합성 회원"))
    .bind(sealed(member_id, "email", contact_id, "member@example.com"))
    .bind(sealed(member_id, "phone", contact_id, "010-0000-0000"))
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
            queries.member(&pool, &TestVault, "synthetic-sub-1").await,
            Err(PersonalReadError::Audit(_))
        ));
        // Now the test's login writes the member service's audit source here, as foundation_member does on AWS
        // (its audit_writer rows, as audit.source holds the chain's).
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;

        let me = queries
            .member(&pool, &TestVault, "synthetic-sub-1")
            .await?
            .ok_or("no member")?;
        assert_eq!(me["member_id"], member_id.to_string());
        assert_eq!(me["kind"], "person");
        assert_eq!(me["contact"]["email"], "member@example.com");
        assert_eq!(me["contact"]["name"], "합성 회원");
        assert_eq!(me["brokerages"][0]["brokerage_id"], office.to_string());
        assert_eq!(me["brokerages"][0]["role"], "broker");
        assert!(queries.member(&pool, &TestVault, "synthetic-sub-left").await?.is_none());
        assert!(queries.member(&pool, &TestVault, "no-such-sub").await?.is_none());
        // One audit event for the one answer that held a person's values, naming the member, never a value.
        let audited: Vec<(String, String, String, serde_json::Value)> = sqlx::query_as(
            "SELECT action, actor_subject, object_id, after FROM member.audit_event WHERE source = 'member'",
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
        // A member's own offices (GET /v1/members/me/brokerages): the one held now, none once it ends; none for a sign-in
        // that is no member, or whose member left.
        let mine = queries
            .memberships(&pool, "synthetic-sub-1")
            .await?
            .ok_or("no member")?;
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0]["brokerage_id"], office.to_string());
        assert!(queries
            .memberships(&pool, "synthetic-sub-left")
            .await?
            .is_none());
        assert!(queries.memberships(&pool, "no-such-sub").await?.is_none());
        hold(&pool, office, member_id, 2, false).await?;
        assert_eq!(
            queries.memberships(&pool, "synthetic-sub-1").await?,
            Some(Vec::new())
        );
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

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_signs_up_once() -> TestResult {
    run_in_disposable_database("member_sign_up", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let new = NewMember {
            kind: MemberKind::Person,
            contact: NewContact {
                name: Some("합성 회원".to_owned()),
                email: Some("member@example.com".to_owned()),
                phone: Some(" 010-0000-0000 ".to_owned()),
            },
            identity_token: String::new(),
            consents: Vec::new(),
        };

        let me = queries
            .sign_up(&pool, &TestVault, "synthetic-sub-1", &new, None)
            .await?
            .ok_or("no member")?;
        assert_eq!(me["kind"], "person");
        assert_eq!(me["contact"]["phone"], "010-0000-0000");
        assert_eq!(me["brokerages"], serde_json::json!([]));
        assert!(queries
            .sign_up(&pool, &TestVault, "synthetic-sub-1", &new, None)
            .await?
            .is_none());
        // Stored sealed to its contact, never as written; the phone beside the value it is found by.
        let (member_id, contact_id, phone, lookup): (Uuid, Uuid, Vec<u8>, Vec<u8>) = sqlx::query_as(
            "SELECT member_id, contact_id, phone, phone_lookup FROM member.contact_version",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(phone, sealed(member_id, "phone", contact_id, "010-0000-0000"));
        assert_eq!(lookup, b"lookup:01000000000");
        assert_eq!(
            queries
                .member_id(&pool, "synthetic-sub-1")
                .await?
                .map(|id| id.to_string()),
            me["member_id"].as_str().map(str::to_owned)
        );
        assert!(queries.member_id(&pool, "no-such-sub").await?.is_none());
        let created: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM member.audit_event WHERE source = 'member' AND action = 'member.create'",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(created, 1);
        // A synthetic member (identity.synthetic_members): no contact, and its mark alone stands in for a verification.
        let blank = NewContact { name: None, email: None, phone: None };
        let blank = NewMember { contact: blank, ..new };
        let load = Some(Proof::Synthetic("load"));
        let load = queries.sign_up(&pool, &TestVault, "synthetic-load-1", &blank, load).await?;
        let marked = queries.member_ref(&pool, "synthetic-load-1").await?.ok_or("no member")?;
        assert_eq!(Some(marked.0.to_string()), load.and_then(|m| m["member_id"].as_str().map(str::to_owned)));
        assert!(marked.1);
        assert!(!queries.member_ref(&pool, "synthetic-sub-1").await?.ok_or("no member")?.1);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One office's story, claim to invite to join, in order: split, each part would build the same state again.
#[allow(clippy::too_many_lines)]
async fn an_office_is_claimed_by_its_representative_and_its_people_join_by_its_invite_code(
) -> TestResult {
    run_in_disposable_database("member_office_claim", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let load = roster_office(&pool).await?;
        let roster_row = roster_representative(&pool, load).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let mut contract = schema()?;
        contract["x-member"]["claims"]["failures_per_day"] = 5.into();
        let queries = Queries::from_contract(&contract)?;
        let broker =
            VerifyRealEstateBroker::new(Arc::new(PgRealEstateBrokerRoster::new(pool.clone())), None);
        let representative = member(&pool, "synthetic-sub-1", false).await?;
        verified(&pool, representative, "synthetic-ci-1", Some("합성 중개사")).await?;
        let claim = |sub: &'static str, registration: &'static str, name: &'static str| {
            let (queries, pool, broker) = (&queries, &pool, &broker);
            async move {
                queries
                    .claim(pool, broker, &TestVault, sub, registration, name)
                    .await
            }
        };
        let join = |sub: &'static str, code: String, name: &'static str| {
            let (queries, pool, broker) = (&queries, &pool, &broker);
            async move {
                queries
                    .join(pool, broker, &TestVault, sub, &code, name)
                    .await
            }
        };
        assert!(matches!(
            claim("no-such-sub", ROSTER_KEY.1, "합성 중개사").await?,
            Claim::NotAMember
        ));
        // A name other than the one the member verified, though the office lists it, and an office that does not list
        // their own are refused and counted.
        assert!(matches!(
            claim("synthetic-sub-1", ROSTER_KEY.1, "합성 소속").await?,
            Claim::Refused(Refusal::NameMismatch)
        ));
        assert!(matches!(
            claim("synthetic-sub-1", "99999-2099-09999", "합성 중개사").await?,
            Claim::Refused(Refusal::NoMatch(checked)) if checked == vec!["registry"]
        ));
        for _ in 0..2 {
            let Claim::Joined(membership) =
                claim("synthetic-sub-1", ROSTER_KEY.1, "합성 중개사").await?
            else {
                return Err("the roster's representative did not join".into());
            };
            assert_eq!(membership["member_id"], representative.to_string());
            assert_eq!(membership["role"], "representative");
        }
        // The second claim added nothing; the one version names the roster row that proved it.
        let versions: Vec<(i32, Option<String>, Option<i64>)> = sqlx::query_as(
            "SELECT version, verified_by, verified_roster_member_id FROM member.brokerage_membership_version",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(versions, vec![(1, Some("registry".to_owned()), Some(roster_row))]);
        let office: Uuid =
            sqlx::query_scalar("SELECT brokerage_id FROM member.brokerage").fetch_one(&pool).await?;

        // A 소속공인중개사 the roster lists does not claim the office by its number: they join by its code.
        roster_broker(&pool, load).await?;
        let colleague = member(&pool, "synthetic-sub-2", false).await?;
        verified(&pool, colleague, "synthetic-ci-2", Some("합성 소속")).await?;
        assert!(matches!(
            claim("synthetic-sub-2", ROSTER_KEY.1, "합성 소속").await?,
            Claim::Refused(Refusal::NotRepresentative)
        ));
        assert!(queries.invite(&pool, "synthetic-sub-2", office, false).await?.is_none());
        let invite = queries
            .invite(&pool, "synthetic-sub-1", office, false)
            .await?
            .ok_or("the representative reads no invite")?;
        let first = invite["code"].as_str().ok_or("no code")?.to_owned();
        let again = queries
            .invite(&pool, "synthetic-sub-1", office, false)
            .await?
            .ok_or("the representative reads no invite")?;
        assert_eq!(again["code"], first.as_str());
        let Invited::Office(invited) = queries
            .invited(&pool, "synthetic-sub-2", &first.to_lowercase())
            .await?
        else {
            return Err("the code names no office".into());
        };
        assert_eq!(invited["brokerage_id"], office.to_string());
        assert_eq!(invited["office_name"], "합성 중개사무소");
        // Remade, the old code is taken no more.
        let remade = queries
            .invite(&pool, "synthetic-sub-1", office, true)
            .await?
            .ok_or("the representative remade no invite")?;
        let code = remade["code"].as_str().ok_or("no code")?.to_owned();
        assert_ne!(code, first);
        assert!(matches!(
            join("synthetic-sub-2", first.clone(), "합성 소속").await?,
            Claim::Refused(Refusal::UnknownInvite)
        ));
        for _ in 0..2 {
            let Claim::Joined(membership) =
                join("synthetic-sub-2", code.clone(), "합성 소속").await?
            else {
                return Err("the roster's broker did not join".into());
            };
            assert_eq!(membership["member_id"], colleague.to_string());
            assert_eq!(membership["role"], "broker");
        }
        assert!(queries.membership(&pool, office, colleague).await?.is_some());

        // A 중개보조원 the roster lists joins as one; a name the office does not list joins too, as the least role,
        // with no roster row named. Each version names the representative whose code it was.
        roster_assistant(&pool, load).await?;
        let assistant = member(&pool, "synthetic-sub-4", false).await?;
        verified(&pool, assistant, "synthetic-ci-4", Some("합성 보조")).await?;
        let Claim::Joined(membership) =
            join("synthetic-sub-4", code.clone(), "합성 보조").await?
        else {
            return Err("the roster's assistant did not join".into());
        };
        assert_eq!(membership["role"], "assistant");
        let stranger = member(&pool, "synthetic-sub-5", false).await?;
        verified(&pool, stranger, "synthetic-ci-5", Some("합성 아무개")).await?;
        let Claim::Joined(membership) =
            join("synthetic-sub-5", code.clone(), "합성 아무개").await?
        else {
            return Err("a name the roster does not list did not join".into());
        };
        assert_eq!(membership["role"], "assistant");
        let proof: Vec<(Option<String>, bool, Option<Uuid>)> = sqlx::query_as(
            "SELECT verified_by, verified_roster_member_id IS NOT NULL, decided_by \
             FROM member.brokerage_membership_current WHERE member_id = ANY($1) ORDER BY member_id",
        )
        .bind(vec![colleague, assistant, stranger])
        .fetch_all(&pool)
        .await?;
        let invite = Some("invite".to_owned());
        assert_eq!(
            proof,
            vec![
                (invite.clone(), true, Some(representative)),
                (invite.clone(), true, Some(representative)),
                (invite, false, Some(representative)),
            ]
        );

        // The representative sees their people, sets a role whatever the roster says, and takes one out.
        assert!(queries.office_members(&pool, &TestVault, "synthetic-sub-2", office).await?.is_none());
        let people = queries
            .office_members(&pool, &TestVault, "synthetic-sub-1", office)
            .await?
            .ok_or("the representative reads no people")?;
        let roles: Vec<&str> = people.iter().filter_map(|person| person["role"].as_str()).collect();
        assert_eq!(roles, ["representative", "broker", "assistant", "assistant"]);
        assert_eq!(people[1]["contact_hint"], "m***@e***.com");
        assert!(matches!(
            queries.change_member(&pool, "synthetic-sub-2", office, stranger, Some("broker")).await?,
            Changed::NotRepresentative
        ));
        assert!(matches!(
            queries.change_member(&pool, "synthetic-sub-1", office, stranger, Some("representative")).await?,
            Changed::Invalid
        ));
        assert!(matches!(
            queries.change_member(&pool, "synthetic-sub-1", office, representative, Some("broker")).await?,
            Changed::NoMember
        ));
        let Changed::Set(membership) =
            queries.change_member(&pool, "synthetic-sub-1", office, stranger, Some("broker")).await?
        else {
            return Err("the representative did not set a role".into());
        };
        assert_eq!(membership["role"], "broker");
        assert!(matches!(
            queries.change_member(&pool, "synthetic-sub-1", office, assistant, None).await?,
            Changed::Removed
        ));
        assert!(queries.membership(&pool, office, assistant).await?.is_none());
        assert!(matches!(
            queries.change_member(&pool, "synthetic-sub-1", office, assistant, None).await?,
            Changed::NoMember
        ));
        let decided: Vec<(String, bool, Option<Uuid>)> = sqlx::query_as(
            "SELECT role, active, decided_by FROM member.brokerage_membership_current \
             WHERE member_id = ANY($1) ORDER BY member_id",
        )
        .bind(vec![assistant, stranger])
        .fetch_all(&pool)
        .await?;
        assert_eq!(
            decided,
            vec![
                ("assistant".to_owned(), false, Some(representative)),
                ("broker".to_owned(), true, Some(representative)),
            ]
        );

        // A member with no verification on record, or one that kept no name (the old Gongzzang's), has nothing to
        // compare; one refused too often is stopped first.
        let unverified = member(&pool, "synthetic-sub-3", false).await?;
        assert!(matches!(
            join("synthetic-sub-3", code.clone(), "합성 소속").await?,
            Claim::NotVerified
        ));
        verified(&pool, unverified, "synthetic-ci-3", None).await?;
        for claimed in [
            join("synthetic-sub-3", code.clone(), "합성 소속").await?,
            claim("synthetic-sub-3", ROSTER_KEY.1, "합성 중개사").await?,
        ] {
            assert!(matches!(claimed, Claim::NotVerified), "{claimed:?}");
        }
        // The owner's temporary member claims by any name the roster lists as the 대표; a load member does not.
        for (sub, kind) in [("synthetic-load", "load"), ("synthetic-trial", "temporary")] {
            let marked = member(&pool, sub, false).await?;
            sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) VALUES ($1, $2)")
                .bind(marked)
                .bind(kind)
                .execute(&pool)
                .await?;
        }
        assert!(matches!(claim("synthetic-load", ROSTER_KEY.1, "합성 중개사").await?, Claim::NotVerified));
        assert!(matches!(claim("synthetic-trial", ROSTER_KEY.1, "합성 중개사").await?, Claim::Joined(_)));
        for _ in 0..3 {
            claim("synthetic-sub-1", ROSTER_KEY.1, "refused").await?;
        }
        assert!(matches!(
            claim("synthetic-sub-1", ROSTER_KEY.1, "합성 중개사").await?,
            Claim::NotNow(Reason::TooManyFailures)
        ));
        assert!(matches!(
            queries.invited(&pool, "synthetic-sub-1", &code).await?,
            Invited::NotNow(Reason::TooManyFailures)
        ));
        let audited: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM member.audit_event WHERE source = 'member' AND action LIKE 'brokerage.%' ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(
            audited,
            [
                "brokerage.claim_refused", "brokerage.claim_refused", "brokerage.claim", "brokerage.claim_refused",
                "brokerage.invite_made", "brokerage.invite_made", "brokerage.claim_refused", "brokerage.join",
                "brokerage.join", "brokerage.join", "brokerage.members_read", "brokerage.role_set",
                "brokerage.remove", "brokerage.claim", "brokerage.claim_refused", "brokerage.claim_refused",
                "brokerage.claim_refused",
            ]
        );
        let read = queries.brokerage(&pool, office).await?.ok_or("no office")?;
        assert_eq!(read["members"].as_array().map(Vec::len), Some(4));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_keeps_interests_and_reads_their_notifications() -> TestResult {
    run_in_disposable_database("member_inbox", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&pool, "synthetic-sub-owner", false).await?;
        let fan = member(&pool, "synthetic-sub-fan", false).await?;
        member(&pool, "synthetic-sub-left", true).await?;
        assert_eq!(queries.member_id(&pool, "synthetic-sub-fan").await?, Some(fan));
        assert_eq!(queries.member_id(&pool, "synthetic-sub-left").await?, None);

        // Taking twice keeps one version; dropping adds an inactive one, and taking again a third.
        let (new, interest) = queries.take_interest(&pool, fan, "listing", "lst_synthetic_1").await?;
        assert!(new);
        assert_eq!(interest["target_id"], "lst_synthetic_1");
        assert!(!queries.take_interest(&pool, fan, "listing", "lst_synthetic_1").await?.0);
        queries.take_interest(&pool, fan, "parcel", "9999999999999999999").await?;
        let held = queries.interests(&pool, fan, None).await?;
        assert_eq!(held.as_array().map(Vec::len), Some(2));
        let parcels = queries.interests(&pool, fan, Some("parcel")).await?;
        assert_eq!(parcels[0]["target_id"], "9999999999999999999");
        queries.drop_interest(&pool, fan, "listing", "lst_synthetic_1").await?;
        queries.drop_interest(&pool, fan, "listing", "lst_synthetic_1").await?;
        assert_eq!(queries.interests(&pool, fan, Some("listing")).await?, serde_json::json!([]));
        assert!(queries.take_interest(&pool, fan, "listing", "lst_synthetic_1").await?.0);
        let versions: Vec<(i32, bool)> = sqlx::query_as(
            "SELECT version, active FROM member.interest_version WHERE target_kind = 'listing' ORDER BY version",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(versions, vec![(1, true), (2, false), (3, true)]);

        // Every kind the contract names is one the store keeps; one person's news about one target is kept once.
        let tell = |kind: String| {
            sqlx::query(
                "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
                 VALUES ($1, $2, $3, 'listing', 'lst_synthetic_1') ON CONFLICT DO NOTHING",
            )
            .bind(Uuid::now_v7())
            .bind(owner)
            .bind(kind)
            .execute(&pool)
        };
        let schema = schema()?;
        let kinds = schema["$defs"]["Notification"]["properties"]["kind"]["enum"]
            .as_array()
            .ok_or("no notification kinds")?;
        for kind in kinds {
            tell(kind.as_str().ok_or("not a string")?.to_owned()).await?;
        }
        let told = i64::try_from(kinds.len())?;
        assert_eq!(queries.unread(&pool, owner).await?, told);
        let all = queries.notifications(&pool, owner, false, 50).await?;
        let all = all.as_array().ok_or("not a list")?;
        assert_eq!(i64::try_from(all.len())?, told);
        assert!(all[0]["read_at"].is_null());

        let first: Uuid = all[0]["notification_id"].as_str().ok_or("no id")?.parse()?;
        assert!(queries.read(&pool, owner, first).await?);
        assert!(queries.read(&pool, owner, first).await?);
        assert!(!queries.read(&pool, fan, first).await?);
        assert_eq!(queries.unread(&pool, owner).await?, told - 1);
        let unread = queries.notifications(&pool, owner, true, 50).await?;
        assert_eq!(unread.as_array().map(Vec::len).map(i64::try_from).transpose()?, Some(told - 1));
        assert_eq!(queries.read_all(&pool, owner, Some("listing_approved")).await?, 1);
        assert_eq!(queries.read_all(&pool, owner, None).await?, told - 2);
        assert_eq!(queries.read_all(&pool, owner, None).await?, 0);
        assert_eq!(queries.unread(&pool, owner).await?, 0);
        assert_eq!(queries.notifications(&pool, owner, false, 2).await?.as_array().map(Vec::len), Some(2));
        Ok(())
    })
    .await
}

/// An old, the current and a later third-party version, a marketing one, and two terms of service: a major old one
/// and a minor current one.
fn synthetic_terms() -> serde_json::Value {
    let third_party = |id: &str, from: &str, recipients: &[&str]| {
        let recipients: Vec<_> = recipients
            .iter()
            .map(|id| serde_json::json!({ "recipient_id": id, "name": "", "purpose": "", "items": ["연락처"], "retention": "" }))
            .collect();
        serde_json::json!({ "terms_id": id, "kind": "third_party", "title": "합성 제3자 제공", "effective_from": from,
            "major": true, "body": "합성 전문", "recipients": recipients, "refusal_right": "", "refusal_consequence": "" })
    };
    let other = |id: &str, kind: &str, from: &str, major: bool| {
        serde_json::json!({ "terms_id": id, "kind": kind, "title": "합성 판", "effective_from": from, "major": major,
            "body": "합성 전문", "recipients": [], "refusal_right": "", "refusal_consequence": "" })
    };
    serde_json::json!([
        third_party("third-party-old", "2000-01-01", &["recipient-a"]),
        third_party(
            "third-party-now",
            "2001-01-01",
            &["recipient-a", "recipient-b"]
        ),
        third_party(
            "third-party-later",
            "2999-01-01",
            &["recipient-a", "recipient-c"]
        ),
        other("marketing-now", "marketing", "2001-01-01", false),
        other("tos-old", "terms_of_service", "2000-01-01", true),
        other("tos-now", "terms_of_service", "2001-01-01", false)
    ])
}

/// Publishes `versions` as the console does, each a draft one staff member wrote and another approved; the store
/// takes an approval of a past day (the service refuses one).
async fn publish(pool: &PgPool, versions: &serde_json::Value) -> TestResult {
    for version in versions.as_array().ok_or("no versions")? {
        let draft_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.consent_terms_draft (draft_id, revision, terms_id, kind, effective_from, body, written_by) \
             VALUES ($1, 1, $2->>'terms_id', $2->>'kind', ($2->>'effective_from')::date, $2, 'synthetic-writer')",
        )
        .bind(draft_id)
        .bind(version)
        .execute(pool)
        .await?;
        sqlx::query(
            "INSERT INTO member.consent_terms_decision (draft_id, revision, decision, decided_by) \
             VALUES ($1, 1, 'approved', 'synthetic-approver')",
        )
        .bind(draft_id)
        .execute(pool)
        .await?;
        sqlx::query(
            "INSERT INTO member.consent_terms (terms_id, kind, effective_from, body) \
             VALUES ($1->>'terms_id', $1->>'kind', ($1->>'effective_from')::date, $1)",
        )
        .bind(version)
        .execute(pool)
        .await?;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_action_asks_only_its_kinds_until_consented_and_a_minor_version_carries_the_consent(
) -> TestResult {
    run_in_disposable_database("member_consent_actions", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        publish(&pool, &synthetic_terms()).await?;
        let queries = Queries::from_contract(&schema()?)?;
        let consenting = member(&pool, "synthetic-sub-consenting", false).await?;
        let old_only = member(&pool, "synthetic-sub-old", false).await?;
        let consent = |terms_id: &str, given: bool| NewConsent { terms_id: terms_id.to_owned(), given };
        let recorded = |answer| matches!(answer, Consented::Recorded(_));
        let open = |member, action: &'static str| {
            let queries = &queries;
            let pool = &pool;
            async move {
                let action = queries.action_terms(pool, action, Some(member)).await?.ok_or("no action")?;
                let ids = |key: &str| -> Vec<String> {
                    action[key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|terms| terms["terms_id"].as_str().map(str::to_owned))
                        .collect()
                };
                TestResult::<(bool, Vec<String>, Vec<String>)>::Ok((
                    action["published"] == true,
                    ids("required"),
                    ids("offered"),
                ))
            }
        };
        let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        // (published, required left, offered left): no privacy policy is published, so joining is closed.
        assert_eq!(open(consenting, "membership").await?, (false, ids(&["tos-now"]), ids(&["marketing-now"])));
        assert_eq!(open(consenting, "deal_request").await?, (true, ids(&["third-party-now"]), ids(&[])));
        assert!(queries.action_terms(&pool, "no_such_action", Some(consenting)).await?.is_none());
        assert!(recorded(queries.consent(&pool, consenting, &consent("third-party-now", true)).await?));
        assert_eq!(open(consenting, "deal_request").await?, (true, ids(&[]), ids(&[])));
        // A refusal is no consent: the offered version stays open.
        assert!(recorded(queries.consent(&pool, consenting, &consent("tos-now", true)).await?));
        assert!(recorded(queries.consent(&pool, consenting, &consent("marketing-now", false)).await?));
        assert_eq!(open(consenting, "membership").await?, (false, ids(&[]), ids(&["marketing-now"])));
        // The terms of service end only by leaving; a withdrawal from the third party asks it again at the request.
        assert!(matches!(
            queries.consent(&pool, consenting, &consent("tos-now", false)).await?,
            Consented::Required
        ));
        assert!(recorded(queries.consent(&pool, consenting, &consent("third-party-now", false)).await?));
        assert_eq!(open(consenting, "deal_request").await?, (true, ids(&["third-party-now"]), ids(&[])));
        // A consent to the old major version carries through the minor current one.
        sqlx::query(
            "INSERT INTO member.consent (consent_id, member_id, terms_id, given) VALUES ($1, $2, 'tos-old', true)",
        )
        .bind(Uuid::now_v7())
        .bind(old_only)
        .execute(&pool)
        .await?;
        assert_eq!(open(old_only, "membership").await?, (false, ids(&[]), ids(&["marketing-now"])));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_consents_to_the_current_terms_and_a_recipient_sees_only_those_who_did(
) -> TestResult {
    run_in_disposable_database("member_consent", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        publish(&pool, &synthetic_terms()).await?;

        let queries = Queries::from_contract(&schema()?)?;
        let current = queries.current_terms(&pool).await?;
        let mut ids: Vec<&str> = current
            .as_array()
            .ok_or("no terms")?
            .iter()
            .filter_map(|terms| terms["terms_id"].as_str())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, vec!["marketing-now", "third-party-now", "tos-now"]);
        assert_eq!(queries.terms_versions(&pool).await?.as_array().map(Vec::len), Some(6));

        let consenting = member(&pool, "synthetic-sub-consenting", false).await?;
        let withdrawn = member(&pool, "synthetic-sub-withdrawn", false).await?;
        let old_only = member(&pool, "synthetic-sub-old", false).await?;
        let consent = |terms_id: &str, given: bool| NewConsent { terms_id: terms_id.to_owned(), given };
        let recorded = |answer| matches!(answer, Consented::Recorded(_));
        assert!(recorded(queries.consent(&pool, consenting, &consent("third-party-now", true)).await?));
        assert!(recorded(queries.consent(&pool, withdrawn, &consent("third-party-now", true)).await?));
        assert!(recorded(queries.consent(&pool, withdrawn, &consent("third-party-now", false)).await?));
        // A consent goes to the current version only; a withdrawal to any published one.
        assert!(matches!(
            queries.consent(&pool, old_only, &consent("third-party-old", true)).await?,
            Consented::NotCurrent
        ));
        assert!(matches!(
            queries.consent(&pool, old_only, &consent("third-party-later", true)).await?,
            Consented::NotCurrent
        ));
        assert!(matches!(
            queries.consent(&pool, old_only, &consent("no-such-terms", false)).await?,
            Consented::NotCurrent
        ));
        assert!(recorded(queries.consent(&pool, old_only, &consent("third-party-old", false)).await?));
        let mine = queries.consents(&pool, consenting).await?;
        assert_eq!(mine[0]["terms_id"], "third-party-now");
        assert_eq!(mine[0]["given"], true);

        // The canary, made once however often the service starts, opens with its key and, consenting, is no one's
        // recipient.
        canary::make(&pool, &TestVault).await?;
        canary::make(&pool, &TestVault).await?;
        canary::check(&pool, &TestVault).await?;
        let the_canary = canary::id(&pool).await?;
        let canaries: i64 = sqlx::query_scalar("SELECT count(*) FROM member.contact_version WHERE member_id = $1")
            .bind(the_canary)
            .fetch_one(&pool)
            .await?;
        assert_eq!(canaries, 1);
        assert!(recorded(queries.consent(&pool, the_canary, &consent("third-party-now", true)).await?));

        let seen = queries.recipient_contacts(&pool, &TestVault, "recipient-b").await?;
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["member_id"], consenting.to_string());
        assert_eq!(seen[0]["name"], "합성 회원");
        // Listed only by a version that is not current yet: sees no one, and nothing is audited.
        assert!(queries.recipient_contacts(&pool, &TestVault, "recipient-c").await?.is_empty());
        let audited: Vec<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT action, after FROM member.audit_event WHERE source = 'member' AND action IN ('customer.read', 'member.consent') \
             ORDER BY occurred_at, event_id",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(audited.iter().filter(|(action, _)| action == "member.consent").count(), 5);
        let read = audited.iter().find(|(action, _)| action == "customer.read").ok_or("no read")?;
        assert_eq!(read.1["member_ids"], serde_json::json!([consenting.to_string()]));
        Ok(())
    })
    .await
}

/// What the erasure run passes for this store: each kept kind's days (`config/privacy-retention.contract.json`).
fn keep() -> Vec<(String, u16)> {
    vec![
        ("rejoin_check".to_owned(), 365),
        ("consent_record".to_owned(), 1095),
        ("ownership_document".to_owned(), 30),
    ]
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_leaving_members_consents_end_after_their_period() -> TestResult {
    run_in_disposable_database("member_consent_expiry", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let old = member(&pool, "sub-old", false).await?;
        let recent = member(&pool, "sub-recent", false).await?;
        let staying = member(&pool, "sub-staying", false).await?;
        let returned = member(&pool, "sub-returned", false).await?;
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at)
             SELECT member_id, 2, kind, contact_id, now() - make_interval(days => $3)
             FROM member.member_version WHERE member_id = $1 AND version = 1
             UNION ALL
             SELECT member_id, 2, kind, contact_id, now() - make_interval(days => $4)
             FROM member.member_version WHERE member_id = $2 AND version = 1",
        )
        .bind(old)
        .bind(recent)
        .bind(1096)
        .bind(1094)
        .execute(&pool)
        .await?;
        publish(
            &pool,
            &serde_json::json!([{ "terms_id": "third-party-1", "kind": "third_party", "title": "합성 제3자 제공",
                "effective_from": "2001-01-01", "major": true, "body": "합성 전문",
                "recipients": [{ "recipient_id": "recipient-a", "name": "", "purpose": "", "items": ["연락처"], "retention": "" }],
                "refusal_right": "", "refusal_consequence": "" }]),
        )
        .await?;
        sqlx::query(
            "INSERT INTO member.consent (consent_id, member_id, terms_id, given)
             SELECT gen_random_uuid(), member_id, 'third-party-1', true FROM member.member",
        )
        .execute(&pool)
        .await?;
        // They left as long ago as the first, and came back.
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at)
             SELECT member_id, 2 + n, kind, contact_id, CASE n WHEN 0 THEN now() - make_interval(days => 1096) END
             FROM member.member_version, generate_series(0, 1) n WHERE member_id = $1 AND version = 1",
        )
        .bind(returned)
        .execute(&pool)
        .await?;
        erasure::end_past(&pool, &MemoryPapers::default(), &keep()).await?;
        let mut kept: Vec<Uuid> = sqlx::query_scalar("SELECT member_id FROM member.consent")
            .fetch_all(&pool)
            .await?;
        kept.sort();
        let mut want = vec![recent, staying, returned];
        want.sort();
        assert_eq!(
            kept, want,
            "only a leaving past its period loses its consents"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_rejoin_check_ends_after_its_period() -> TestResult {
    run_in_disposable_database("member_rejoin_expiry", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let old = member(&pool, "sub-old", false).await?;
        let recent = member(&pool, "sub-recent", false).await?;
        sqlx::query(
            "INSERT INTO member.left_identity (member_id, ci_hmac, left_at)
             VALUES ($1, decode(repeat('ab', 32), 'hex'), now() - interval '366 days'),
                    ($2, decode(repeat('cd', 32), 'hex'), now() - interval '364 days')",
        )
        .bind(old)
        .bind(recent)
        .execute(&pool)
        .await?;
        // The run ends old checks even on a day no one is erased.
        erasure::end_past(&pool, &MemoryPapers::default(), &keep()).await?;
        let kept: Vec<Uuid> = sqlx::query_scalar("SELECT member_id FROM member.left_identity")
            .fetch_all(&pool)
            .await?;
        assert_eq!(kept, [recent]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_sign_in_is_a_leavers_once_its_member_left() -> TestResult {
    run_in_disposable_database("member_left_sign_in", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let leaving = member(&pool, "sub-leaving", false).await?;
        assert!(!Members::left(&pool, "sub-leaving").await?);
        erasure::left(&pool, &MemoryLedger::default(), leaving).await?;
        assert!(Members::left(&pool, "sub-leaving").await?);
        assert!(!Members::left(&pool, "sub-unknown").await?);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn a_leaving_is_kept_and_the_erasure_deletes_what_the_member_left_once() -> TestResult {
    run_in_disposable_database("member_erasure", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES
             ('member', session_user), ('erasure', session_user)",
        )
        .execute(&pool)
        .await?;
        let leaving = member(&pool, "sub-leaving", false).await?;
        let staying = member(&pool, "sub-staying", false).await?;
        let office = brokerage(&pool, ("99999", "erase-0001")).await?;
        hold(&pool, office, leaving, 1, true).await?;
        // The owner's temporary member, who goes on launch day: what they claimed and hold goes, the mark stays.
        sqlx::raw_sql(&format!(
            "INSERT INTO member.synthetic_member (member_id, kind) VALUES ('{leaving}', 'temporary');
             INSERT INTO member.business_claim (claim_id, member_id, business_no, start_date, trade_name, address)
             VALUES ('{0}', '{leaving}', '9999900001', '2020-01-01', '합성 상호', '예시도');
             INSERT INTO member.business (business_id, business_no) VALUES ('{0}', '9999900001');
             INSERT INTO member.business_membership_version (business_id, member_id, version, active, verified_by)
             VALUES ('{0}', '{leaving}', 1, true, 'nts');",
            Uuid::now_v7()
        ))
        .execute(&pool)
        .await?;
        sqlx::query(
            "INSERT INTO member.interest_version (member_id, target_kind, target_id, version, active)
             VALUES ($1, 'parcel', '9999910100100010000', 1, true), ($2, 'parcel', '9999910100100010000', 1, true)",
        )
        .bind(leaving)
        .bind(staying)
        .execute(&pool)
        .await?;
        // One notification to the leaving member (read), and one to the staying member that the leaving one caused.
        let (received, caused) = (Uuid::now_v7(), Uuid::now_v7());
        sqlx::query(
            "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, actor_member_id)
             VALUES ($1, $3, 'listing_approved', 'listing', 'l-1', NULL),
                    ($2, $4, 'listing_bookmarked', 'listing', 'l-2', $3)",
        )
        .bind(received)
        .bind(caused)
        .bind(leaving)
        .bind(staying)
        .execute(&pool)
        .await?;
        sqlx::query("INSERT INTO member.notification_read (notification_id) SELECT unnest($1::uuid[])")
            .bind([received, caused])
            .execute(&pool)
            .await?;
        // Each member's CI as its HMAC: two different 32-byte values.
        sqlx::query(
            "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at)
             VALUES ($1, decode(repeat('ab', 32), 'hex'), now()), ($2, decode(repeat('cd', 32), 'hex'), now())",
        )
        .bind(leaving)
        .bind(staying)
        .execute(&pool)
        .await?;

        // The old account each was made for, before their first version, and one more merged into the leaving one.
        sqlx::raw_sql("ALTER TABLE member.gongzzang_import DISABLE TRIGGER USER").execute(&pool).await?;
        sqlx::query(
            "INSERT INTO member.gongzzang_import (gongzzang_user_id, member_id, merged) VALUES \
             (gen_random_uuid(), $1, false), (gen_random_uuid(), $1, true), (gen_random_uuid(), $1, true), \
             (gen_random_uuid(), $2, false), (gen_random_uuid(), $2, true)",
        )
        .bind(leaving)
        .bind(staying)
        .execute(&pool)
        .await?;

        let (keys, papers, ledger) = (Shredded::default(), MemoryPapers::default(), MemoryLedger::default());
        erasure::left(&pool, &ledger, leaving).await?;
        erasure::left(&pool, &ledger, leaving).await?;
        assert_eq!(ledger.steps(leaving), [Step::Left], "a second leaving records nothing");
        let versions: Vec<(i32, bool)> = sqlx::query_as(
            "SELECT version, left_at IS NOT NULL FROM member.member_version WHERE member_id = $1 ORDER BY version",
        )
        .bind(leaving)
        .fetch_all(&pool)
        .await?;
        assert_eq!(versions, [(1, false), (2, true)], "a second leaving appends nothing");

        let (unknown, the_canary) = (Uuid::now_v7(), canary::id(&pool).await?);
        ledger.append(unknown, 1, Step::Left).await?;
        for left in [leaving, unknown] {
            ledger.age(left, 30);
        }
        let stores = Stores { pool: &pool, ledger: &ledger, keys: &keys, papers: &papers };
        let terms = Terms { after_leave_days: 30, at_once: &[], order: None };
        let lines = erasure::settle(&stores, &[leaving, unknown, the_canary, leaving], &terms).await?;
        assert_eq!((keys.taken(), papers.deleted()), (vec![leaving, unknown], vec![(leaving, None), (unknown, None)]), "never the canary's");
        assert_eq!(
            lines,
            [
                serde_json::json!({ "member_id": leaving, "zitadel_sub": "sub-leaving", "restored": false, "deleted": {
                    "notification_read": 2, "notification": 2, "interest_version": 1,
                    "listing_event": 0, "listing_report_event": 0, "brokerage_membership_version": 1, "brokerage_claim_failure": 0,
                    "identity_verification": 1, "business_claim_place": 0, "business_claim_decision": 0, "business_claim_review": 0, "business_claim": 1, "business_certificate": 0, "business_certificate_attempt": 0, "title_deed_place": 0, "title_deed_reading": 0, "listing_document": 0, "broker_document": 0, "member_suspension": 0, "business_membership_version": 1, "gongzzang_import": 2, "contact_version": 1 } }),
                serde_json::json!({ "member_id": unknown, "skipped": "unknown" }),
                serde_json::json!({ "member_id": the_canary, "skipped": "canary" }),
            ]
        );
        let accounts: Vec<(bool, i64)> = sqlx::query_as(
            "SELECT member_id = $1, count(*) FROM member.gongzzang_import GROUP BY 1 ORDER BY 1",
        )
        .bind(leaving)
        .fetch_all(&pool)
        .await?;
        assert_eq!(accounts, [(false, 2), (true, 1)], "every account merged into who left goes, the staying one's stay");
        let left: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM member.contact_version) + (SELECT count(*) FROM member.interest_version)
                  + (SELECT count(*) FROM member.identity_verification)",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(left, 3, "the staying member keeps their contact, interest and verification");
        let kept: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT member_id, encode(ci_hmac, 'hex') FROM member.left_identity",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(kept, [(leaving, "ab".repeat(32))], "the leaving's CI HMAC stays for the rejoin check");

        // A restored store forgot the leaving: the run appends it again, and deletes nothing more the second time.
        sqlx::query("DELETE FROM member.member_version WHERE member_id = $1 AND version = 2")
            .bind(leaving)
            .execute(&pool)
            .await?;
        let lines = erasure::settle(&stores, &[leaving], &terms).await?;
        assert_eq!(ledger.steps(leaving), [Step::Left, Step::Erasing], "its erasing is recorded once");
        assert_eq!(keys.taken(), [leaving], "a key a restore could not bring back is deleted again all the same");
        assert_eq!(lines[0]["restored"], serde_json::json!(true));
        assert!(lines[0]["deleted"]
            .as_object()
            .is_some_and(|deleted| deleted.values().all(|rows| rows == 0)));
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT source || ' ' || action FROM member.audit_event WHERE object_id = $1 ORDER BY event_id",
        )
        .bind(leaving.to_string())
        .fetch_all(&pool)
        .await?;
        assert_eq!(events, ["member member.withdraw", "erasure member.leave"]);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn one_person_is_one_member_and_a_second_sign_in_joins_its_logins() -> TestResult {
    run_in_disposable_database("member_link", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let (queries, logins, new) = (Queries::from_contract(&schema()?)?, Moved::default(), new_person());
        let (one, other) = (TestVault.identity("ci-one").await?, TestVault.identity("ci-other").await?);
        let up = |sub: &'static str, ci: Vec<u8>| {
            let (queries, logins, new, pool) = (&queries, &logins, &new, &pool);
            async move { queries.sign_up_verified(pool, &TestVault, logins, sub, new, (&ci, b"name")).await }
        };

        let SignUp::Joined(member) = up("synthetic-kakao", one.clone()).await? else {
            return Err("the first sign-in of a person is a new member".into());
        };
        let held: Vec<u8> =
            sqlx::query_scalar("SELECT ci_hmac FROM member.identity_verification WHERE member_id = $1::uuid")
                .bind(member["member_id"].as_str())
                .fetch_one(&pool)
                .await?;
        assert_eq!(held, one, "the verification is kept with the member, as its HMAC");
        // The same person with another provider: its logins join the member, and no second member is made.
        assert!(matches!(up("synthetic-naver", one.clone()).await?, SignUp::Linked));
        assert_eq!(logins.taken(), [("synthetic-naver".to_owned(), "synthetic-kakao".to_owned())]);
        assert!(queries.member_id(&pool, "synthetic-naver").await?.is_none());
        let linked: i64 =
            sqlx::query_scalar("SELECT count(*) FROM member.audit_event WHERE source = 'member' AND action = 'member.link'")
                .fetch_one(&pool)
                .await?;
        assert_eq!(linked, 1);
        // A sign-in that is a member stays as it is; another person is another member.
        assert!(matches!(up("synthetic-kakao", other.clone()).await?, SignUp::AlreadyMember));
        assert!(matches!(up("synthetic-google", other).await?, SignUp::Joined(_)));
        assert!(logins.taken().is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_person_who_left_signs_up_again_and_the_rejoin_check_finds_them() -> TestResult {
    run_in_disposable_database("member_rejoin", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let (queries, logins, new) = (Queries::from_contract(&schema()?)?, Moved::default(), new_person());
        // Erased: the rejoin check keeps the HMAC (left_identity), the verification is gone.
        let erased = member(&pool, "synthetic-erased", true).await?;
        sqlx::query(
            "INSERT INTO member.left_identity (member_id, ci_hmac, left_at) VALUES ($1, $2, now() - interval '10 days')",
        )
        .bind(erased)
        .bind(TestVault.identity("ci-erased").await?)
        .execute(&pool)
        .await?;
        let rejoining = TestVault.identity("ci-erased").await?;
        let SignUp::Joined(again) = queries
            .sign_up_verified(&pool, &TestVault, &logins, "synthetic-again", &new, (&rejoining, b"name"))
            .await?
        else {
            return Err("a person who left may sign up again".into());
        };
        let again = Uuid::parse_str(again["member_id"].as_str().ok_or("no member id")?)?;
        assert_eq!(queries.rejoined(&pool, again).await?, Some(erased), "a leaving resets no benefit or sanction");
        // Left, not erased yet: the verification and the sign-in are still theirs, so the sign-up waits for the erasure.
        let leaving = member(&pool, "synthetic-leaving", true).await?;
        verified(&pool, leaving, "ci-leaving", None).await?;
        let waiting = TestVault.identity("ci-leaving").await?;
        assert!(matches!(
            queries.sign_up_verified(&pool, &TestVault, &logins, "synthetic-soon", &new, (&waiting, b"name")).await?,
            SignUp::Leaving
        ));
        assert!(matches!(
            queries.sign_up_verified(&pool, &TestVault, &logins, "synthetic-leaving", &new, (&waiting, b"name")).await?,
            SignUp::Leaving
        ));
        assert!(logins.taken().is_empty());
        let stays = member(&pool, "synthetic-stays", false).await?;
        verified(&pool, stays, "ci-stays", None).await?;
        assert_eq!(queries.rejoined(&pool, stays).await?, None);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_put_a_member_in_an_office_and_take_them_out_on_the_documents_they_checked(
) -> TestResult {
    run_in_disposable_database("member_staff_office", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let broker = member(&pool, "synthetic-staff-broker", false).await?;
        let gone = member(&pool, "synthetic-staff-gone", true).await?;
        // Found by the phone on the documents, and the lookup is audited as the staff member's.
        let found = queries.staff_lookup(&pool, &TestVault, "staff-1", "010-0000-0000").await?;
        assert!(found.iter().any(|m| m["member_id"] == broker.to_string()));
        assert!(found.iter().all(|m| m["member_id"] != gone.to_string()), "a member who left is not found");
        let placement = StaffBrokeragePlacement {
            sigungu_code: ROSTER_KEY.0.to_owned(),
            registration_no: ROSTER_KEY.1.to_owned(),
            role: "broker".to_owned(),
            evidence: "합성 등록증 사본 확인".to_owned(),
        };
        assert!(queries.staff_place(&pool, "staff-1", gone, &placement).await?.is_none());
        let placed = queries
            .staff_place(&pool, "staff-1", broker, &placement)
            .await?
            .ok_or("a member is placed")?;
        assert_eq!(placed["verified_by"], "staff");
        assert_eq!(placed["active"], true);
        // Placing again in the same role adds no version.
        queries.staff_place(&pool, "staff-1", broker, &placement).await?;
        let brokerage_id = Uuid::parse_str(placed["brokerage_id"].as_str().ok_or("no office")?)?;
        let versions: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM member.brokerage_membership_version WHERE brokerage_id = $1 AND member_id = $2",
        )
        .bind(brokerage_id)
        .bind(broker)
        .fetch_one(&pool)
        .await?;
        assert_eq!(versions, 1);
        let (subject, memo): (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT staff_subject, staff_evidence FROM member.brokerage_membership_current \
             WHERE brokerage_id = $1 AND member_id = $2",
        )
        .bind(brokerage_id)
        .bind(broker)
        .fetch_one(&pool)
        .await?;
        assert_eq!((subject.as_deref(), memo.as_deref()), (Some("staff-1"), Some("합성 등록증 사본 확인")));
        assert_eq!(queries.staff_brokerages(&pool, broker).await?.ok_or("a member")?.len(), 1);
        assert!(queries.staff_remove(&pool, "staff-2", broker, brokerage_id, "합성 폐업 확인").await?);
        assert!(queries.staff_brokerages(&pool, broker).await?.ok_or("a member")?.is_empty());
        assert!(
            !queries.staff_remove(&pool, "staff-2", broker, brokerage_id, "합성 폐업 확인").await?,
            "nothing left to take out"
        );
        // The audit names who and which office, never the memo.
        let audited: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT action, actor_subject, after::text FROM member.audit_event WHERE source = 'member' \
             AND (action LIKE 'brokerage.staff_%' OR action = 'staff.member_lookup') ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        let actions: Vec<(&str, &str)> = audited.iter().map(|(a, s, _)| (a.as_str(), s.as_str())).collect();
        assert_eq!(
            actions,
            [
                ("staff.member_lookup", "staff:staff-1"),
                ("brokerage.staff_place", "staff:staff-1"),
                ("brokerage.staff_remove", "staff:staff-2")
            ]
        );
        assert!(audited.iter().all(|(_, _, after)| !after.contains("합성")));
        Ok(())
    })
    .await
}
