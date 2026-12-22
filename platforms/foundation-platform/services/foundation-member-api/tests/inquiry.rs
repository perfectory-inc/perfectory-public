//! Every look of staff at customers' mail is audited, naming the mails by id and holding nothing of what they say.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::inquiry::{inquiries, inquiry, Mail, Mailbox};
use foundation_member_api::staff::looked;
use foundation_shared_kernel::staff_address::within;
use serde_json::{json, Value};

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// A mailbox of the synthetic mails `a` and `b`, `b` the newer.
struct Two;

#[async_trait]
impl Mailbox for Two {
    async fn list(&self) -> anyhow::Result<Vec<(DateTime<Utc>, String)>> {
        Ok(vec![
            (DateTime::UNIX_EPOCH, "a".to_owned()),
            (
                DateTime::UNIX_EPOCH + chrono::Duration::minutes(1),
                "b".to_owned(),
            ),
        ])
    }

    async fn read(&self, id: &str, _bytes: u64) -> anyhow::Result<Option<Mail>> {
        Ok(["a", "b"].contains(&id).then(|| Mail {
            bytes: b"X-SES-Virus-Verdict: PASS\r\nFrom: x@example.test\r\nSubject: s\r\n\r\nhi\r\n"
                .to_vec(),
            size: 9,
            at: DateTime::UNIX_EPOCH,
        }))
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn each_look_at_a_mail_is_one_audit_event_of_ids_and_the_staff_address_alone() -> TestResult {
    run_in_disposable_database("member_inquiry", |pool| async move {
        MIGRATOR.run(&pool).await?;
        sqlx::query(
            "INSERT INTO member.audit_writer (source, writer_role) VALUES ('member', session_user)",
        )
        .execute(&pool)
        .await?;
        let page = inquiries(&pool, &Two, "s1", None).await?;
        assert_eq!(page["inquiries"][0]["inquiry_id"], "b");
        assert_eq!(page["inquiries"][1]["from_address"], "x@example.test");
        assert!(inquiry(&pool, &Two, "s1", "gone").await?.is_none());
        let read = within(Some("192.0.2.7"), inquiry(&pool, &Two, "s1", "a"))
            .await?
            .unwrap_or_default();
        assert_eq!(read["subject"], "s");
        looked(&pool, "s1", "staff.sign_out", "s1", &json!({})).await?;
        let events: Vec<(String, String, String, Value)> = sqlx::query_as(
            "SELECT action, actor_subject, object_id, after FROM member.audit_event ORDER BY event_id",
        )
        .fetch_all(&pool)
        .await?;
        let event = |action: &str, object: &str, after: Value| {
            (
                action.to_owned(),
                "staff:s1".to_owned(),
                object.to_owned(),
                after,
            )
        };
        assert_eq!(
            events,
            [
                event(
                    "inquiry.list",
                    "inquiries",
                    json!({ "inquiry_ids": ["b", "a"], "address": null })
                ),
                event("inquiry.read", "a", json!({ "attributes": ["mail"], "address": "192.0.2.7" })),
                event("staff.sign_out", "s1", json!({ "address": null })),
            ]
        );
        Ok(())
    })
    .await
}
