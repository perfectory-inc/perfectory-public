//! Every look of staff at customers' mail is audited, naming the mails by id and holding nothing of what they say.

mod shared;

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::inquiry::{inquiries, inquiry, Show};
use foundation_member_api::staff::looked;
use foundation_shared_kernel::staff_address::within;
use serde_json::{json, Value};
use shared::TwoMails;

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn each_look_at_a_mail_is_one_audit_event_of_ids_and_the_staff_address_alone() -> TestResult {
    run_in_production_database("member_inquiry", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let page = inquiries(&pool, &TwoMails, "s1", None, Show::All).await?;
        assert_eq!(page["inquiries"][0]["inquiry_id"], "b");
        assert_eq!(page["inquiries"][1]["from_address"], "x@example.test");
        assert!(inquiry(&pool, &TwoMails, "s1", "gone").await?.is_none());
        let read = within(Some("192.0.2.7"), inquiry(&pool, &TwoMails, "s1", "a"))
            .await?
            .unwrap_or_default();
        assert_eq!(read["subject"], "s");
        looked(&pool, "s1", "staff.sign_out", "s1", &json!({})).await?;
        let events: Vec<(String, String, String, Value)> = sqlx::query_as(
            "SELECT action, actor_subject, object_id, after FROM audit.event ORDER BY event_id",
        )
        .fetch_all(&admin)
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
                event(
                    "inquiry.read",
                    "a",
                    json!({ "attributes": ["mail"], "address": "192.0.2.7" })
                ),
                event("staff.sign_out", "s1", json!({ "address": null })),
            ]
        );
        Ok(())
    })
    .await
}
