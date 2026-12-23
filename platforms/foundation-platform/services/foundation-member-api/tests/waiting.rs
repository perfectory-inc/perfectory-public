//! A member who left and whose days before the erasure are not over (`after_leave_days`): the erasure run holds them as
//! left, also after a restore took the leaving back, no place in an office is theirs, and nothing of theirs is deleted
//! but the papers that wait for no days. One who asked not to wait is erased by an order the audit record names.

use async_trait::async_trait;
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::{erasure, vault::MemberKeys};
use uuid::{uuid, Uuid};

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

const WAITING: Uuid = uuid!("99999999-0000-7000-8000-000000000001");

/// The synthetic member [`WAITING`] with a contact and an office.
const MEMBER: &str = "
INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user), ('erasure', session_user);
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

/// The files the run deleted.
#[derive(Default)]
struct Files(std::sync::Mutex<Vec<Option<String>>>);

#[async_trait]
impl MemberKeys for Files {
    async fn get(&self, _: Uuid) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(None)
    }
    async fn create(&self, _: Uuid, _: &[u8]) -> anyhow::Result<bool> {
        Ok(true)
    }
    async fn shred(&self, _: Uuid, only: Option<&str>) -> anyhow::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(only.map(str::to_owned));
        Ok(())
    }
    async fn keep(&self, _: Uuid, _: &str, _: Vec<u8>, _: &str) -> anyhow::Result<()> {
        Ok(())
    }
    async fn view_url(
        &self,
        _: Uuid,
        name: &str,
        _: std::time::Duration,
    ) -> anyhow::Result<String> {
        Ok(format!("https://example.invalid/{name}"))
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_waiting_to_be_erased_stays_left_after_a_restore_and_loses_only_what_waits_for_no_days(
) -> TestResult {
    run_in_disposable_database("member_waiting", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::raw_sql(MEMBER).execute(&pool).await?;
        erasure::left(&pool, WAITING).await?;
        let (files, at_once) = (Files::default(), ["seal_certificate".to_owned()]);
        for restored in [false, true] {
            if restored {
                sqlx::query("DELETE FROM member.member_version WHERE left_at IS NOT NULL")
                    .execute(&pool)
                    .await?;
            }
            let nobody = Uuid::now_v7();
            assert_eq!(
                erasure::hold_left(&pool, &files, &[WAITING, nobody], &at_once).await?,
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
            .fetch_one(&pool)
            .await?;
            assert_eq!(
                held,
                (0, 1, 1, "power_of_attorney".to_owned()),
                "no place is theirs now, and nothing else of theirs is deleted"
            );
        }
        assert_eq!(
            *files.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner),
            [Some("business-documents/seal".to_owned())]
        );
        // They asked not to wait: who started the run and why is recorded, for a member the store knows.
        erasure::ordered(&pool, &[WAITING, Uuid::now_v7()], "github:99999", "they asked").await?;
        let orders: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT object_id, actor_external, reason FROM member.audit_event WHERE action = 'member.erase'",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(orders, [(WAITING.to_string(), "github:99999".to_owned(), "they asked".to_owned())]);
        Ok(())
    })
    .await
}
