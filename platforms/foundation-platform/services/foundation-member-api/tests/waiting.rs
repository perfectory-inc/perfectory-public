//! A member who left and whose days before the erasure are not over (`after_leave_days`): the erasure run holds them as
//! left, also after a restore took the leaving back, no place in an office is theirs, and nothing of theirs is deleted.

use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::erasure;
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
VALUES ('99999999-0000-7000-8000-000000000003', '99999999-0000-7000-8000-000000000001', 1, 'broker', true);";

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_waiting_to_be_erased_stays_left_after_a_restore_and_loses_nothing() -> TestResult
{
    run_in_disposable_database("member_waiting", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::raw_sql(MEMBER).execute(&pool).await?;
        erasure::left(&pool, WAITING).await?;
        for restored in [false, true] {
            if restored {
                sqlx::query("DELETE FROM member.member_version WHERE left_at IS NOT NULL")
                    .execute(&pool)
                    .await?;
            }
            let nobody = Uuid::now_v7();
            assert_eq!(
                erasure::hold_left(&pool, &[WAITING, nobody]).await?,
                [
                    serde_json::json!({ "member_id": WAITING, "waiting": true, "left_at_restored": restored }),
                    serde_json::json!({ "member_id": nobody, "skipped": "unknown" }),
                ]
            );
            let held: (i64, i64, i64) = sqlx::query_as(
                "SELECT (SELECT count(*) FROM member.brokerage_membership_current), \
                 (SELECT count(*) FROM member.brokerage_membership_version), \
                 (SELECT count(*) FROM member.contact_version WHERE member_id = $1)",
            )
            .bind(WAITING)
            .fetch_one(&pool)
            .await?;
            assert_eq!(held, (0, 1, 1), "no place is theirs now, and nothing of theirs is deleted");
        }
        Ok(())
    })
    .await
}
