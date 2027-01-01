//! The old Gongzzang members' import on the migrated schema, with synthetic people in a synthetic copy, run as the
//! import role: the copy's columns are checked against a contract and its members read with their newest
//! verification; an active member becomes a person with a sealed contact and a CI HMAC and a Zitadel user, once; one
//! person (one CI) is one member and a shared e-mail one member's; a second run finds them unchanged, a changed e-mail
//! is a new contact version, a member the copy no longer holds as active is a leaving written to the ledger first,
//! once, and nothing of a member who left is written again. Their offices follow without verifying again: a broker
//! where the roster finds them, a business's 대표 when the tax office holds it open, once.

mod shared;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use tokio::sync::Mutex;

use async_trait::async_trait;
use catalog_application::verify_real_estate_broker::{BrokerRegister, BrokerRegisterError};
use catalog_domain::real_estate_broker::{BrokerMatch, BrokerVerifyQuery};
use chrono::{TimeZone, Utc};
use foundation_disposable_database::{
    login, run_in_disposable_database, run_in_production_database, TestResult,
};
use foundation_member_api::{
    canary,
    erasure::{come_back, Step},
    identity::{self, Recorded},
    import::{self, Directory, LeftOut, OldBroker, OldBusiness, OldMember, OldOffices, Report},
    import_businesses::Checks,
    import_documents::{
        self, import_documents, DocumentFolders, ImportedReading, OldDocument, OldFiles, Tools,
    },
    import_listings::{import_listings, read_listings, OldListing, Owners},
    import_logins::{OldLogin, Password},
    nts::{Asked, BusinessRegistry, BusinessStatus, Registered},
    organization::Kind,
    papers::{Area, Takes},
    schema,
    vault::{found_by, Vault},
};
use foundation_shared_kernel::{DocumentReadingId, ListingId, MemberId, OrganizationId};
use serde_json::json;
use shared::{
    claims, papers,
    rows::{self, load, organization, publish, roster_office, tax_office_says, third_party},
    service::{person as verified_person, NoLogins, Rig, TaxOffice},
    MemoryLedger, MemoryPapers, Reads, Sheet,
};
use sqlx::PgPool;
use uuid::Uuid;

/// Seals by flipping bytes behind the column, contact and member; a CI's HMAC is its bytes folded into 32.
struct TestVault;

#[async_trait]
impl Vault for TestVault {
    async fn seal(
        &self,
        member_id: MemberId,
        column: &str,
        contact_id: Uuid,
        value: &str,
    ) -> anyhow::Result<Vec<u8>> {
        let mut sealed = format!("{column}:{contact_id}:{member_id}:").into_bytes();
        sealed.extend(value.bytes().map(|byte| !byte));
        Ok(sealed)
    }

    async fn unseal(
        &self,
        member_id: MemberId,
        column: &str,
        contact_id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<String> {
        let value = sealed
            .strip_prefix(format!("{column}:{contact_id}:{member_id}:").as_bytes())
            .ok_or_else(|| anyhow::anyhow!("sealed to another member, column or contact"))?;
        Ok(String::from_utf8(value.iter().map(|byte| !byte).collect())?)
    }

    async fn lookup(&self, contact: &str) -> anyhow::Result<Vec<u8>> {
        Ok(format!("lookup:{}", found_by(contact)).into_bytes())
    }

    async fn proof(&self, said: &str) -> anyhow::Result<Vec<u8>> {
        Ok(format!("proof:{said}").into_bytes())
    }

    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>> {
        let mut hmac = [0_u8; 32];
        for (at, byte) in ci.bytes().enumerate() {
            hmac[at % 32] ^= byte;
        }
        Ok(hmac.to_vec())
    }
}

/// Zitadel: takes every user once, but none while it is down.
#[derive(Default)]
struct TestDirectory {
    users: Mutex<BTreeSet<String>>,
    down: AtomicBool,
}

#[async_trait]
impl Directory for TestDirectory {
    async fn ensure(&self, user_id: &str, _hash: Option<&str>) -> anyhow::Result<bool> {
        anyhow::ensure!(!self.down.load(Ordering::Relaxed), "Zitadel is down");
        Ok(self.users.lock().await.insert(user_id.to_owned()))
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
        given: Some("{}".to_owned()),
        last_active: Some(Utc.with_ymd_and_hms(2099, 1, day, 0, 0, 0).unwrap()),
        login: OldLogin::default(),
    }
}

/// A run's counts with the copy's one merged person and one member held without their e-mail.
const fn counted(imported: u64, changed: u64, unchanged: u64, left: u64, compared: u64) -> Report {
    Report {
        imported,
        changed,
        unchanged,
        left,
        merged: 1,
        email_dropped: 1,
        skipped: BTreeMap::new(),
        compared,
        logins: BTreeMap::new(),
        passwords: 0,
        no_ci: 0,
        brokerages: 0,
        businesses: 0,
        company_of_another: 0,
        documents: 0,
        numbers_painted: 0,
        waiting_for_staff: 0,
        certificates: ImportedReading {
            read: 0,
            registration_number: 0,
            opened_on: 0,
            name: 0,
            verified: 0,
            not_verified: BTreeMap::new(),
        },
        listings: Owners {
            linked: 0,
            with_office: 0,
            office_not_here: 0,
            not_linked: BTreeMap::new(),
            other_manager: 0,
            company_of_another: 0,
            company_of_another_authors: 0,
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

/// One corporation's head office and two branches, and its 법인등록번호.
const HEAD: &str = "9998100001";
const BRANCH: &str = "9998500001";
const BRANCH_2: &str = "9998500002";
const CORPORATION: &str = "1101111234569";
/// A number of the corporation's closed into its head office's.
const MOVED: &str = "9998700001";

/// The tax office: 9999900001 and the corporation's are open, 9999900002 closed, and every number it is asked is counted.
#[derive(Default)]
struct TestTaxOffice(Mutex<u32>);

#[async_trait]
impl BusinessStatus for TestTaxOffice {
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered> {
        *self.0.lock().await += 1;
        Ok(match business_no {
            "9999900001" | HEAD | BRANCH | BRANCH_2 => Registered::Open,
            "9999900002" => Registered::Closed,
            MOVED => Registered::Merged,
            _ => Registered::NoMatch,
        })
    }
}

async fn count(pool: &PgPool, query: &str) -> sqlx::Result<i64> {
    sqlx::query_scalar(query).fetch_one(pool).await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_email_a_member_proved_here_goes_to_no_other_of_the_copy() -> TestResult {
    run_in_production_database("member_import_email", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let (vault, directory, ledger) =
            (TestVault, TestDirectory::default(), MemoryLedger::default());
        let mut members = vec![
            person(1, true, Some("one@example.com"), 1, 9),
            person(2, true, None, 2, 9),
        ];
        import::import(&importer, &vault, &directory, &ledger, &members).await?;
        // Member 2 proves an e-mail here, which the copy then holds for member 1.
        sqlx::query(
            "INSERT INTO member.contact_version (contact_id, version, member_id, email_lookup) \
             SELECT m.contact_id, 2, m.member_id, 'lookup:moved@example.com' FROM member.member m \
             JOIN member.gongzzang_import g USING (member_id) WHERE g.gongzzang_user_id = $1",
        )
        .bind(Uuid::from_u128(2))
        .execute(&login(&admin, "foundation_member").await?)
        .await?;
        members[0].email = Some("Moved@example.com".to_owned());
        assert_eq!(
            import::import(&importer, &vault, &directory, &ledger, &members)
                .await?
                .email_dropped,
            1
        );
        let held: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT convert_from(m.sign_in_email, 'UTF8') FROM member.member m \
             JOIN member.gongzzang_import g USING (member_id) ORDER BY g.gongzzang_user_id",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(held, [None, Some("lookup:moved@example.com".to_owned())]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_whose_sign_in_was_not_made_gets_it_from_the_next_run() -> TestResult {
    run_in_production_database("member_import_sign_in", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let (vault, directory, ledger) =
            (TestVault, TestDirectory::default(), MemoryLedger::default());
        let mut member = person(1, true, Some("one@example.com"), 1, 9);
        member.login.password = Password::Hash("synthetic".to_owned());
        let members = [member];
        directory.down.store(true, Ordering::Relaxed);
        assert!(
            import::import(&importer, &vault, &directory, &ledger, &members)
                .await
                .is_err()
        );
        directory.down.store(false, Ordering::Relaxed);
        for passwords in [1, 0] {
            let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
            assert_eq!((report.imported, report.passwords), (0, passwords));
        }
        let sub: String = sqlx::query_scalar(
            "SELECT zitadel_sub FROM member.member JOIN member.gongzzang_import USING (member_id)",
        )
        .fetch_one(&admin)
        .await?;
        assert_eq!(*directory.users.lock().await, BTreeSet::from([sub]));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One member's whole way through the runs: each step is over what the one before left.
#[allow(clippy::too_many_lines)]
async fn an_old_member_is_imported_once_and_follows_the_copy() -> TestResult {
    run_in_production_database("member_import", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let (vault, directory, ledger) = (TestVault, TestDirectory::default(), MemoryLedger::default());
        // The canary is in the store, as the service makes it at its start: the import neither counts nor touches it.
        canary::make(&login(&admin, "foundation_member").await?, &vault).await?;
        let mut members = vec![
            person(1, true, Some("member@example.com"), 1, 9),
            // No e-mail in the copy: made without one, not counted as dropped.
            person(2, true, None, 2, 9),
            // A third person with their own e-mail.
            person(3, true, Some("three@example.com"), 3, 9),
            person(4, false, Some("left@example.com"), 4, 9),
            // Member 1's e-mail, another person, changed earlier: made without it.
            person(5, true, Some("MEMBER@example.com"), 5, 2),
            // Member 1's CI, changed earlier: the same person, merged into member 1.
            person(6, true, Some("other@example.com"), 1, 1),
        ];

        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(4, 0, 0, 0, 4));
        // Each signs in by a number of their own, which says nothing of the old service's.
        let subs: Vec<String> =
            sqlx::query_scalar("SELECT zitadel_sub FROM member.member JOIN member.gongzzang_import USING (member_id) WHERE NOT merged")
                .fetch_all(&admin)
                .await?;
        assert_eq!(*directory.users.lock().await, subs.iter().cloned().collect());
        assert!(subs.iter().all(|sub| sub.len() > 30 && sub.bytes().all(|byte| byte.is_ascii_digit())));
        assert_eq!(count(&admin, "SELECT count(*) FROM member.identity_verification").await?, 4);
        assert_eq!(count(&admin, "SELECT count(*) FROM member.identity_record WHERE agency = 'gongzzang'").await?, 4);
        assert_eq!(count(&admin, "SELECT count(*) FROM member.consent").await?, 0, "no consent moves");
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

        // Member 2 verified again here under another name: it is theirs, and the copy's name does not take its place.
        let two: MemberId = sqlx::query_scalar("SELECT member_id FROM member.gongzzang_import WHERE gongzzang_user_id = $1")
            .bind(Uuid::from_u128(2))
            .fetch_one(&admin)
            .await?;
        let service = login(&admin, "foundation_member").await?;
        let beyond = (&NoLogins as _, &ledger as _);
        let ci = vault.identity("synthetic-ci-0002").await?;
        let renamed = verified_person("synthetic-ci-0002", "합성 새이름");
        let recorded = identity::record(&service, &vault, beyond, two, "2", (&ci, &renamed)).await?;
        assert_eq!(recorded, Recorded::Verified);
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 0, 4, 0, 4));

        // The copy no longer holds member 5's verification and writes another name: the verified one stays.
        members[4].given = None;
        members[4].name = Some("합성 다른이름".to_owned());
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 0, 4, 0, 4));

        // Member 1 moves away from the shared e-mail; member 5 stays without one until they confirm theirs.
        members[0].email = Some("moved@example.com".to_owned());
        let report = import::import(&importer, &vault, &directory, &ledger, &members).await?;
        assert_eq!(report, counted(0, 1, 3, 0, 4));
        assert_eq!(count(&admin, "SELECT count(*) FROM member.contact_version").await?, 7, "a new version for two, beside the canary's");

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
        let member_id: MemberId = sqlx::query_scalar("SELECT member_id FROM member.member WHERE left_at IS NOT NULL")
            .fetch_one(&admin)
            .await?;
        assert_eq!(ledger.steps(member_id), [Step::Left], "the ledger first, once");
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT operation FROM audit.event WHERE source = 'member_import' AND object_id = $1 ORDER BY event_id",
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
        assert_eq!(count(&admin, "SELECT count(*) FROM member.contact_version").await?, 7, "none for who left");
        let refused = sqlx::query("INSERT INTO member.contact_version (contact_id, version, member_id) VALUES ($1, 1, $2)")
            .bind(Uuid::now_v7())
            .bind(member_id)
            .execute(&importer)
            .await;
        assert!(refused.is_err(), "the import role writes nothing of a member who left");

        // They came back: a copy that holds them no longer does not make them leave again.
        members[0].active = false;
        members[5].active = false;
        assert!(come_back(&login(&admin, "foundation_member").await?, &ledger, member_id).await?);
        assert_eq!(import::import(&importer, &vault, &directory, &ledger, &members).await?.left, 0);
        assert_eq!(ledger.steps(member_id), [Step::Left, Step::Returned]);
        assert_eq!(rows::not_the_newest(&admin).await?, 0);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_office_follows_its_member_without_verifying_again() -> TestResult {
    run_in_production_database("member_import_offices", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let (vault, directory, ledger) = (TestVault, TestDirectory::default(), MemoryLedger::default());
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
        import::import_offices(&importer, &TestRoster, checks(&tax_office), &offices, &mut report).await?;
        assert_eq!(report.certificates.not_verified, BTreeMap::from([("no_certificate".to_owned(), 1)]));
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
        let joined: Vec<(String, String, String, Option<i64>)> = sqlx::query_as(
            "SELECT m.kind, m.role, m.verified_through, v.roster_person_id FROM member.membership_current m \
             JOIN member.membership_version v USING (organization_id, member_id, version) ORDER BY m.kind",
        )
        .fetch_all(&admin)
        .await?;
        let as_representative = |kind: &str, person| (kind.to_owned(), "representative".to_owned(), "import".to_owned(), person);
        assert_eq!(joined, [as_representative("brokerage", Some(1)), as_representative("business", None)]);
        assert_eq!(
            count(&admin, "SELECT count(*) FROM audit.event WHERE source = 'member_import' AND after ? 'organization_id'").await?,
            2
        );

        // A second run finds them in their offices and asks the tax office nothing more.
        let mut again = Report::default();
        import::import_offices(&importer, &TestRoster, checks(&tax_office), &offices, &mut again).await?;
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
async fn an_old_members_documents_are_kept_painted_once() -> TestResult {
    run_in_production_database("member_import_documents", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let members = [person(1, true, Some("one@example.com"), 1, 9)];
        import::import(&importer, &TestVault, &TestDirectory::default(), &MemoryLedger::default(), &members).await?;
        // One shows its member's number whole, as old certificates do.
        let certificate = Sheet::new(900, &["등록번호 : 999-99-00001", "주민등록번호 : 700101-1234567"]);
        let license = Sheet::new(901, &["중개사무소 등록증"]);
        let old = TestOldFiles(BTreeMap::from([
            ("business-registration/a.jpg".to_owned(), certificate.photo()?),
            ("broker-license/b.jpg".to_owned(), license.photo()?),
            ("business-registration/c.html".to_owned(), b"<html>".to_vec()),
            ("business-registration/d.jpg".to_owned(), license.photo()?),
            ("broker-license/d.jpg".to_owned(), certificate.photo()?),
            ("broker-license/e.jpg".to_owned(), b"\xFF\xD8\xFFsynthetic".to_vec()),
        ]));
        let documents = [
            document("BUSINESS_REGISTRATION", "documents/business-registration/a.jpg"),
            // A bare key is looked for in each folder.
            document("license", "b.jpg"),
            document("BUSINESS_REGISTRATION", "documents/business-registration/c.html"),
            document("OFFICE", "documents/broker-license/missing.jpg"),
            // A bare name in both folders may be anyone's.
            document("license", "d.jpg"),
            document("license", "e.jpg"),
            OldDocument { user_id: Uuid::from_u128(9), ..document("license", "b.jpg") },
        ];
        let store = Arc::new(MemoryPapers::default());
        let papers = papers(store.clone(), Arc::new(Reads(vec![certificate, license])));
        let takes = Takes::of(&schema()?, "paper_upload")?;
        let tools = Tools { papers: &papers, vault: &TestVault, pages: 3, takes: &takes };
        let mut report = Report::default();
        import_documents(&importer, &tools, &old, &folders(), &documents, &mut report).await?;
        assert_eq!((report.documents, report.numbers_painted, report.waiting_for_staff), (2, 1, 0));
        let skipped: Vec<(&str, u64)> = report.skipped.iter().map(|(why, n)| (why.as_str(), *n)).collect();
        assert_eq!(
            skipped,
            [
                ("document:ambiguous", 1),
                ("document:no_file", 1),
                ("document:not_a_member", 1),
                ("document:unreadable", 1),
                ("document:unsupported_type", 1)
            ]
        );
        #[allow(clippy::type_complexity, reason = "a row of the test's own query")]
        let read: Vec<(MemberId, String, String, Option<String>, DocumentReadingId, Option<Vec<u8>>)> = sqlx::query_as(
            "SELECT d.member_id, d.kind, d.object_key, d.old_kind, r.reading_id, r.read_values FROM member.document d \
             JOIN member.document_reading r USING (document_id) WHERE d.source = 'import' AND d.stored_at IS NOT NULL \
             AND r.done_by = 'machine' AND r.pages = 1 AND r.waits_for IS NULL ORDER BY d.kind",
        )
        .fetch_all(&admin)
        .await?;
        let [(member_id, certificate, object, None, reading_id, Some(sealed)), (_, other, kept_document, Some(old_kind), _, None)] =
            read.as_slice()
        else {
            return Err(format!("{read:?}").into());
        };
        assert_eq!((certificate.as_str(), other.as_str(), old_kind.as_str()), ("business_certificate", "other", "license"));
        // Its number is sealed with what else was read; of the person's, not a digit is kept.
        let values = TestVault.open(*member_id, "read_values", reading_id.as_uuid(), sealed).await?;
        assert!(values.contains("9999900001") && !values.contains("700101"), "{values}");
        let mut pages = [object, kept_document].map(|object| (*member_id, format!("{object}/1.jpg")));
        pages.sort();
        assert_eq!(store.names(Area::Kept), pages);
        assert!(store.names(Area::Arriving).is_empty() && store.names(Area::Waiting).is_empty());
        assert_eq!(
            count(&admin, "SELECT count(*) FROM audit.event WHERE source = 'member_import' AND after ? 'document_id'").await?,
            2
        );

        // A second run keeps no file again.
        let mut again = Report::default();
        import_documents(&importer, &tools, &old, &folders(), &documents, &mut again).await?;
        assert_eq!((again.documents, again.certificates.read), (0, 0));
        assert_eq!(store.names(Area::Kept).len(), 2);
        Ok(())
    })
    .await
}

fn folders() -> DocumentFolders {
    DocumentFolders {
        url: "s3://synthetic-old/documents/".to_owned(),
        business_registration: "business-registration/".to_owned(),
        broker: "broker-license/".to_owned(),
    }
}

/// Old user 1's document of type `kind` at `key`.
fn document(kind: &str, key: &str) -> OldDocument {
    OldDocument {
        user_id: Uuid::from_u128(1),
        document_type: kind.to_owned(),
        file_key: key.to_owned(),
    }
}

/// The tax office as an imported certificate asks it: number, opening date and 대표, and a corporation's its number.
struct ImportedRegistry;

#[async_trait]
impl BusinessRegistry for ImportedRegistry {
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered> {
        let asked_only_three = asked.trade_name.is_empty() && asked.address.is_empty();
        let whose = match asked.business_no {
            "9999900001" => asked.corp_no.is_empty() && asked.name == "홍길동",
            HEAD => asked.corp_no == CORPORATION && asked.name == "홍길동",
            BRANCH => asked.corp_no == CORPORATION,
            BRANCH_2 | MOVED => asked.corp_no == CORPORATION && asked.name == "김철수",
            _ => false,
        };
        let found = asked_only_three && whose && asked.start_date.to_string() == "2020-01-01";
        Ok(match (found, asked.business_no) {
            (true, MOVED) => Registered::Merged,
            (true, _) => Registered::Open,
            (false, _) => Registered::NoMatch,
        })
    }
}

/// What an old business is checked with: `standing` says how a number stands.
fn checks(standing: &TestTaxOffice) -> Checks<'_> {
    Checks {
        standing,
        registry: &ImportedRegistry,
        vault: &TestVault,
    }
}

/// The old business `number` of old user `n`, who verified as `name`, its 대표.
fn old_business(n: u128, number: &str, name: &str) -> OldBusiness {
    OldBusiness {
        user_id: Uuid::from_u128(n),
        business_no: Some(number.to_owned()),
        representative_name: Some(name.to_owned()),
        verified_name: Some(name.to_owned()),
        held: true,
    }
}

/// Certificates of one business, kept in this order: the newest, which are looked at first, are misread.
fn imported_certificates() -> Vec<Sheet> {
    [
        (900, "2020 년 01 월 01 일", "홍 길 동"),
        (901, "2021 년 01 월 01 일", "홍 길 동"),
        (902, "2020 년 01 월 01 일", "다 른 대 표"),
    ]
    .map(|(width, opened, named)| {
        let (named, opened) = (
            format!("대 표 자 : {named}"),
            format!("개 업 연 월 일 : {opened}"),
        );
        let lines = [
            "사 업 자 등 록 증",
            "등록번호 : 999-99-00001",
            "상 호 : 합성 상회",
            &named,
            &opened,
        ];
        Sheet::new(width, &lines)
    })
    .into()
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_imported_certificate_raises_its_membership_only_when_the_tax_office_finds_it(
) -> TestResult {
    run_in_production_database("member_import_certificates", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let members = [person(1, true, Some("one@example.com"), 1, 9)];
        import::import(
            &importer,
            &TestVault,
            &TestDirectory::default(),
            &MemoryLedger::default(),
            &members,
        )
        .await?;
        let sheets = imported_certificates();
        // And one the reader refuses.
        let blank = Sheet::new(903, &[]);
        let mut files = BTreeMap::new();
        let mut documents = Vec::new();
        for sheet in sheets.iter().chain([&blank]) {
            let key = format!("business-registration/{}.jpg", sheet.width);
            documents.push(document(
                "BUSINESS_REGISTRATION",
                &format!("documents/{key}"),
            ));
            files.insert(key, sheet.photo()?);
        }
        let store = Arc::new(MemoryPapers::default());
        let papers = papers(store.clone(), Arc::new(Reads(sheets)));
        let takes = Takes::of(&schema()?, "paper_upload")?;
        let tools = Tools {
            papers: &papers,
            vault: &TestVault,
            pages: 3,
            takes: &takes,
        };
        let mut all = Report::default();
        import_documents(
            &importer,
            &tools,
            &TestOldFiles(files),
            &folders(),
            &documents,
            &mut all,
        )
        .await?;
        assert_eq!((all.documents, all.waiting_for_staff), (4, 1));
        assert_eq!(
            store.names(Area::Waiting).len(),
            1,
            "staff paint what the reader refused"
        );
        let offices = OldOffices {
            brokers: Vec::new(),
            businesses: vec![old_business(1, "9999900001", "홍길동")],
        };
        let tax_office = TestTaxOffice::default();
        import::import_offices(
            &importer,
            &TestRoster,
            checks(&tax_office),
            &offices,
            &mut all,
        )
        .await?;
        let report = all.certificates;
        assert_eq!(
            (
                report.read,
                report.registration_number,
                report.opened_on,
                report.name,
                report.verified
            ),
            (4, 3, 3, 3, 1)
        );
        assert_eq!(
            report.not_verified,
            BTreeMap::from([
                ("not_the_representative".to_owned(), 1),
                ("tax_office_02".to_owned(), 1),
            ])
        );
        let verified_by: String =
            sqlx::query_scalar("SELECT verified_through FROM member.membership_current")
                .fetch_one(&admin)
                .await?;
        assert_eq!(verified_by, "nts");
        let reasons: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT unread_reason FROM member.document_reading JOIN member.document USING (document_id) ORDER BY document_id",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(reasons, [None, None, None, Some("refused".to_owned())]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One corporation's papers, then its businesses, then who was left out of it.
#[allow(clippy::too_many_lines)]
async fn an_old_corporations_numbers_are_one_business_and_a_branchs_own_manager_joins_none(
) -> TestResult {
    run_in_production_database("member_import_corporation", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let members = [
            person(1, true, Some("one@example.com"), 1, 9),
            OldMember {
                name: Some("김철수".to_owned()),
                ..person(2, true, Some("two@example.com"), 2, 9)
            },
        ];
        let (directory, ledger) = (TestDirectory::default(), MemoryLedger::default());
        import::import(&importer, &TestVault, &directory, &ledger, &members).await?;
        let mut files = BTreeMap::new();
        let (mut sheets, mut documents) = (Vec::new(), Vec::new());
        for (n, number, name, width) in [
            (1, HEAD, "홍길동", 910),
            (1, BRANCH, "홍길동", 911),
            (2, BRANCH_2, "김철수", 912),
            (2, BRANCH, "김철수", 913),
            (2, MOVED, "김철수", 914),
        ] {
            let number = format!(
                "등록번호 : {}-{}-{}",
                &number[..3],
                &number[3..5],
                &number[5..]
            );
            let sheet = Sheet::new(
                width,
                &[
                    "사업자등록증",
                    &number,
                    "법인명(단체명) : 합성 상회",
                    &format!("대표자 : {name}"),
                    "개업연월일 : 2020년 01월 01일",
                    "법인등록번호 : 110111-1234569",
                ],
            );
            let key = format!("business-registration/{width}.jpg");
            files.insert(key.clone(), sheet.photo()?);
            sheets.push(sheet);
            documents.push(OldDocument {
                user_id: Uuid::from_u128(n),
                ..document("BUSINESS_REGISTRATION", &format!("documents/{key}"))
            });
        }
        let papers = papers(Arc::new(MemoryPapers::default()), Arc::new(Reads(sheets)));
        let takes = Takes::of(&schema()?, "paper_upload")?;
        let tools = Tools {
            papers: &papers,
            vault: &TestVault,
            pages: 3,
            takes: &takes,
        };
        let files = TestOldFiles(files);
        let mut report = Report::default();
        import_documents(
            &importer,
            &tools,
            &files,
            &folders(),
            &documents,
            &mut report,
        )
        .await?;
        // The head office is put first whatever the old order was.
        let offices = OldOffices {
            brokers: Vec::new(),
            businesses: vec![
                old_business(2, BRANCH_2, "김철수"),
                // Once the branch is the head office's, whichever of the two is looked at first.
                old_business(2, BRANCH, "김철수"),
                old_business(1, BRANCH, "홍길동"),
                old_business(1, HEAD, "홍길동"),
                // The tax office's record of it names who was its 대표, not who is.
                old_business(2, MOVED, "김철수"),
            ],
        };
        let tax_office = TestTaxOffice::default();
        let mut left_out = LeftOut::new();
        for made in [2, 0] {
            let mut report = Report::default();
            left_out = import::import_offices(
                &importer,
                &TestRoster,
                checks(&tax_office),
                &offices,
                &mut report,
            )
            .await?;
            assert_eq!(report.businesses, made, "{report:?}");
            assert_eq!(report.skipped.get("business:company_of_another"), Some(&3));
            assert_eq!(report.company_of_another, 1, "one person of three numbers");
            let moved = BTreeMap::from([("head_office_number".to_owned(), 1)]);
            assert_eq!(report.certificates.not_verified, moved);
        }
        let held: Vec<(String, Vec<String>, i64)> = sqlx::query_as(
            "SELECT o.corporate_registration_number, \
                    (SELECT array_agg(w.registration_number ORDER BY 1) FROM member.workplace w \
                      WHERE w.organization_id = o.organization_id), \
                    (SELECT count(*) FROM member.membership_current m \
                      WHERE m.organization_id = o.organization_id AND m.verified_through = 'nts') \
             FROM member.organization o WHERE o.kind = 'business'",
        )
        .fetch_all(&admin)
        .await?;
        let numbers = vec![HEAD.to_owned(), BRANCH.to_owned()];
        assert_eq!(held, [(CORPORATION.to_owned(), numbers, 1)]);
        a_listing_of_who_was_left_out_is_theirs_alone(&admin, &importer, &members, &left_out)
            .await?;
        who_was_left_out_claims_as_anyone_does(admin).await
    })
    .await
}

/// Old user 2, left out of the corporation, wrote one listing under a branch it has here and one the store does not hold.
async fn a_listing_of_who_was_left_out_is_theirs_alone(
    admin: &PgPool,
    importer: &PgPool,
    members: &[OldMember],
    left_out: &LeftOut,
) -> TestResult {
    let listings = [101, 102].map(|n| OldListing {
        listing_id: ListingId::new(Uuid::from_u128(n)),
        author: Some(Uuid::from_u128(2)),
        manager: Some(Uuid::from_u128(2)),
        office: true,
        registration_no: None,
        business_no: Some(BRANCH.to_owned()),
    });
    an_old_listing(admin, listings[0].listing_id).await?;
    let owners = import_listings(importer, members, left_out, &listings).await?;
    assert_eq!(
        (owners.linked, owners.with_office, owners.office_not_here),
        (1, 0, 1)
    );
    assert_eq!(
        (owners.company_of_another, owners.company_of_another_authors),
        (1, 1)
    );
    let organization: Option<OrganizationId> =
        sqlx::query_scalar("SELECT organization_id FROM listing.listing WHERE listing_id = $1")
            .bind(listings[0].listing_id)
            .fetch_one(admin)
            .await?;
    assert_eq!(organization, None);
    Ok(())
}

/// They sign in with no verification again and claim their branch: staff look at who is not the head office's 대표, and
/// let them in the business that is here.
async fn who_was_left_out_claims_as_anyone_does(admin: PgPool) -> TestResult {
    let office = TaxOffice::of(&[]);
    office.holds(HEAD, CORPORATION, &["홍길동"]);
    office.holds(BRANCH_2, CORPORATION, &["김철수"]);
    let rig = Rig::with(admin, office).await?;
    let (member_id, sub): (MemberId, String) = sqlx::query_as(
        "SELECT m.member_id, m.zitadel_sub FROM member.member m JOIN member.gongzzang_import i USING (member_id) \
         WHERE i.gongzzang_user_id = $1",
    )
    .bind(Uuid::from_u128(2))
    .fetch_one(&rig.admin)
    .await?;
    let claim = claims::with(
        claims::business(BRANCH_2, "김철수"),
        &[("corporate_registration_number", json!(CORPORATION))],
    );
    let made = rig.post(&rig.member(&sub)?, claims::CLAIMS, claim).await?;
    assert_eq!(claims::told(&made), (200, "checking", ""), "{}", made.1);
    claims::placed(&rig.admin, &made.1, None).await?;
    assert_eq!(rig.decide().await?, 1);
    let path = format!("/v1/staff/claims/{}", claims::claim_id(&made.1)?);
    let approve = json!({ "decision": "approve", "end_earlier_representatives": false });
    let answer = claims::decide(&rig, &rig.staff("staff-1")?, &path, approve).await?;
    assert_eq!(claims::told(&answer).1, "joined", "{}", answer.1);
    let holders = claims::holders(&rig.admin, HEAD).await?;
    assert_eq!(holders.len(), 2, "beside who the import put there");
    assert!(holders.contains(&member_id));
    Ok(())
}

/// A listing as the old public API's import left it: published, with no owner.
async fn an_old_listing(pool: &PgPool, listing_id: ListingId) -> TestResult {
    sqlx::query(
        "WITH written AS (INSERT INTO listing.listing_version \
             (listing_id, version, publication, revision, published_at, updated_at, contract, body) \
             VALUES ($1, 1, 'published', 'none', now(), now(), 'c', '{\"visibility\": \"public\"}')) \
         INSERT INTO listing.listing \
             (listing_id, version, publication, revision, published_version, published_at, updated_at, filterable, body) \
         VALUES ($1, 1, 'published', 'none', 1, now(), now(), '{}', '{\"visibility\": \"public\"}')",
    )
    .bind(listing_id)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_user_is_bound_only_to_a_member_the_import_makes() -> TestResult {
    run_in_production_database("member_import_bind", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        // A member who signed up on the new service: a member and their first version.
        let signed_up = MemberId::now_v7();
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
// The whole copied schema and each way it can be wrong.
#[allow(clippy::too_many_lines)]
async fn the_copy_is_read_as_the_contract_says_or_not_at_all() -> TestResult {
    run_in_disposable_database("member_import_copy", |pool| async move {
        sqlx::raw_sql(
            "CREATE SCHEMA gz_core;
             CREATE TABLE gz_core.users (id uuid, active boolean, first_name text, last_name text, email_address text,
                 realm text, last_modified_at timestamptz);
             CREATE TABLE gz_core.user_pass_verification (user_id uuid, version integer, ci text, verified_name text,
                 phone_number text, verified_at timestamptz, di text, birth_date date, gender text, mobile_carrier text,
                 nationality text, nice_response_no text);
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
                 ('00000000-0000-0000-0000-000000000001', 1, 'old-ci', '홍길동', '010-0000-0000', '2099-01-01',
                  NULL, NULL, NULL, NULL, NULL, NULL),
                 ('00000000-0000-0000-0000-000000000001', 2, 'synthetic-ci', '홍길동', '010-0000-0000', '2099-01-02',
                  'synthetic-di', '2000-01-01', 'M', 'X', 'KR', 'n-1');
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
                    "mapped": ["user_id", "version", "ci", "verified_name", "phone_number", "di", "birth_date", "gender",
                        "mobile_carrier", "nationality", "nice_response_no"], "dropped": ["verified_at"] },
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
        let given: serde_json::Value = serde_json::from_str(member.given.as_deref().ok_or("nothing given")?)?;
        assert_eq!((&given["di"], &given["birth_date"]), (&json!("synthetic-di"), &json!("2000-01-01")));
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
        import::import(&importer, &TestVault, &TestDirectory::default(), &MemoryLedger::default(), &members).await?;
        let offices = OldOffices {
            brokers: vec![OldBroker {
                user_id: Uuid::from_u128(1),
                registration_no: Some("99999-0000-00001".to_owned()),
                verified_name: Some("홍길동".to_owned()),
            }],
            businesses: vec![old_business(2, "9999900001", "홍길동")],
        };
        let tax_office = TestTaxOffice::default();
        import::import_offices(&importer, &TestRoster, checks(&tax_office), &offices, &mut Report::default()).await?;
        // The roster holds member 1's office open and another here closed; the tax office, a business here closed.
        let closed = organization(&pool, Kind::Business, "9999900002").await?;
        tax_office_says(&pool, closed, "closed").await?;
        organization(&pool, Kind::Brokerage, "99999-0000-00002").await?;
        let roster = load(&pool).await?;
        roster_office(&pool, roster, "99999-0000-00001", "영업중").await?;
        roster_office(&pool, roster, "99999-0000-00002", "폐업").await?;

        let old = |n: u128, author: Option<u128>, registration_no: Option<&str>, business_no: Option<&str>| OldListing {
            listing_id: ListingId::new(Uuid::from_u128(100 + n)),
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
            an_old_listing(&pool, listing.listing_id).await?;
        }
        let why = |counts: &[(&str, u64)]| counts.iter().map(|(why, n)| ((*why).to_owned(), *n)).collect();
        let left_out = LeftOut::new();
        let owners = import_listings(&importer, &members, &left_out, &listings).await?;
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
                company_of_another: 0,
                company_of_another_authors: 0,
            }
        );
        let owned: Vec<(ListingId, Uuid, bool, bool)> = sqlx::query_as(
            "SELECT c.listing_id, g.gongzzang_user_id, c.organization_kind IS NOT DISTINCT FROM 'brokerage', \
                 c.organization_kind IS NOT DISTINCT FROM 'business' \
             FROM listing.listing c \
             JOIN member.gongzzang_import g ON g.member_id = c.owner_member_id AND NOT g.merged ORDER BY 1",
        )
        .fetch_all(&pool)
        .await?;
        let theirs = |n: u128, member: u128, office: bool, business: bool| {
            (ListingId::new(Uuid::from_u128(100 + n)), Uuid::from_u128(member), office, business)
        };
        assert_eq!(
            owned,
            [theirs(1, 1, true, false), theirs(2, 1, false, false), theirs(3, 2, false, true), theirs(4, 3, false, false)]
        );

        let again = import_listings(&importer, &members, &left_out, &listings).await?;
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

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_import_ends_the_requests_of_its_own_leaving_member_and_no_others() -> TestResult {
    run_in_production_database("member_import_deals", |admin| async move {
        let importer = login(&admin, "foundation_member_import").await?;
        let (vault, directory, ledger) = (TestVault, TestDirectory::default(), MemoryLedger::default());
        let mut members = [person(1, true, Some("one@example.com"), 1, 9)];
        import::import(&importer, &vault, &directory, &ledger, &members).await?;
        let theirs: MemberId =
            sqlx::query_scalar("SELECT member_id FROM member.gongzzang_import").fetch_one(&admin).await?;
        let other = MemberId::now_v7();
        sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, 'sub-other')")
            .bind(other)
            .execute(&admin)
            .await?;
        let brokerage = organization(&admin, Kind::Brokerage, "99999-0000-00001").await?;
        sqlx::query("INSERT INTO member.deal_notice (version, organization_id, recipient_id, fee_percent) VALUES (1, $1, 'recipient-a', 0.5)")
            .bind(brokerage)
            .execute(&admin)
            .await?;
        publish(&admin, &json!([third_party("third-party-1", "2001-01-01")])).await?;
        for member_id in [theirs, other] {
            // The request has its member's id.
            sqlx::query(
                "INSERT INTO member.deal_request \
                     (request_id, member_id, version, purpose, conditions, status, notice_version, terms_id) \
                 VALUES ($1, $1, 1, 'own_use', '{}', 'received', 1, 'third-party-1')",
            )
            .bind(member_id)
            .execute(&admin)
            .await?;
        }
        let refused = sqlx::query(
            "UPDATE member.deal_request SET version = 2, status = 'ended', end_reason = 'member_left', ended_at = now() \
             WHERE request_id = $1",
        )
        .bind(other)
        .execute(&importer)
        .await;
        assert!(refused.is_err(), "not a member of the import");
        for (request_id, kind) in [(other, "ended"), (theirs, "memo")] {
            let refused = sqlx::query(
                "INSERT INTO member.deal_request_step (request_id, version, step_id, kind, actor) \
                 VALUES ($1, 2, $2, $3, 'member')",
            )
            .bind(request_id)
            .bind(Uuid::now_v7())
            .bind(kind)
            .execute(&importer)
            .await;
            assert!(refused.is_err(), "{kind}");
        }
        members[0].active = false;
        assert_eq!(import::import(&importer, &vault, &directory, &ledger, &members).await?.left, 1);
        let open: Vec<Uuid> =
            sqlx::query_scalar("SELECT request_id FROM member.deal_request WHERE status <> 'ended'").fetch_all(&admin).await?;
        assert_eq!(open, [other.as_uuid()]);
        Ok(())
    })
    .await
}
