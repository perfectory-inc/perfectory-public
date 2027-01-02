//! Every look of staff at customers' mail is on record, naming the mails by id and holding nothing of what they say.

mod shared;

use std::sync::Arc;

use axum::http::Method;
use foundation_disposable_database::{run_in_production_database, TestResult};
use serde_json::{json, Value};
use shared::{
    service::{ask, code, Rig},
    TwoMails,
};

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn each_look_at_a_mail_is_one_audit_event_of_ids_and_the_staff_address_alone() -> TestResult {
    run_in_production_database("member_inquiry", |admin| async move {
        let rig = Rig::new(admin, |state| state.mailbox = Some(Arc::new(TwoMails))).await?;
        let staff = rig.staff_as("s1", "Operator")?;
        let (_, page) = rig.get(&staff, "/v1/staff/inquiries").await?;
        assert_eq!(page["inquiries"][0]["inquiry_id"], "b");
        assert_eq!(page["inquiries"][1]["from_address"], "x@example.test");
        let gone = rig.get(&staff, "/v1/staff/inquiries/gone").await?;
        assert_eq!(code(&gone), (404, "no_such_inquiry"));
        let (_, read) = rig.get(&staff, "/v1/staff/inquiries/a").await?;
        assert_eq!(read["subject"], "s");
        let left = json!({ "event": "sign_out" });
        let out = ask(
            &rig.app,
            Method::POST,
            "/v1/staff/sessions",
            &staff,
            Some(left),
        );
        assert_eq!(out.await?.0, 204);
        let events: Vec<(String, String, String, Value)> = sqlx::query_as(
            "SELECT action, actor_subject, object_id, after FROM audit.event ORDER BY event_id",
        )
        .fetch_all(&rig.admin)
        .await?;
        let event = |action: &str, object: &str, after: Value| {
            (action.to_owned(), "s1".to_owned(), object.to_owned(), after)
        };
        assert_eq!(
            events,
            [
                event(
                    "staff.list",
                    "/v1/staff/inquiries",
                    json!({
                        "route": "GET /v1/staff/inquiries", "path": {}, "seen": { "inquiry_id": ["a", "b"] },
                        "member_ids": [], "address": null,
                    })
                ),
                event(
                    "staff.read",
                    "a",
                    json!({
                        "route": "GET /v1/staff/inquiries/{inquiry_id}", "path": { "inquiry_id": "a" }, "seen": {},
                        "member_ids": [], "address": null,
                    })
                ),
                event("staff.sign_out", "s1", json!({ "address": null })),
            ]
        );
        Ok(())
    })
    .await
}
