//! A business claim on the migrated schema with a synthetic member and a fake tax office: the member's own identity
//! verification and an open business whose number, opening date, 대표, trade name and address all match make a claim
//! that waits for its address's place; another person, a malformed number, the wrong 대표 and a closed or suspended
//! business are refused and counted with office claims toward one daily limit. A placed claim is decided once: a broker
//! office's refused, one whose business another member represents left to staff, the rest joined. Staff put a member
//! in a business on documents they checked, and take them out, each with one audit event and never the memo. A member
//! of an office claims no business, and a business's member claims or joins no office.

mod shared;

use std::sync::Arc;

use async_trait::async_trait;
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::business::{
    Agent, Asked, BusinessClaim, BusinessClaimed, BusinessRefusal, BusinessRegistry, Registered,
    StaffBusinessPlacement,
};
use foundation_member_api::business_review::{BusinessDecided, StaffBusinessDecision};
use foundation_member_api::certificate::Line;
use foundation_member_api::erasure;
use foundation_member_api::papers::{self, waits, Masked, PaperId};
use foundation_member_api::roster::PgRealEstateBrokerRoster;
use foundation_member_api::title_deed::{self, ownership, title_deed_opened};
use foundation_member_api::vault::{MemberKeys, Vault};
use foundation_member_api::{schema, Claim, Queries, Reason, Refusal};
use shared::{papers as kept_in, MemoryPapers, NoReader};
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

/// A member signed in as `sub` whose identity verification on record is `ci`'s, its name 합성 대표 (their contact is
/// not read here).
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
    // Every synthetic member's verified name is 합성 대표, as the agency returned it.
    sqlx::query(
        "INSERT INTO member.identity_verification (member_id, ci_hmac, name_hash, verified_at) VALUES ($1, $2, $3, now())",
    )
    .bind(member_id)
    .bind(TestVault.identity(ci).await?)
    .bind(TestVault.identity("name:합성대표").await?)
    .execute(pool)
    .await?;
    Ok(member_id)
}

/// A tax office without the tax office: `99999000NN` opened 2020-01-01 under `합성 대표` at an address of 예시시 stands
/// as its last digit says (1, 4, 5 and 6 open, 2 suspended, 3 closed), anything else is no match.
struct FakeRegistry;

#[async_trait]
impl BusinessRegistry for FakeRegistry {
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered> {
        let opened =
            chrono::NaiveDate::from_ymd_opt(2020, 1, 1).ok_or_else(|| anyhow::anyhow!("a date"))?;
        let matches = asked.start_date == opened
            && asked.name == "합성 대표"
            && (asked.address.is_empty() || asked.address.starts_with("예시도 예시시"))
            // The synthetic businesses' 주업태 is 부동산업: any other given is the tax office's mismatch.
            && (asked.sector.is_empty() || asked.sector == "부동산업");
        Ok(
            match (asked.business_no.strip_prefix("99999000"), matches) {
                (Some("01" | "04" | "05" | "06" | "07"), true) => Registered::Open,
                (Some("02"), true) => Registered::Suspended,
                (Some("03"), true) => Registered::Closed,
                _ => Registered::NoMatch,
            },
        )
    }
}

/// Another member the old Gongzzang's import placed as the 대표 of business `business_no`: the member and the business.
async fn imported_representative(pool: &PgPool, business_no: &str) -> TestResult<(Uuid, Uuid)> {
    let imported = member(pool, "synthetic-sub-3", "synthetic-ci-3").await?;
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

/// The synthetic address every claim gives, with its 동·층·호.
const ADDRESS: &str = "예시도 예시시 예시로 99, 3층 301호";

fn business_claim(business_no: &str, start_date: &str, representative: &str) -> BusinessClaim {
    BusinessClaim {
        business_no: business_no.to_owned(),
        start_date: start_date.to_owned(),
        trade_name: "합성 상회".to_owned(),
        address: ADDRESS.to_owned(),
        main_sector: String::new(),
        main_item: String::new(),
        representative_name: representative.to_owned(),
        agent: None,
        corp_no: None,
        certificate_id: None,
    }
}

/// A document of `document_type` the member `member_id` uploaded: its id.
async fn document(pool: &PgPool, member_id: Uuid, document_type: &str) -> TestResult<Uuid> {
    let document_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO member.broker_document (document_id, member_id, document_type, object_key, sha256, media_type, bytes) \
         VALUES ($1, $2, $3, 'business-documents/' || $1, encode(sha256(convert_to($1::text, 'UTF8')), 'hex'), 'image/png', 1)",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(document_type)
    .execute(pool)
    .await?;
    Ok(document_id)
}

/// The place the lane gives the claim `claim_id`: `place_id`, or why none.
async fn placed(pool: &PgPool, claim_id: &str, place_id: Option<&str>) -> TestResult {
    sqlx::query(
        "INSERT INTO member.business_claim_place (claim_id, place_id, place_unresolved_reason) \
         VALUES ($1::uuid, $2, CASE WHEN $2 IS NULL THEN 'unresolved' END)",
    )
    .bind(claim_id)
    .bind(place_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// An open roster office at the place `place_id` and the claims' 동·층·호, its 대표 `representative`.
async fn roster_office(
    pool: &PgPool,
    registration_no: &str,
    place_id: &str,
    representative: &str,
) -> TestResult {
    let load: i64 = sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id,
             office_watermark, member_watermark, changed_offices, inserted_rows, retired_rows, completes_load)
         VALUES (1, 1, '2099-01-01 00:00:00', '2099-01-01 00:00:00', 1, 1, 0, true) RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key,
             office_name, status_code, status_name, representative_name, place_id, address_unit, loaded_by_load_id)
         VALUES ('99999', $1, $1, '합성 중개사무소', '1', '영업중', $2, $3, '3층 301호', $4)",
    )
    .bind(registration_no)
    .bind(representative)
    .bind(place_id)
    .bind(load)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One claim's story from refusals to decisions, in order.
#[allow(clippy::too_many_lines)]
async fn a_business_is_claimed_by_its_verified_owner_while_the_tax_office_finds_it_open(
) -> TestResult {
    run_in_disposable_database("member_business_claim", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let mut contract = schema()?;
        contract["x-member"]["claims"]["failures_per_day"] = 5.into();
        let queries = Queries::from_contract(&contract)?;
        let owner = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        let claim = |sub: &'static str, no: &'static str, date: &'static str, name: &'static str| {
            let (queries, pool) = (&queries, &pool);
            async move {
                queries
                    .claim_business(pool, Some(&FakeRegistry), &TestVault, sub, &business_claim(no, date, name))
                    .await
            }
        };
        assert!(matches!(
            queries
                .claim_business(&pool, None, &TestVault, "synthetic-sub-1", &business_claim("9999900001", "2020-01-01", "x"))
                .await?,
            BusinessClaimed::Unavailable
        ));
        assert!(matches!(claim("no-such-sub", "9999900001", "2020-01-01", "합성 대표").await?, BusinessClaimed::NotAMember));
        // A name other than the one the member verified, a malformed number, a wrong date and a closed business are
        // refused.
        assert!(matches!(
            claim("synthetic-sub-1", "9999900001", "2020-01-01", "다른 이름").await?,
            BusinessClaimed::Refused(BusinessRefusal::NameMismatch)
        ));
        assert!(matches!(
            claim("synthetic-sub-1", "99999-00001", "2020-01-01", "합성 대표").await?,
            BusinessClaimed::Refused(BusinessRefusal::Invalid)
        ));
        assert!(matches!(
            claim("synthetic-sub-1", "9999900001", "2020-01-02", "합성 대표").await?,
            BusinessClaimed::Refused(BusinessRefusal::NoMatch(_))
        ));
        assert!(matches!(
            claim("synthetic-sub-1", "9999900003", "2020-01-01", "합성 대표").await?,
            BusinessClaimed::Refused(BusinessRefusal::Closed)
        ));
        // The old Gongzzang's import placed another member as this business's 대표 without its opening date: a
        // verified claim is no other 대표's, and its join takes the imported member's place.
        let (imported, business) = imported_representative(&pool, "9999900001").await?;
        // Confirmed: the claim waits for its place, and nothing joins before it is decided.
        let BusinessClaimed::Claimed(state) =
            claim("synthetic-sub-1", "9999900001", "2020-01-01", "합성 대표").await?
        else {
            return Err("the open business's claim was not kept".into());
        };
        assert_eq!(state["state"], "checking");
        assert_eq!(queries.decide_placed_claims(&pool).await?, 0);
        let kept: (String, Option<String>, Vec<String>) = sqlx::query_as(
            "SELECT trade_name, address_unit, named_offices FROM member.business_claim WHERE claim_id = $1::uuid",
        )
        .bind(state["claim_id"].as_str())
        .fetch_one(&pool)
        .await?;
        assert_eq!(kept, ("합성 상회".to_owned(), Some("3층 301호".to_owned()), vec![]));
        // An address the resolver could not place is no broker office's: the owner joins, once.
        placed(&pool, state["claim_id"].as_str().ok_or("no id")?, None).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        assert_eq!(queries.decide_placed_claims(&pool).await?, 0);
        let BusinessClaimed::Joined(membership) =
            claim("synthetic-sub-1", "9999900001", "2020-01-01", "합성 대표").await?
        else {
            return Err("the owner did not join".into());
        };
        assert_eq!(membership["member_id"], owner.to_string());
        assert_eq!(membership["business_no"], "9999900001");
        assert_eq!(membership["verified_by"], "nts");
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

        // Another person the tax office confirms as its 대표 takes the business over once placed: the owner leaves,
        // and is told.
        let successor = member(&pool, "synthetic-sub-2", "synthetic-ci-2").await?;
        let BusinessClaimed::Claimed(state) =
            claim("synthetic-sub-2", "9999900001", "2020-01-01", "합성 대표").await?
        else {
            return Err("the second 대표's claim was not kept".into());
        };
        assert_eq!(state["state"], "checking");
        placed(&pool, state["claim_id"].as_str().ok_or("no id")?, None).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        assert!(queries.business_membership(&pool, business, owner).await?.is_none());
        assert!(queries.business_membership(&pool, business, successor).await?.is_some());
        let told: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT kind, target_kind, target_id, detail->>'verified_by' FROM member.notification WHERE member_id = $1",
        )
        .bind(owner)
        .fetch_all(&pool)
        .await?;
        assert_eq!(told, [("business_taken_over".to_owned(), "business".to_owned(), business.to_string(), "nts".to_owned())]);

        // At an open roster office's place and 동·층·호, its 대표 the person: staff decide, the office their evidence.
        roster_office(&pool, "합성1", "place-of-office", "합성 대표").await?;
        let BusinessClaimed::Claimed(state) =
            claim("synthetic-sub-1", "9999900004", "2020-01-01", "합성 대표").await?
        else {
            return Err("the claim was not kept".into());
        };
        placed(&pool, state["claim_id"].as_str().ok_or("no id")?, Some("place-of-office")).await?;
        // A claim at another place joins.
        let BusinessClaimed::Claimed(elsewhere) =
            claim("synthetic-sub-1", "9999900005", "2020-01-01", "합성 대표").await?
        else {
            return Err("the claim was not kept".into());
        };
        placed(&pool, elsewhere["claim_id"].as_str().ok_or("no id")?, Some("another-place")).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 2);
        let claims = queries.business_claims(&pool, "synthetic-sub-1").await?.ok_or("no member")?;
        let states: Vec<(&str, &str)> = claims
            .iter()
            .filter_map(|claim| Some((claim["business_no"].as_str()?, claim["state"].as_str()?)))
            .collect();
        assert_eq!(states, [("9999900005", "joined"), ("9999900004", "named_in_building"), ("9999900001", "joined")]);
        let requests = queries.business_requests(&pool).await?;
        assert!(requests.iter().all(|request| request["test_member"] == false));
        let evidence: Vec<&serde_json::Value> = requests
            .iter()
            .filter(|request| request["outcome"] == "named_in_building")
            .map(|request| &request["roster_office"])
            .collect();
        assert_eq!(evidence, [&serde_json::json!({ "registration_no": "합성1", "units": "met" })]);
        // An address the resolver cannot place, for a roster office's 대표: staff check it, never passed unchecked.
        let BusinessClaimed::Claimed(unplaced) =
            claim("synthetic-sub-1", "9999900006", "2020-01-01", "합성 대표").await?
        else {
            return Err("the claim was not kept".into());
        };
        placed(&pool, unplaced["claim_id"].as_str().ok_or("no id")?, None).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        let newest = queries.business_claims(&pool, "synthetic-sub-1").await?.ok_or("no member")?;
        assert_eq!(newest[0]["state"], "address_unchecked");

        // The four refusals count with office claims toward one limit: the next refusal stops the member first.
        claim("synthetic-sub-1", "9999900002", "2020-01-01", "합성 대표").await?;
        assert!(matches!(
            claim("synthetic-sub-1", "9999900001", "2020-01-01", "합성 대표").await?,
            BusinessClaimed::NotNow(Reason::TooManyFailures)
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
                "business.claim", "business.claim_decided", "business.join", "business.import_superseded",
                "business.claim", "business.claim_decided", "business.join", "business.taken_over",
                "business.claim", "business.claim", "business.claim_decided", "business.claim_decided", "business.join",
                "business.claim", "business.claim_decided", "business.claim_refused",
            ]
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_decide_a_claim_left_to_them_once_and_the_approved_one_takes_the_business(
) -> TestResult {
    run_in_disposable_database("member_business_review", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let claim = |sub: &'static str, name: &'static str| {
            let (queries, pool) = (&queries, &pool);
            async move {
                queries
                    .claim_business(pool, Some(&FakeRegistry), &TestVault, sub, &business_claim("9999900001", "2020-01-01", name))
                    .await
            }
        };
        let owner = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        let BusinessClaimed::Claimed(first) = claim("synthetic-sub-1", "합성 대표").await? else {
            return Err("the owner's claim was not kept".into());
        };
        placed(&pool, first["claim_id"].as_str().ok_or("no id")?, None).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        // Two more people the tax office confirms as its 대표, each a roster office's 대표 whose address the resolver
        // cannot place, wait for staff.
        roster_office(&pool, "합성1", "place-of-office", "합성 대표").await?;
        let second = member(&pool, "synthetic-sub-2", "synthetic-ci-2").await?;
        let third = member(&pool, "synthetic-sub-3", "synthetic-ci-3").await?;
        let BusinessClaimed::Claimed(waiting) = claim("synthetic-sub-2", "합성 대표").await? else {
            return Err("the second claim was not kept".into());
        };
        let BusinessClaimed::Claimed(refused) = claim("synthetic-sub-3", "합성 대표").await? else {
            return Err("the third claim was not kept".into());
        };
        for left in [&waiting, &refused] {
            placed(&pool, left["claim_id"].as_str().ok_or("no id")?, None).await?;
        }
        assert_eq!(queries.decide_placed_claims(&pool).await?, 2);
        let requests = queries.business_requests(&pool).await?;
        let listed: Vec<(String, String)> = requests
            .iter()
            .filter_map(|request| Some((request["member_id"].as_str()?.to_owned(), request["outcome"].as_str()?.to_owned())))
            .collect();
        let unchecked = "address_unchecked".to_owned();
        assert_eq!(listed, [(second.to_string(), unchecked.clone()), (third.to_string(), unchecked)]);
        assert_eq!(requests[0]["representatives"], serde_json::json!([owner]));
        let decide = |claim_id: &serde_json::Value, approve: bool| {
            let (queries, pool) = (&queries, &pool);
            let claim_id = claim_id.as_str().and_then(|id| id.parse::<Uuid>().ok());
            async move {
                let decision = StaffBusinessDecision { approve, evidence: "등록증 확인".to_owned() };
                let decided = queries
                    .staff_decide_business_claim(pool, "staff-1", claim_id.ok_or("no id")?, &decision)
                    .await?;
                TestResult::Ok(decided)
            }
        };
        // Refused once: the claim says so, and it is decided no more.
        assert!(matches!(decide(&refused["claim_id"], false).await?, BusinessDecided::Rejected));
        assert!(matches!(decide(&refused["claim_id"], true).await?, BusinessDecided::NoRequest));
        let theirs = queries.business_claims(&pool, "synthetic-sub-3").await?.ok_or("no member")?;
        assert_eq!(theirs[0]["state"], "refused");
        assert!(queries.businesses(&pool, "synthetic-sub-3").await?.ok_or("no member")?.is_empty());
        // Approved: they take the business over, by staff, and the owner is let go and told.
        let BusinessDecided::Approved(membership) = decide(&waiting["claim_id"], true).await? else {
            return Err("the approved claim did not join".into());
        };
        assert_eq!(membership["member_id"], second.to_string());
        assert_eq!(membership["verified_by"], "staff");
        assert_eq!(queries.business_claims(&pool, "synthetic-sub-2").await?.ok_or("no member")?[0]["state"], "joined");
        assert!(queries.businesses(&pool, "synthetic-sub-1").await?.ok_or("no member")?.is_empty());
        let told: Vec<String> = sqlx::query_scalar(
            "SELECT detail->>'verified_by' FROM member.notification WHERE member_id = $1 AND kind = 'business_taken_over'",
        )
        .bind(owner)
        .fetch_all(&pool)
        .await?;
        assert_eq!(told, ["staff"]);
        // Each claim's member is told once what staff decided, about their claim.
        let decided: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT member_id, kind, target_id FROM member.notification WHERE target_kind = 'business_claim' \
             ORDER BY recorded_at, notification_id",
        )
        .fetch_all(&pool)
        .await?;
        let id = |claim: &serde_json::Value| claim["claim_id"].as_str().unwrap_or_default().to_owned();
        assert_eq!(
            decided,
            [
                (third, "business_claim_refused".to_owned(), id(&refused)),
                (second, "business_claim_approved".to_owned(), id(&waiting)),
            ]
        );
        assert!(queries.business_requests(&pool).await?.is_empty());
        // A claim no one left to staff is none of theirs.
        assert!(matches!(decide(&first["claim_id"], true).await?, BusinessDecided::NoRequest));
        let audited: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM member.audit_event WHERE source = 'member' AND action LIKE 'business.staff%' ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(audited, ["business.staff_reject", "business.staff_place"]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One agent's story from refusals to staff's approval, in order.
#[allow(clippy::too_many_lines)]
async fn a_company_agent_claims_with_their_own_documents_and_staff_hand_them_the_business(
) -> TestResult {
    run_in_disposable_database("member_business_agent", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        let BusinessClaimed::Claimed(first) = queries
            .claim_business(
                &pool,
                Some(&FakeRegistry),
                &TestVault,
                "synthetic-sub-1",
                &business_claim("9999900001", "2020-01-01", "합성 대표"),
            )
            .await?
        else {
            return Err("the owner's claim was not kept".into());
        };
        placed(&pool, first["claim_id"].as_str().ok_or("no id")?, None).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        // The agent names the 대표 the tax office knows; their own verification kept no name, and needs none.
        let agent = member(&pool, "synthetic-sub-2", "synthetic-ci-2").await?;
        sqlx::query("UPDATE member.identity_verification SET name_hash = NULL WHERE member_id = $1")
            .bind(agent)
            .execute(&pool)
            .await?;
        let (attorney, seal) = (
            document(&pool, agent, "power_of_attorney").await?,
            document(&pool, agent, "seal_certificate").await?,
        );
        let someone_elses = document(&pool, owner, "seal_certificate").await?;
        let as_agent = |power_of_attorney, seal_certificate| {
            let mut claim = business_claim("9999900001", "2020-01-01", "합성 대표");
            claim.agent = Some(Agent {
                power_of_attorney,
                seal_certificate,
            });
            claim
        };
        let claim = |claim: BusinessClaim| {
            let (queries, pool) = (&queries, &pool);
            async move {
                queries
                    .claim_business(
                        pool,
                        Some(&FakeRegistry),
                        &TestVault,
                        "synthetic-sub-2",
                        &claim,
                    )
                    .await
            }
        };
        // Another member's document, or the two swapped, is no agent's claim.
        assert!(matches!(
            claim(as_agent(attorney, someone_elses)).await?,
            BusinessClaimed::Refused(BusinessRefusal::Invalid)
        ));
        assert!(matches!(
            claim(as_agent(seal, attorney)).await?,
            BusinessClaimed::Refused(BusinessRefusal::Invalid)
        ));
        let mut filled = as_agent(attorney, seal);
        filled.certificate_id = Some(Uuid::now_v7());
        assert!(
            matches!(claim(filled).await?, BusinessClaimed::Refused(BusinessRefusal::Invalid)),
            "a certificate that is not theirs"
        );
        // Without the documents they claim as the 대표 themself, and no verified name of theirs bears that out: as a
        // member the old Gongzzang's import made, they verify first.
        assert!(matches!(
            claim(business_claim("9999900001", "2020-01-01", "합성 대표")).await?,
            BusinessClaimed::NotVerified
        ));
        let BusinessClaimed::Claimed(theirs) = claim(as_agent(attorney, seal)).await? else {
            return Err("the agent's claim was not kept".into());
        };
        placed(&pool, theirs["claim_id"].as_str().ok_or("no id")?, None).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        let requests = queries.business_requests(&pool).await?;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["outcome"], "delegated");
        assert_eq!(
            requests[0]["documents"],
            serde_json::json!({ "power_of_attorney": attorney, "seal_certificate": seal })
        );
        assert_eq!(
            queries
                .business_claims(&pool, "synthetic-sub-2")
                .await?
                .ok_or("no member")?[0]["state"],
            "delegated"
        );
        let decision = StaffBusinessDecision {
            approve: true,
            evidence: "위임장·인감증명서 확인".to_owned(),
        };
        let claim_id = theirs["claim_id"]
            .as_str()
            .ok_or("no id")?
            .parse::<Uuid>()?;
        // Not while one of its papers is not painted.
        for paper in [attorney, seal] {
            assert_eq!(queries.business_requests(&pool).await?[0]["papers_unpainted"], true);
            assert!(matches!(
                queries
                    .staff_decide_business_claim(&pool, "staff-1", claim_id, &decision)
                    .await?,
                BusinessDecided::Unpainted
            ));
            sqlx::query("INSERT INTO member.paper_masking (masking_id, document_id, pages) VALUES ($1, $1, 1)")
                .bind(paper)
                .execute(&pool)
                .await?;
        }
        assert_eq!(queries.business_requests(&pool).await?[0]["papers_unpainted"], false);
        let BusinessDecided::Approved(membership) = queries
            .staff_decide_business_claim(&pool, "staff-1", claim_id, &decision)
            .await?
        else {
            return Err("the agent's claim was not approved".into());
        };
        assert_eq!(membership["member_id"], agent.to_string());
        assert!(queries
            .businesses(&pool, "synthetic-sub-1")
            .await?
            .ok_or("no member")?
            .is_empty());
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

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_see_a_members_certificates_newest_first_with_a_link_and_each_look_is_audited(
) -> TestResult {
    run_in_disposable_database("member_staff_certificates", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let member_id = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        for (object, business_no, reason, at) in [
            ("certificates/older", None, Some("no_text"), "2026-01-01T00:00:00Z"),
            ("certificates/newer", Some("9999900001"), None, "2026-01-02T00:00:00Z"),
        ] {
            let certificate_id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO member.business_certificate (certificate_id, member_id, object_key, sha256, media_type, \
                 bytes, business_no, unread_reason, trade_name, sectors, items, recorded_at, evidence) \
                 VALUES ($1, $2, $3, repeat('0', 64), 'image/jpeg', 1, $4, $5, '합성 상회', '{제조업}', '{금속}', $6::timestamptz, \
                 jsonb_build_array(jsonb_build_object('field', 'trade_name', 'text', '합성 상회', 'confidence', 71.5, \
                 'left', 0.1, 'top', 0.2, 'width', 0.5, 'height', 0.03)))",
            )
            .bind(certificate_id)
            .bind(member_id)
            .bind(object)
            .bind(business_no)
            .bind(reason)
            .bind(at)
            .execute(&pool)
            .await?;
            let paper = Masked {
                pages: vec![Vec::new(); 2],
                waits_for: reason.map(|_| waits::UNREAD),
                ..Masked::default()
            };
            papers::record(&mut *pool.acquire().await?, PaperId::Certificate(certificate_id), &paper, None).await?;
        }
        let kept = kept_in(Arc::new(MemoryPapers::default()), Arc::new(NoReader));
        let seen = queries
            .staff_certificates(&pool, &kept, "staff-1", member_id)
            .await?
            .ok_or("the member was not found")?;
        for (at, name, masking) in [(0, "newer", "done"), (1, "older", "waiting")] {
            let link = |page| format!("https://example.invalid/{member_id}/certificates/{name}/{page}.jpg");
            assert_eq!(seen[at]["pages"], serde_json::json!([link(1), link(2)]));
            assert_eq!(seen[at]["masking"], masking);
        }
        assert_eq!(seen[0]["business_no"], "9999900001");
        assert_eq!(seen[0]["sectors"], serde_json::json!(["제조업"]));
        assert_eq!(seen[1]["unread_reason"], "no_text");
        assert_eq!(seen[0]["evidence"][0]["confidence"], 71.5);
        assert!(seen[0]["url_expires_at"].is_string());
        assert!(queries
            .staff_certificates(&pool, &kept, "staff-1", Uuid::now_v7())
            .await?
            .is_none());
        let audited: Vec<(String, String)> = sqlx::query_as(
            "SELECT actor_subject, object_id FROM member.audit_event \
             WHERE source = 'member' AND action = 'staff.certificate_view'",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(audited, [("staff:staff-1".to_owned(), member_id.to_string())]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_broker_office_is_found_by_its_confirmed_sector_or_in_its_building_and_a_unit_never_waits_for_staff(
) -> TestResult {
    run_in_disposable_database("member_broker_office_signals", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let queries = Queries::from_contract(&schema()?)?;
        member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        // An open office at 3층 301호 of the building, whose 대표 is the person.
        roster_office(&pool, "합성1", "place-of-office", "합성 대표").await?;
        let claim = |business_no: &'static str, change: fn(&mut BusinessClaim)| {
            let (queries, pool) = (&queries, &pool);
            async move {
                let mut asked = business_claim(business_no, "2020-01-01", "합성 대표");
                change(&mut asked);
                let BusinessClaimed::Claimed(state) = queries
                    .claim_business(pool, Some(&FakeRegistry), &TestVault, "synthetic-sub-1", &asked)
                    .await?
                else {
                    return Err("the claim was not kept".into());
                };
                TestResult::Ok(state["claim_id"].as_str().ok_or("no id")?.to_owned())
            }
        };
        // (1) A confirmed 주종목 of 부동산 중개, wherever the business is.
        let by_sector = claim("9999900004", |asked| {
            asked.main_sector = "부동산업".to_owned();
            asked.main_item = "부동산 중개".to_owned();
        })
        .await?;
        placed(&pool, &by_sector, Some("another-place")).await?;
        // A 주업태 the tax office does not confirm is asked again without: kept unconfirmed, and nothing says broker.
        let unconfirmed = claim("9999900001", |asked| {
            asked.main_sector = "제조업".to_owned();
            asked.main_item = "부동산 중개".to_owned();
        })
        .await?;
        placed(&pool, &unconfirmed, Some("another-place")).await?;
        // (2) A broker word in the trade name, in the office's building on another floor.
        let by_name = claim("9999900005", |asked| {
            asked.trade_name = "합성 공인중개사사무소".to_owned();
            asked.address = "예시도 예시시 예시로 99, 5층".to_owned();
        })
        .await?;
        placed(&pool, &by_name, Some("place-of-office")).await?;
        // (3) The person is the office's 대표: the same building with no 호 waits for staff; another 호 joins.
        let no_unit = claim("9999900006", |asked| asked.address = "예시도 예시시 예시로 99".to_owned()).await?;
        placed(&pool, &no_unit, Some("place-of-office")).await?;
        let next_door = claim("9999900007", |asked| asked.address = "예시도 예시시 예시로 99, 3층 302호".to_owned()).await?;
        placed(&pool, &next_door, Some("place-of-office")).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 5);
        let decided: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT c.business_no, d.outcome, d.matched_by, c.main_sector FROM member.business_claim c \
             JOIN member.business_claim_decision d USING (claim_id) ORDER BY c.business_no",
        )
        .fetch_all(&pool)
        .await?;
        let row = |no: &str, outcome: &str, matched_by: Option<&str>, sector: Option<&str>| {
            (no.to_owned(), outcome.to_owned(), matched_by.map(str::to_owned), sector.map(str::to_owned))
        };
        assert_eq!(
            decided,
            [
                row("9999900001", "joined", None, None),
                row("9999900004", "broker_office", Some("sector"), Some("부동산업")),
                row("9999900005", "broker_office", Some("trade_name"), None),
                row("9999900006", "named_in_building", None, None),
                row("9999900007", "joined", None, None),
            ]
        );
        Ok(())
    })
    .await
}

/// A certificate `member_id` uploaded, read clearly to say each `(field, text)` of `said`: its id.
async fn certificate(pool: &PgPool, member_id: Uuid, said: &[(&str, &str)]) -> TestResult<Uuid> {
    let certificate_id = Uuid::now_v7();
    let evidence: Vec<serde_json::Value> = said
        .iter()
        .map(
            |(field, text)| serde_json::json!({ "field": field, "text": text, "confidence": 99.0 }),
        )
        .collect();
    let business_no = said
        .iter()
        .find_map(|(field, text)| (*field == "business_no").then_some(*text));
    sqlx::query(
        "INSERT INTO member.business_certificate (certificate_id, member_id, object_key, sha256, media_type, \
         bytes, business_no, unread_reason, evidence) \
         VALUES ($1, $2, 'certificates/' || $1, repeat('0', 64), 'image/jpeg', 1, $3, \
                 CASE WHEN $3 IS NULL THEN 'no_number' END, $4)",
    )
    .bind(certificate_id)
    .bind(member_id)
    .bind(business_no)
    .bind(serde_json::Value::Array(evidence))
    .execute(pool)
    .await?;
    Ok(certificate_id)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One member's claims in order.
#[allow(clippy::too_many_lines)]
async fn a_claims_certificate_stands_for_what_the_tax_office_does_not_confirm() -> TestResult {
    run_in_disposable_database("member_claim_certificate", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        // An address the fake tax office does not hold.
        let claim = |business_no: &'static str, certificate_id: Option<Uuid>| {
            let (queries, pool) = (&queries, &pool);
            async move {
                let asked = BusinessClaim {
                    address: "합성시 합성로 1".to_owned(),
                    certificate_id,
                    ..business_claim(business_no, "2020-01-01", "합성 대표")
                };
                queries
                    .claim_business(
                        pool,
                        Some(&FakeRegistry),
                        &TestVault,
                        "synthetic-sub-1",
                        &asked,
                    )
                    .await
            }
        };
        let kept = |claimed: BusinessClaimed| {
            let pool = &pool;
            async move {
                let BusinessClaimed::Claimed(state) = claimed else {
                    return Err(format!("the claim was not kept: {claimed:?}").into());
                };
                let claim_id = state["claim_id"].as_str().ok_or("no id")?.to_owned();
                placed(pool, &claim_id, Some("a-place")).await?;
                TestResult::Ok(())
            }
        };
        let newest = || async {
            let claims = queries.business_claims(&pool, "synthetic-sub-1").await?;
            let claims = claims.ok_or("no member")?;
            TestResult::Ok(claims[0]["state"].as_str().ok_or("no state")?.to_owned())
        };
        // By hand it is told which field differs, and so is one of a business that closed.
        assert!(matches!(
            claim("9999900001", None).await?,
            BusinessClaimed::Refused(BusinessRefusal::NoMatch(fields)) if fields == ["address"]
        ));
        let says = |no: &'static str| [("business_no", no), ("address", "합성시  합성로 1")];
        let closed = certificate(&pool, owner, &says("9999900003")).await?;
        assert!(matches!(
            claim("9999900003", Some(closed)).await?,
            BusinessClaimed::Refused(BusinessRefusal::Closed)
        ));
        // Another number's certificate is a file picked by mistake.
        let of_1 = certificate(&pool, owner, &says("9999900001")).await?;
        assert!(matches!(
            claim("9999900004", Some(of_1)).await?,
            BusinessClaimed::Refused(BusinessRefusal::AnotherCertificate)
        ));
        // Its own, saying the address: the member joins, and the claim keeps what was not confirmed.
        kept(claim("9999900001", Some(of_1)).await?).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        assert_eq!(newest().await?, "joined");
        let unconfirmed: Vec<String> = sqlx::query_scalar(
            "SELECT unconfirmed FROM member.business_claim WHERE business_no = '9999900001'",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(unconfirmed, ["address"]);
        // Its 종목 says a broker office's.
        let mut said = says("9999900004").to_vec();
        said.push(("items", "부동산 중개"));
        let brokers = certificate(&pool, owner, &said).await?;
        kept(claim("9999900004", Some(brokers)).await?).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        assert_eq!(newest().await?, "broker_office");
        // One not read waits for staff, until a clearer photo makes its member the 대표.
        let blurred = certificate(&pool, owner, &[]).await?;
        kept(claim("9999900005", Some(blurred)).await?).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        assert_eq!(newest().await?, "unconfirmed");
        let waiting = queries.business_requests(&pool).await?;
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0]["unconfirmed"], serde_json::json!(["address"]));
        let clear = certificate(&pool, owner, &says("9999900005")).await?;
        kept(claim("9999900005", Some(clear)).await?).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        assert_eq!(newest().await?, "joined");
        assert!(queries.business_requests(&pool).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_offices_member_claims_no_business_and_a_businesss_member_joins_no_office() -> TestResult
{
    run_in_disposable_database("member_office_or_business", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)")
            .execute(&pool)
            .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let broker = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        let brokerage = Uuid::now_v7();
        sqlx::query("INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, '99999', '99999-2026-00001')")
            .bind(brokerage)
            .execute(&pool)
            .await?;
        sqlx::query(
            "INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active, pending, \
             verified_by, staff_subject, staff_evidence) VALUES ($1, $2, 1, 'broker', true, false, 'staff', 'staff-sub', '합성')",
        )
        .bind(brokerage)
        .bind(broker)
        .execute(&pool)
        .await?;
        let claimed = queries
            .claim_business(&pool, Some(&FakeRegistry), &TestVault, "synthetic-sub-1",
                &business_claim("9999900001", "2020-01-01", "합성 대표"))
            .await?;
        assert!(matches!(claimed, BusinessClaimed::Refused(BusinessRefusal::InOffice)), "{claimed:?}");

        // The business's 대표 is refused before anything is asked of the identity agency or the roster.
        let (representative, _) = imported_representative(&pool, "9999900004").await?;
        assert_ne!(representative, broker);
        let roster = VerifyRealEstateBroker::new(Arc::new(PgRealEstateBrokerRoster::new(pool.clone())), None);
        let claim = queries.claim(&pool, &roster, &TestVault, "synthetic-sub-3", "99999-2026-00001", "x").await?;
        assert!(matches!(claim, Claim::Refused(Refusal::InBusiness)), "{claim:?}");
        let join = queries.join(&pool, &roster, &TestVault, "synthetic-sub-3", "ABCDEFGH", "x").await?;
        assert!(matches!(join, Claim::Refused(Refusal::InBusiness)), "{join:?}");
        Ok(())
    })
    .await
}

/// A vault whose every member's verified name is 합성 대표, its hashes [`TestVault`]'s.
struct DeedVault;

#[async_trait]
impl Vault for DeedVault {
    async fn seal(&self, _: Uuid, _: &str, _: Uuid, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("a deed seals nothing")
    }
    async fn open(&self, _: Uuid, _: &str, _: Uuid, _: &[u8]) -> anyhow::Result<String> {
        Ok("합성 대표".to_owned())
    }
    async fn lookup(&self, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("a deed looks up no phone")
    }
    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>> {
        TestVault.identity(ci).await
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_see_a_listings_title_deed_read_and_its_owners_compared_with_the_lister_and_the_business(
) -> TestResult {
    run_in_disposable_database("member_title_deed", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)")
            .execute(&pool)
            .await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        let mut claim = business_claim("9999900001", "2020-01-01", "합성 대표");
        claim.corp_no = Some("110111-1234569".to_owned());
        let BusinessClaimed::Claimed(claimed) = queries
            .claim_business(&pool, Some(&FakeRegistry), &DeedVault, "synthetic-sub-1", &claim)
            .await?
        else {
            return Err("the claim was not kept".into());
        };
        placed(&pool, claimed["claim_id"].as_str().ok_or("no id")?, None).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        let business: Uuid = sqlx::query_scalar("SELECT business_id FROM member.business").fetch_one(&pool).await?;
        let listing = Uuid::now_v7();
        // A co-owned deed read, one the reader refused, and one that only arrived: the newest is shown first.
        let read = [
            "[토지] 예시도 예시시 예시동 1-1 고유번호 0000-0000-000000",
            "합성 대표 (공유자)",
            "700101-*******",
            "주식회사합성 (공유자) 110111-1234569",
        ]
        .map(|text| Line { text: text.to_owned(), confidence: 90.0, page: 1, ..Line::default() });
        for paper in [
            Some(Masked { pages: vec![Vec::new()], lines: read.to_vec(), ..Masked::default() }),
            Some(Masked { pages: vec![Vec::new()], waits_for: Some(waits::UNREAD), ..Masked::default() }),
            None,
        ] {
            let document_id = document(&pool, owner, "title_deed").await?;
            sqlx::query("INSERT INTO member.listing_document (document_id, listing_id) VALUES ($1, $2)")
                .bind(document_id)
                .bind(listing)
                .execute(&pool)
                .await?;
            if let Some(paper) = paper {
                let deed = title_deed::reading(&DeedVault, &paper).await?;
                let mut tx = pool.begin().await?;
                papers::record(&mut tx, PaperId::Document(document_id), &paper, None).await?;
                title_deed::record(&mut tx, document_id, deed).await?;
                tx.commit().await?;
            }
        }
        let store = kept_in(Arc::new(MemoryPapers::default()), Arc::new(NoReader));
        let seen = ownership(&pool, &store, "staff-1", listing, Some(business)).await?;
        let masking: Vec<&serde_json::Value> = seen.iter().map(|card| &card["masking"]).collect();
        assert_eq!(masking, ["running", "waiting", "done"]);
        assert_eq!(seen[0]["deed"]["state"], "reading");
        assert_eq!(seen[1]["deed"]["unread_reason"], "refused");
        let read = &seen[2]["deed"];
        assert_eq!(read["address"], "예시도 예시시 예시동 1-1");
        assert_eq!(
            read["owners"],
            serde_json::json!([
                { "is_lister": true, "is_representative": true },
                { "is_lister": false, "is_representative": false },
            ])
        );
        assert_eq!(read["is_company"], true);
        assert_eq!(read["corp_nos"], serde_json::json!(["1101111234569"]));
        // Its location waits for the lane, whose observer it moves; no owner's name is kept.
        assert!(read["place_id"].is_null());
        let kept: String = sqlx::query_scalar("SELECT row_to_json(r)::text FROM member.title_deed_reading r WHERE r.address IS NOT NULL")
            .fetch_one(&pool)
            .await?;
        assert!(!kept.contains("합성"), "{kept}");
        let audited: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM member.audit_event WHERE source = 'member' AND action = 'staff.document_view'",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(audited, 1);
        // The look is kept for the review it was in, and goes with the paper it was at.
        let now = chrono::Utc::now();
        let ago = now - chrono::TimeDelta::minutes(5);
        assert!(title_deed_opened(&pool, listing, ago).await?);
        assert!(!title_deed_opened(&pool, listing, now + chrono::TimeDelta::minutes(5)).await?, "opened before the review");
        assert!(!title_deed_opened(&pool, Uuid::now_v7(), ago).await?, "another listing's");
        // Their owner left: no one's to see while they wait for the erasure.
        foundation_member_api::erasure::left(&pool, owner).await?;
        assert!(ownership(&pool, &store, "staff-1", listing, Some(business))
            .await?
            .is_empty());
        sqlx::query("DELETE FROM member.listing_document").execute(&pool).await?;
        assert!(!title_deed_opened(&pool, listing, ago).await?);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn only_the_owners_temporary_member_claims_without_a_verification_and_staff_see_it_is_a_test(
) -> TestResult {
    run_in_disposable_database("member_trial_claim", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query("INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)")
            .execute(&pool)
            .await?;
        let queries = Queries::from_contract(&schema()?)?;
        roster_office(&pool, "합성1", "place-of-office", "합성 대표").await?;
        let claim = |sub: &'static str, business_no: &'static str| {
            let (queries, pool) = (&queries, &pool);
            async move {
                queries
                    .claim_business(pool, Some(&FakeRegistry), &TestVault, sub, &business_claim(business_no, "2020-01-01", "합성 대표"))
                    .await
            }
        };
        for (sub, ci, kind) in [
            ("synthetic-plain", "synthetic-ci-1", None),
            ("synthetic-load", "synthetic-ci-2", Some("load")),
            ("synthetic-trial", "synthetic-ci-3", Some("temporary")),
        ] {
            let unverified = member(&pool, sub, ci).await?;
            sqlx::query("DELETE FROM member.identity_verification WHERE member_id = $1")
                .bind(unverified)
                .execute(&pool)
                .await?;
            sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) SELECT $1, $2 WHERE $2 IS NOT NULL")
                .bind(unverified)
                .bind(kind)
                .execute(&pool)
                .await?;
        }
        for sub in ["synthetic-plain", "synthetic-load"] {
            assert!(matches!(claim(sub, "9999900001").await?, BusinessClaimed::NotVerified), "{sub}");
        }
        // The tax office is asked by the name written all the same, and the claim is decided as any other's.
        let BusinessClaimed::Claimed(state) = claim("synthetic-trial", "9999900001").await? else {
            return Err("the temporary member's claim was not kept".into());
        };
        placed(&pool, state["claim_id"].as_str().ok_or("no id")?, None).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        let requests = queries.business_requests(&pool).await?;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["test_member"], true);
        // One claim of a member's is answered at a time, so the day's limit counts each.
        let (one, other) = tokio::join!(
            claim("synthetic-trial", "9999900004"),
            claim("synthetic-trial", "9999900004")
        );
        let (kept, BusinessClaimed::NotNow(Reason::StillAnswering)) = (match (one?, other?) {
            (BusinessClaimed::Claimed(state), refused) | (refused, BusinessClaimed::Claimed(state)) => {
                (state, refused)
            }
            _ => return Err("neither claim was kept".into()),
        }) else {
            return Err("both claims were answered at once".into());
        };
        // Its mark is no proof, so a business another holds is theirs only when staff say so.
        let (_, held) = imported_representative(&pool, "9999900004").await?;
        placed(&pool, kept["claim_id"].as_str().ok_or("no id")?, Some("elsewhere")).await?;
        assert_eq!(queries.decide_placed_claims(&pool).await?, 1);
        assert_eq!(queries.business_requests(&pool).await?[1]["outcome"], "represented");
        let holders: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM member.business_membership_current WHERE business_id = $1 AND active",
        )
        .bind(held)
        .fetch_one(&pool)
        .await?;
        assert_eq!(holders, 1);
        Ok(())
    })
    .await
}

/// The members' keys, none of which is deleted here.
struct NoKeys;

#[async_trait]
impl MemberKeys for NoKeys {
    async fn get(&self, _: Uuid) -> anyhow::Result<Option<Vec<u8>>> {
        anyhow::bail!("no key is read")
    }
    async fn create(&self, _: Uuid, _: &[u8]) -> anyhow::Result<bool> {
        anyhow::bail!("no key is made")
    }
    async fn shred(&self, _: Uuid) -> anyhow::Result<()> {
        anyhow::bail!("no member is erased")
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_papers_go_once_its_listings_closed_and_its_claims_were_decided_their_days_before(
) -> TestResult {
    run_in_disposable_database("member_paper_expiry", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let owner = member(&pool, "synthetic-sub-1", "synthetic-ci-1").await?;
        // Closed 31 days ago, closed 29 days ago, and still shown.
        let (long_closed, just_closed, shown) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        for (listing, status, days) in [
            (long_closed, "published", 40),
            (long_closed, "closed", 31),
            (just_closed, "closed", 29),
            (shown, "published", 40),
        ] {
            sqlx::query(
                "INSERT INTO member.listing_event (event_id, listing_id, version, status, owner_member_id, occurred_at) \
                 VALUES ($1, $2::text, (SELECT count(*) + 1 FROM member.listing_event WHERE listing_id = $2::text), \
                         $3, $4, now() - make_interval(days => $5))",
            )
            .bind(Uuid::now_v7())
            .bind(listing)
            .bind(status)
            .bind(owner)
            .bind(days)
            .execute(&pool)
            .await?;
        }
        let mut papers = Vec::new();
        for listings in [vec![long_closed], vec![long_closed, shown], vec![just_closed]] {
            let document_id = document(&pool, owner, "title_deed").await?;
            for listing in listings {
                sqlx::query("INSERT INTO member.listing_document (document_id, listing_id) VALUES ($1, $2)")
                    .bind(document_id)
                    .bind(listing)
                    .execute(&pool)
                    .await?;
            }
            sqlx::query("INSERT INTO member.title_deed_reading (document_id, unread_reason) VALUES ($1, 'refused')")
                .bind(document_id)
                .execute(&pool)
                .await?;
            papers.push(document_id);
        }
        // An agent's claims: decided by staff 31 days ago, 29 days ago, and not yet.
        let mut decided = Vec::new();
        for reviewed in [Some(31), Some(29), None] {
            decided.push(agent_claim(&pool, owner, reviewed).await?);
        }
        // Uploads whose photo was kept: one a document has, one no document has, and one still going.
        for (photo, hours) in [(papers[1].to_string(), 25), ("left-behind".to_owned(), 25), ("going".to_owned(), 1)] {
            sqlx::query(
                "INSERT INTO member.business_certificate_attempt (member_id, kind, object_key, attempted_at) \
                 VALUES ($1, 'document', 'business-documents/' || $2, now() - make_interval(hours => $3))",
            )
            .bind(owner)
            .bind(photo)
            .bind(hours)
            .execute(&pool)
            .await?;
        }
        let keep = [("consent_record", 1095), ("rejoin_check", 365), ("ownership_document", 30)]
            .map(|(kind, days)| (kind.to_owned(), days));
        let kept_papers = MemoryPapers::default();
        assert!(erasure::erase(&pool, &NoKeys, &kept_papers, &[], &keep).await?.is_empty());
        // Only the paper on the one listing closed past its days and the papers of the one claim decided past them go,
        // each file first, then every row of it; the claim and its decision stay. The photo no document has goes too.
        let mut shredded = kept_papers.deleted();
        shredded.sort();
        let mut gone = [papers[0], decided[0].1[0], decided[0].1[1]];
        gone.sort();
        let gone = gone.iter().map(Uuid::to_string).chain(["left-behind".to_owned()]);
        assert_eq!(
            shredded,
            gone.map(|photo| (owner, Some(format!("business-documents/{photo}")))).collect::<Vec<_>>()
        );
        let stayed: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM member.business_claim c JOIN member.business_claim_review r USING (claim_id) \
             WHERE c.claim_id = $1 AND c.power_of_attorney IS NOT NULL",
        )
        .bind(decided[0].0)
        .fetch_one(&pool)
        .await?;
        assert_eq!(stayed, 1);
        papers.extend(decided[1..].iter().flat_map(|(_, documents)| *documents));
        let mut kept: Vec<Uuid> = sqlx::query_scalar(
            "SELECT document_id FROM member.broker_document UNION SELECT document_id FROM member.listing_document \
             UNION SELECT document_id FROM member.title_deed_reading",
        )
        .fetch_all(&pool)
        .await?;
        kept.sort();
        let mut want = papers[1..].to_vec();
        want.sort();
        assert_eq!(kept, want);
        // A second run ends nothing more.
        erasure::erase(&pool, &NoKeys, &kept_papers, &[], &keep).await?;
        assert!(kept_papers.deleted().is_empty());
        Ok(())
    })
    .await
}

/// An agent's claim of `owner` with its two papers, decided by staff `reviewed` days ago if at all.
async fn agent_claim(
    pool: &PgPool,
    owner: Uuid,
    reviewed: Option<i32>,
) -> TestResult<(Uuid, [Uuid; 2])> {
    let (claim_id, attorney, seal) = (
        Uuid::now_v7(),
        document(pool, owner, "power_of_attorney").await?,
        document(pool, owner, "seal_certificate").await?,
    );
    sqlx::query(
        "INSERT INTO member.business_claim (claim_id, member_id, business_no, start_date, trade_name, address, \
         power_of_attorney, seal_certificate) VALUES ($1, $2, '9999900001', '2020-01-01', '합성 상호', '예시도', $3, $4)",
    )
    .bind(claim_id)
    .bind(owner)
    .bind(attorney)
    .bind(seal)
    .execute(pool)
    .await?;
    if let Some(days) = reviewed {
        sqlx::query(
            "INSERT INTO member.business_claim_review (claim_id, approved, staff_subject, staff_evidence, reviewed_at) \
             VALUES ($1, true, 'staff-1', '합성', now() - make_interval(days => $2))",
        )
        .bind(claim_id)
        .bind(days)
        .execute(pool)
        .await?;
    }
    Ok((claim_id, [attorney, seal]))
}
