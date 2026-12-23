//! The old Gongzzang members' import on the migrated schema, with synthetic people in a synthetic copy, run as the
//! import role: the copy's columns are checked against a contract and its members read with their newest
//! verification; an active member becomes a Zitadel user and a person with a sealed contact and a CI HMAC, once; one
//! person (one CI) is one member and a shared e-mail one member's; a second run finds them unchanged, a changed e-mail
//! is a new contact version, a member the copy no longer holds as active is a leaving written to the ledger first,
//! once, and nothing of a member who left is written again. Their offices follow without verifying again: a broker
//! where the roster finds them, a business's 대표 when the tax office holds it open, once.

use std::collections::{BTreeMap, BTreeSet};

use tokio::sync::Mutex;

use async_trait::async_trait;
use catalog_application::verify_real_estate_broker::{BrokerRegister, BrokerRegisterError};
use catalog_domain::real_estate_broker::{BrokerMatch, BrokerVerifyQuery};
use chrono::{TimeZone, Utc};
use foundation_disposable_database::{
    login, run_in_disposable_database, run_in_production_database, TestResult,
};
use foundation_member_api::{
    business::{BusinessStatus, Registered},
    canary,
    certificate::ImportedReading,
    erasure::ErasureLedger,
    import::{self, Directory, OldBroker, OldBusiness, OldMember, OldOffices, Report},
    import_documents::{self, DocumentFolders, OldDocument, OldFiles},
    import_listings::{import_listings, read_listings, OldListing, Owners},
    vault::{phone_digits, MemberKeys, Vault},
};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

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
        no_ci: 0,
        brokerages: 0,
        businesses: 0,
        documents: 0,
        certificates: ImportedReading {
            read: 0,
            business_no: 0,
            start_date: 0,
            name: 0,
            valid: 0,
            verified: 0,
            not_verified: BTreeMap::new(),
        },
        listings: Owners {
            linked: 0,
            with_office: 0,
            office_not_here: 0,
            not_linked: BTreeMap::new(),
            other_manager: 0,
        },
    }
}

/// The old bucket: a file by its key under the documents' prefix.
struct TestOldFiles(BTreeMap<String, Vec<u8>>);

#[async_trait]
impl OldFiles for TestOldFiles {
    async fn get(&self, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self.0.get(key).cloned())
    }
}

/// The member bucket: each object kept, as (member, name, media type).
#[derive(Default)]
struct TestMemberFiles(Mutex<Vec<(Uuid, String, String)>>);

#[async_trait]
impl MemberKeys for TestMemberFiles {
    async fn get(&self, _: Uuid) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(None)
    }
    async fn create(&self, _: Uuid, _: &[u8]) -> anyhow::Result<bool> {
        Ok(true)
    }
    async fn shred(&self, _: Uuid, _: Option<&str>) -> anyhow::Result<()> {
        Ok(())
    }
    async fn keep(
        &self,
        member_id: Uuid,
        name: &str,
        _: Vec<u8>,
        media_type: &str,
    ) -> anyhow::Result<()> {
        self.0
            .lock()
            .await
            .push((member_id, name.to_owned(), media_type.to_owned()));
        Ok(())
    }
    async fn view_url(&self, _: Uuid, _: &str, _: std::time::Duration) -> anyhow::Result<String> {
        anyhow::bail!("the import opens no object")
    }
}

/// The roster: 홍길동 is the 대표 of office 99999-0000-00001, nobody else is anywhere.
struct TestRoster;

#[async_trait]
impl BrokerRegister for TestRoster {
    async fn find(
        &self,
        query: &BrokerVerifyQuery,
    ) -> Result<Option<BrokerMatch>, BrokerRegisterError> {
        Ok((query.name_key == "홍길동").then(|| BrokerMatch {
            member_kind_name: Some("공인중개사".to_owned()),
            position_name: Some("대표".to_owned()),
            registration_no: "99999-0000-00001".to_owned(),
            office_name: Some("예시공인중개사사무소".to_owned()),
            office_status_name: Some("영업중".to_owned()),
            data_reference_date: None,
            sigungu_code: Some("99999".to_owned()),
            roster_member_id: Some(1),
        }))
    }
}

/// The tax office: 9999900001 is open, 9999900002 closed, and every number it is asked is counted.
#[derive(Default)]
struct TestTaxOffice(Mutex<u32>);

#[async_trait]
impl BusinessStatus for TestTaxOffice {
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered> {
        *self.0.lock().await += 1;
        Ok(match business_no {
            "9999900001" => Registered::Open,
            "9999900002" => Registered::Closed,
            _ => Registered::NoMatch,
        })
    }
}

async fn count(pool: &PgPool, query: &str) -> sqlx::Result<i64> {
    sqlx::query_scalar(query).fetch_one(pool).await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_member_is_imported_once_and_follows_the_copy() -> TestResult {
    run_in_production_database("member_import", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let (vault, directory, ledger) = (TestVault, TestDirectory::default(), TestLedger::default());
        // The canary is in the store, as the service makes it at its start: the import neither counts nor touches it.
        canary::make(&login(&admin, "foundation_member").await?, &vault).await?;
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
        assert_eq!(count(&admin, "SELECT count(*) FROM member.identity_verification").await?, 4);
        assert_eq!(count(&admin, "SELECT count(*) FROM member.consent").await?, 0, "no consent moves");
        let sub: String = sqlx::query_scalar(
            "SELECT m.zitadel_sub FROM member.member m JOIN member.gongzzang_import g USING (member_id) \
             WHERE g.gongzzang_user_id = $1",
        )
        .bind(Uuid::from_u128(1))
        .fetch_one(&admin)
        .await?;
        assert_eq!(sub, "1");
        let merged = "SELECT count(*) FROM member.gongzzang_import a JOIN member.gongzzang_import b USING (member_id) \
                      WHERE a.merged AND a.gongzzang_user_id = '00000000-0000-0000-0000-000000000006' \
                        AND NOT b.merged AND b.gongzzang_user_id = '00000000-0000-0000-0000-000000000001'";
        assert_eq!(count(&admin, merged).await?, 1, "the other account of member 1 is kept as theirs");
        // Their other account closing at the old service is not their leaving.
        members[5].active = false;
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, Report { merged: 0, ..counted(0, 0, 4, 0, 4) });
        members[5].active = true;

        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 0, 4, 0, 4), "a second run finds them as they were");

        // Member 1 moves away from the shared e-mail; member 5 stays without one until they confirm theirs.
        members[0].email = Some("moved@example.com".to_owned());
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 1, 3, 0, 4));
        assert_eq!(count(&admin, "SELECT count(*) FROM member.contact_version").await?, 6, "a new version for one, beside the canary's");

        // The account member 1 was made for closes and their other one stays: they stay, and no one is made again.
        members[0].active = false;
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 0, 3, 0, 3));
        // With both closed they leave.
        members[5].active = false;
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, Report { merged: 0, ..counted(0, 0, 3, 1, 3) });
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, Report { merged: 0, ..counted(0, 0, 3, 0, 3) }, "a leaving is recorded once");
        let member_id: Uuid = sqlx::query_scalar("SELECT member_id FROM member.member_current WHERE left_at IS NOT NULL")
            .fetch_one(&admin)
            .await?;
        assert_eq!(*ledger.0.lock().await, [member_id], "the ledger first, once");
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT operation FROM member.audit_event WHERE source = 'member_import' AND object_id = $1 ORDER BY event_id",
        )
        .bind(member_id.to_string())
        .fetch_all(&admin)
        .await?;
        assert_eq!(events, ["create", "modify", "modify"]);

        // Once they left, nothing of them is written again, though the copy holds them active and changed.
        members[0].active = true;
        members[5].active = true;
        members[0].email = Some("again@example.com".to_owned());
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        let mut skipped_left = counted(0, 0, 3, 0, 3);
        skipped_left.skipped.insert("left".to_owned(), 1);
        assert_eq!(report, skipped_left);
        assert_eq!(count(&admin, "SELECT count(*) FROM member.contact_version").await?, 6, "none for who left");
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
async fn an_old_office_follows_its_member_without_verifying_again() -> TestResult {
    run_in_production_database("member_import_offices", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let (vault, directory, ledger) = (TestVault, TestDirectory::default(), TestLedger::default());
        let members = [
            person(1, true, Some("one@example.com"), 1, 9),
            person(2, true, Some("two@example.com"), 2, 9),
            person(3, true, Some("three@example.com"), 3, 9),
            person(4, true, Some("four@example.com"), 4, 9),
        ];
        import::import(&importer, &vault, &directory, &ledger, &members).await?;
        let broker = |n: u128, name: Option<&str>| OldBroker {
            user_id: Uuid::from_u128(n),
            registration_no: Some("99999-0000-00001".to_owned()),
            verified_name: name.map(str::to_owned),
        };
        let business = |n: u128, no: &str, representative: &str, held: bool| OldBusiness {
            user_id: Uuid::from_u128(n),
            business_no: Some(no.to_owned()),
            representative_name: Some(representative.to_owned()),
            verified_name: Some("홍길동".to_owned()),
            held,
        };
        let offices = OldOffices {
            brokers: vec![
                broker(1, Some("홍길동")),
                // The roster finds another name nowhere; a user the import did not make is nobody's.
                broker(3, Some("김철수")),
                broker(3, None),
                broker(9, Some("홍길동")),
                // Both a broker and a business owner: staff decide which place is theirs.
                broker(4, Some("홍길동")),
            ],
            businesses: vec![
                business(2, "999-99-00001", "홍길동", true),
                business(2, "9999900002", "홍길동", true),
                // A broker's name is no reason alone: the tax office does not hold this number.
                business(2, "9999900003", "홍길동", true),
                business(2, "9999900004", "김철수", true),
                business(2, "9999900005", "홍길동", false),
                business(2, "99999", "홍길동", true),
                business(4, "9999900001", "홍길동", true),
            ],
        };
        let tax_office = TestTaxOffice::default();
        let mut report = Report::default();
        import::import_offices(&importer, &TestRoster, &tax_office, &offices, &mut report).await?;
        assert_eq!((report.brokerages, report.businesses), (1, 1));
        let skipped: Vec<(&str, u64)> = report.skipped.iter().map(|(why, n)| (why.as_str(), *n)).collect();
        assert_eq!(
            skipped,
            [
                ("broker:broker_and_business", 1),
                ("broker:no_identity", 1),
                ("broker:no_match", 1),
                ("broker:not_a_member", 1),
                ("business:broker_and_business", 1),
                ("business:closed", 1),
                ("business:invalid_number", 1),
                ("business:not_representative", 1),
                ("business:not_verified_before", 1),
                ("business:unregistered", 1),
            ]
        );
        assert_eq!(*tax_office.0.lock().await, 3, "only who passed every other check is asked");
        let joined: Vec<(String, String, bool, Option<i64>)> = sqlx::query_as(
            "SELECT role, verified_by, pending, verified_roster_member_id FROM member.brokerage_membership_current",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(joined, [("representative".to_owned(), "gongzzang-import".to_owned(), false, Some(1))]);
        assert_eq!(
            count(&admin, "SELECT count(*) FROM member.business_membership_current WHERE active AND verified_by = 'gongzzang-import'").await?,
            1
        );
        assert_eq!(
            count(&admin, "SELECT count(*) FROM member.audit_event WHERE source = 'member_import' AND (after ? 'brokerage_id' OR after ? 'business_id')").await?,
            2
        );

        // A second run finds them in their offices and asks the tax office nothing more.
        let mut again = Report::default();
        import::import_offices(&importer, &TestRoster, &tax_office, &offices, &mut again).await?;
        assert_eq!((again.brokerages, again.businesses), (0, 0));
        assert_eq!(again.skipped.get("broker:already_held"), Some(&1));
        assert_eq!(again.skipped.get("business:already_held"), Some(&1));
        assert_eq!(*tax_office.0.lock().await, 5, "the closed and the unknown are asked again, the held one not");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_members_documents_are_kept_beside_their_key_once() -> TestResult {
    run_in_production_database("member_import_documents", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let members = [person(1, true, Some("one@example.com"), 1, 9)];
        import::import(&importer, &TestVault, &TestDirectory::default(), &TestLedger::default(), &members).await?;
        let folders = DocumentFolders {
            url: "s3://synthetic-old/documents/".to_owned(),
            business_registration: "business-registration/".to_owned(),
            broker: "broker-license/".to_owned(),
        };
        let old = TestOldFiles(BTreeMap::from([
            ("business-registration/a.pdf".to_owned(), b"%PDF-1.7 synthetic".to_vec()),
            ("broker-license/b.png".to_owned(), b"\x89PNG\r\n\x1a\nsynthetic".to_vec()),
            ("business-registration/c.html".to_owned(), b"<html>".to_vec()),
            ("business-registration/d.jpg".to_owned(), b"\xFF\xD8\xFFsynthetic".to_vec()),
            ("broker-license/d.jpg".to_owned(), b"\xFF\xD8\xFFother".to_vec()),
        ]));
        let document = |n: u128, kind: &str, key: &str| OldDocument {
            user_id: Uuid::from_u128(n),
            document_type: kind.to_owned(),
            file_key: key.to_owned(),
        };
        let documents = [
            document(1, "BUSINESS_REGISTRATION", "documents/business-registration/a.pdf"),
            // A bare key is looked for in each folder.
            document(1, "license", "b.png"),
            document(1, "BUSINESS_REGISTRATION", "documents/business-registration/c.html"),
            document(1, "OFFICE", "documents/broker-license/missing.jpg"),
            // A bare name in both folders may be anyone's.
            document(1, "license", "d.jpg"),
            document(9, "license", "b.png"),
        ];
        let files = TestMemberFiles::default();
        let mut report = Report::default();
        import_documents::import_documents(&importer, &files, &old, &folders, &documents, &mut report).await?;
        assert_eq!(report.documents, 2);
        let skipped: Vec<(&str, u64)> = report.skipped.iter().map(|(why, n)| (why.as_str(), *n)).collect();
        assert_eq!(
            skipped,
            [
                ("document:ambiguous", 1),
                ("document:no_file", 1),
                ("document:not_a_member", 1),
                ("document:unsupported_type", 1)
            ]
        );
        let certificates: Vec<(String, Option<String>, String, String)> = sqlx::query_as(
            "SELECT source, unread_reason, media_type, object_key FROM member.business_certificate",
        )
        .fetch_all(&admin)
        .await?;
        let documents_kept: Vec<(String, String, String)> =
            sqlx::query_as("SELECT document_type, media_type, object_key FROM member.broker_document")
                .fetch_all(&admin)
                .await?;
        assert_eq!(certificates.len(), 1);
        assert_eq!(
            (certificates[0].0.as_str(), certificates[0].1.as_deref(), certificates[0].2.as_str()),
            ("gongzzang-import", Some("not_read"), "application/pdf")
        );
        assert_eq!(documents_kept.len(), 1);
        assert_eq!((documents_kept[0].0.as_str(), documents_kept[0].1.as_str()), ("license", "image/png"));
        let kept: Vec<String> = files.0.lock().await.iter().map(|(_, name, _)| name.clone()).collect();
        assert_eq!(kept, [certificates[0].3.clone(), documents_kept[0].2.clone()], "each row names its file");
        assert!(kept[0].starts_with("certificates/") && kept[1].starts_with("broker-licenses/"));
        assert_eq!(
            count(&admin, "SELECT count(*) FROM member.audit_event WHERE source = 'member_import' AND after ? 'document_id'").await?,
            2
        );

        // A second run keeps no file again.
        let mut again = Report::default();
        import_documents::import_documents(&importer, &files, &old, &folders, &documents, &mut again).await?;
        assert_eq!(again.documents, 0);
        assert_eq!(files.0.lock().await.len(), 2);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_user_is_bound_only_to_a_member_the_import_makes() -> TestResult {
    run_in_production_database("member_import_bind", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        // A member who signed up on the new service: a member and their first version.
        let signed_up = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, 'sub-signed-up')",
        )
        .bind(signed_up)
        .execute(&admin)
        .await?;
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind) VALUES ($1, 1, 'person')",
        )
        .bind(signed_up)
        .execute(&admin)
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
             CREATE TABLE gz_core.broker_office (id uuid, broker_registration_number text);
             CREATE TABLE gz_core.broker_office_member (user_id uuid, broker_office_id uuid, license_file_key text);
             CREATE TABLE gz_core.business_office_document (business_office_id uuid, document_type text, file_key text);
             CREATE TABLE gz_core.broker_office_document (broker_office_id uuid, document_type text, file_key text);
             CREATE TABLE gz_core.business_office (id uuid, user_id uuid, business_registration_number text,
                 company_name text, representative_name text, business_registration_verified boolean, active boolean,
                 closed_at timestamptz, withdrawn_at timestamptz);
             INSERT INTO gz_core.broker_office VALUES ('00000000-0000-0000-0000-0000000000b1', ' 99999-0000-00001 ');
             INSERT INTO gz_core.broker_office_member VALUES
                 ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-0000000000b1', ' l.jpg '),
                 ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-0000000000b2', NULL),
                 ('00000000-0000-0000-0000-000000000003', '00000000-0000-0000-0000-0000000000b2', NULL);
             INSERT INTO gz_core.business_office_document VALUES
                 ('00000000-0000-0000-0000-0000000000c1', 'BUSINESS_REGISTRATION', 'documents/business-registration/a.pdf'),
                 ('00000000-0000-0000-0000-0000000000c2', NULL, ' ');
             INSERT INTO gz_core.broker_office_document VALUES
                 ('00000000-0000-0000-0000-0000000000b1', NULL, 'documents/broker-license/o.png'),
                 ('00000000-0000-0000-0000-0000000000b2', 'OFFICE', 'documents/broker-license/shared.png');
             INSERT INTO gz_core.business_office VALUES
                 ('00000000-0000-0000-0000-0000000000c1', '00000000-0000-0000-0000-000000000001', '9999900001',
                  '예시상사', '홍길동', true, true, NULL, NULL),
                 ('00000000-0000-0000-0000-0000000000c2', '00000000-0000-0000-0000-000000000001', '9999900002',
                  '예시공업', '홍길동', NULL, true, NULL, NULL);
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

        let offices = import::read_offices(&pool).await?;
        let broker = &offices.brokers[0];
        assert_eq!(broker.registration_no.as_deref(), Some("99999-0000-00001"));
        assert_eq!(broker.verified_name.as_deref(), Some("홍길동"), "the newest verification's name");
        let held: Vec<bool> = offices.businesses.iter().map(|business| business.held).collect();
        assert_eq!(held, [true, false], "a registration the old service never verified is not held");

        let documents = import_documents::read_documents(&pool).await?;
        let read: Vec<(&str, &str)> = documents
            .iter()
            .map(|document| (document.document_type.as_str(), document.file_key.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                ("unnamed", "documents/broker-license/o.png"),
                ("BUSINESS_REGISTRATION", "documents/business-registration/a.pdf"),
                ("license", "l.jpg"),
            ],
            "a blank key is no file; a type the old service left blank is unnamed; a shared office's papers go to no one"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn an_old_listing_becomes_its_authors_by_the_old_ids_alone() -> TestResult {
    run_in_production_database("member_import_listings", |pool| async move {
        let importer = login(&pool, "foundation_member_import").await?;
        let members = [
            person(1, true, Some("one@example.com"), 1, 9),
            person(2, true, Some("two@example.com"), 2, 9),
            person(3, true, Some("three@example.com"), 3, 9),
            person(4, false, Some("four@example.com"), 4, 9),
            // Member 1's other account.
            person(6, true, Some("other@example.com"), 1, 1),
        ];
        import::import(&importer, &TestVault, &TestDirectory::default(), &TestLedger::default(), &members).await?;
        let offices = OldOffices {
            brokers: vec![OldBroker {
                user_id: Uuid::from_u128(1),
                registration_no: Some("99999-0000-00001".to_owned()),
                verified_name: Some("홍길동".to_owned()),
            }],
            businesses: vec![OldBusiness {
                user_id: Uuid::from_u128(2),
                business_no: Some("9999900001".to_owned()),
                representative_name: Some("홍길동".to_owned()),
                verified_name: Some("홍길동".to_owned()),
                held: true,
            }],
        };
        import::import_offices(&importer, &TestRoster, &TestTaxOffice::default(), &offices, &mut Report::default()).await?;
        // The roster holds member 1's office open and another here closed; the tax office, a business here closed.
        sqlx::raw_sql(
            "INSERT INTO member.business (business_id, business_no) VALUES (gen_random_uuid(), '9999900002'); \
             INSERT INTO member.business_standing (business_id, standing) \
                 SELECT business_id, 'closed' FROM member.business WHERE business_no = '9999900002'",
        )
        .execute(&pool)
        .await?;
        sqlx::raw_sql(
            "INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) \
                 VALUES (gen_random_uuid(), '99999', '99999-0000-00002'); \
             WITH load AS (INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id, \
                     office_watermark, member_watermark, changed_offices, inserted_rows, retired_rows, completes_load) \
                 VALUES (1, 1, '2099-01-01 00:00:00', '2099-01-01 00:00:00', 2, 2, 0, true) RETURNING id) \
             INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, \
                 office_name, status_code, status_name, loaded_by_load_id) \
             SELECT '99999', o.no, replace(o.no, '-', ''), '합성 중개사무소', '1', o.status, load.id \
             FROM load, (VALUES ('99999-0000-00001', '영업중'), ('99999-0000-00002', '폐업')) AS o (no, status)",
        )
        .execute(&pool)
        .await?;

        let old = |n: u128, author: Option<u128>, registration_no: Option<&str>, business_no: Option<&str>| OldListing {
            listing_id: Uuid::from_u128(100 + n),
            author: author.map(Uuid::from_u128),
            // Listing 1 alone is managed by another than its author.
            manager: if n == 1 { Some(Uuid::from_u128(2)) } else { author.map(Uuid::from_u128) },
            office: registration_no.or(business_no).is_some(),
            registration_no: registration_no.map(str::to_owned),
            business_no: business_no.map(str::to_owned),
        };
        let listings = [
            old(1, Some(1), Some("99999-0000-00001"), None),
            old(2, Some(6), None, None),
            old(3, Some(2), None, Some("999-99-00001")),
            old(4, Some(3), Some("99999-0000-00009"), None),
            old(5, Some(1), Some("99999-0000-00002"), None),
            old(6, Some(4), None, None),
            old(7, None, None, None),
            old(8, Some(9), None, None),
            old(10, Some(1), None, Some("999-99-00002")),
            // The store does not hold it.
            old(9, Some(1), None, None),
        ];
        for listing in &listings[..9] {
            sqlx::query(
                "INSERT INTO listing.listing_version \
                     (listing_id, version, status, published_at, updated_at, contract, attributes) \
                 VALUES ($1, 1, 'published', now(), now(), 'c', '{\"visibility\": \"public\"}')",
            )
            .bind(listing.listing_id)
            .execute(&pool)
            .await?;
        }
        let why = |counts: &[(&str, u64)]| counts.iter().map(|(why, n)| ((*why).to_owned(), *n)).collect();
        let owners = import_listings(&importer, &members, &listings).await?;
        assert_eq!(
            owners,
            Owners {
                linked: 4,
                with_office: 2,
                office_not_here: 1,
                not_linked: why(&[
                    ("author_not_a_member", 1),
                    ("author_not_active", 1),
                    ("no_author", 1),
                    ("not_held", 1),
                    ("office_stopped", 2),
                ]),
                other_manager: 1,
            }
        );
        let owned: Vec<(Uuid, Uuid, bool, bool)> = sqlx::query_as(
            "SELECT c.listing_id, g.gongzzang_user_id, c.brokerage_id IS NOT NULL, c.business_id IS NOT NULL \
             FROM listing.listing_current c \
             JOIN member.gongzzang_import g ON g.member_id = c.owner_member_id AND NOT g.merged ORDER BY 1",
        )
        .fetch_all(&pool)
        .await?;
        let theirs = |n: u128, member: u128, office: bool, business: bool| {
            (Uuid::from_u128(100 + n), Uuid::from_u128(member), office, business)
        };
        assert_eq!(
            owned,
            [theirs(1, 1, true, false), theirs(2, 1, false, false), theirs(3, 2, false, true), theirs(4, 3, false, false)]
        );

        let again = import_listings(&importer, &members, &listings).await?;
        assert_eq!((again.linked, again.not_linked.get("already_owned")), (0, Some(&4)), "a second run finds them owned");

        // An account merged into a member gives the import no right to write that member.
        sqlx::query("UPDATE member.gongzzang_import SET merged = true WHERE member_id = \
                     (SELECT member_id FROM member.gongzzang_import WHERE gongzzang_user_id = $1)")
            .bind(Uuid::from_u128(3))
            .execute(&pool)
            .await?;
        let refused = sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind) \
             SELECT member_id, 2, 'person' FROM member.gongzzang_import WHERE gongzzang_user_id = $1",
        )
        .bind(Uuid::from_u128(3))
        .execute(&importer)
        .await;
        assert!(refused.is_err(), "the import role writes only the members it made");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_listing_is_read_with_its_offices_number() -> TestResult {
    run_in_disposable_database("member_import_listing_copy", |pool| async move {
        sqlx::raw_sql(
            "CREATE SCHEMA gz_core;
             CREATE TABLE gz_core.broker_office (id uuid, broker_registration_number text);
             CREATE TABLE gz_core.business_office (id uuid, business_registration_number text);
             CREATE TABLE gz_core.sale_property (id uuid, author_user_id uuid, manager_user_id uuid, office_id uuid);
             INSERT INTO gz_core.broker_office VALUES ('00000000-0000-0000-0000-0000000000b1', '99999-0000-00001');
             INSERT INTO gz_core.business_office VALUES ('00000000-0000-0000-0000-0000000000c1', '9999900001');
             INSERT INTO gz_core.sale_property VALUES
                 ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-0000000000a1',
                  '00000000-0000-0000-0000-0000000000a2', '00000000-0000-0000-0000-0000000000b1'),
                 ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-0000000000a1', NULL,
                  '00000000-0000-0000-0000-0000000000c1'),
                 ('00000000-0000-0000-0000-000000000003', NULL, NULL, NULL);",
        )
        .execute(&pool)
        .await?;
        let read: Vec<_> = read_listings(&pool)
            .await?
            .into_iter()
            .map(|old| {
                (old.author.is_some(), old.manager.is_some(), old.office, old.registration_no, old.business_no)
            })
            .collect();
        assert_eq!(
            read,
            [
                (true, true, true, Some("99999-0000-00001".to_owned()), None),
                (true, false, true, None, Some("9999900001".to_owned())),
                (false, false, false, None, None),
            ]
        );
        Ok(())
    })
    .await
}
