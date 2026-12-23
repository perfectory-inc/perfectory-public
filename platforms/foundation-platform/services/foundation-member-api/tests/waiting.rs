//! A member who left and whose days before the erasure are not over (`after_leave_days`): the erasure run holds them as
//! left, also after a restore took the leaving back, no place in an office is theirs, and nothing of theirs is deleted
//! but the papers that wait for no days. One who asked not to wait is erased by an order the audit record names.

mod shared;

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::erasure;
use shared::MemoryPapers;
use uuid::{uuid, Uuid};

const WAITING: Uuid = uuid!("99999999-0000-7000-8000-000000000001");

/// The synthetic member [`WAITING`] with a contact and an office.
const MEMBER: &str = "
INSERT INTO member.member (member_id, zitadel_sub) VALUES ('99999999-0000-7000-8000-000000000001', 'sub-waiting');
INSERT INTO member.contact_version (contact_id, version, member_id, name)
VALUES ('99999999-0000-7000-8000-000000000002', 1, '99999999-0000-7000-8000-000000000001', 'sealed');
INSERT INTO member.member_version (member_id, version, kind, contact_id)
VALUES ('99999999-0000-7000-8000-000000000001', 1, 'person', '99999999-0000-7000-8000-000000000002');
INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no)
VALUES ('99999999-0000-7000-8000-000000000003', '99999', 'wait-0001');
INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active)
VALUES ('99999999-0000-7000-8000-000000000003', '99999999-0000-7000-8000-000000000001', 1, 'broker', true);
INSERT INTO member.broker_document (document_id, member_id, document_type, object_key, sha256, media_type, bytes)
VALUES ('99999999-0000-7000-8000-000000000004', '99999999-0000-7000-8000-000000000001', 'seal_certificate',
        'business-documents/seal', repeat('a', 64), 'image/png', 1),
       ('99999999-0000-7000-8000-000000000005', '99999999-0000-7000-8000-000000000001', 'power_of_attorney',
        'business-documents/attorney', repeat('b', 64), 'image/png', 1);";

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_waiting_to_be_erased_stays_left_after_a_restore_and_loses_only_what_waits_for_no_days(
) -> TestResult {
    run_in_production_database("member_waiting", |admin| async move {
        sqlx::raw_sql(MEMBER).execute(&admin).await?;
        erasure::left(&login(&admin, "foundation_member").await?, WAITING).await?;
        let pool = login(&admin, "foundation_member_erase").await?;
        let (papers, at_once) = (MemoryPapers::default(), ["seal_certificate".to_owned()]);
        for restored in [false, true] {
            if restored {
                sqlx::query("DELETE FROM member.member_version WHERE left_at IS NOT NULL")
                    .execute(&admin)
                    .await?;
            }
            let nobody = Uuid::now_v7();
            assert_eq!(
                erasure::hold_left(&pool, &papers, &[WAITING, nobody], &at_once).await?,
                [
                    serde_json::json!({ "member_id": WAITING, "waiting": true, "left_at_restored": restored, "papers": i32::from(!restored) }),
                    serde_json::json!({ "member_id": nobody, "skipped": "unknown" }),
                ]
            );
            let held: (i64, i64, i64, String) = sqlx::query_as(
                "SELECT (SELECT count(*) FROM member.brokerage_membership_current), \
                 (SELECT count(*) FROM member.brokerage_membership_version), \
                 (SELECT count(*) FROM member.contact_version WHERE member_id = $1), \
                 (SELECT string_agg(document_type, ',') FROM member.broker_document)",
            )
            .bind(WAITING)
            .fetch_one(&admin)
            .await?;
            assert_eq!(
                held,
                (0, 1, 1, "power_of_attorney".to_owned()),
                "no place is theirs now, and nothing else of theirs is deleted"
            );
        }
        assert_eq!(
            papers.deleted(),
            [(WAITING, Some("business-documents/seal".to_owned()))]
        );
        // They asked not to wait: who started the run and why is recorded, for a member the store knows.
        erasure::ordered(&pool, &[WAITING, Uuid::now_v7()], "github:99999", "they asked").await?;
        let orders: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT object_id, actor_external, reason FROM member.audit_event WHERE action = 'member.erase'",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(orders, [(WAITING.to_string(), "github:99999".to_owned(), "they asked".to_owned())]);
        Ok(())
    })
    .await
}
