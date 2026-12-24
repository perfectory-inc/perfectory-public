//! The listing outbox's relay on the production database, as the login of the staff API that runs it.

use foundation_api::listing_relay::MemberInbox;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_outbox::{EventBroadcaster as _, EventEnvelope, OutboxScope};
use serde_json::json;
use uuid::Uuid;

fn event(event_type: &str, payload: serde_json::Value) -> EventEnvelope {
    EventEnvelope {
        event_id: Uuid::now_v7(),
        event_type: event_type.to_owned(),
        payload,
        occurred_at: chrono::Utc::now(),
        scope: OutboxScope::Listing,
    }
}

/// A version or report decision event lands in the inbox once however often the relay delivers it; an ownerless version
/// or other event, never.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_version_event_lands_in_the_member_inbox_once() -> TestResult {
    run_in_production_database("member_inbox", |admin| async move {
        let inbox = MemberInbox { pool: login(&admin, "foundation_staff").await? };
        let (owner, lister) = (Uuid::now_v7(), Uuid::now_v7());
        let appended = foundation_outbox::LISTING_VERSION_APPENDED;
        let version = event(
            appended,
            json!({"listing_id": "l-1", "version": 2, "status": "in_review", "owner_member_id": owner,
                   "business_id": lister, "listing": {"visibility": "verified_business", "place_id": "place-1"}}),
        );
        inbox.publish(&version).await?;
        inbox.publish(&version).await?;
        inbox
            .publish(&event(appended, json!({"listing_id": "l-old", "version": 1, "status": "published"})))
            .await?;
        inbox.publish(&event("listing.other.v1", json!({"listing_id": "l-1"}))).await?;
        let (report, reporter, office, business) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let decided = event(
            foundation_outbox::LISTING_REPORT_DECIDED,
            json!({"report_id": report, "listing_id": "l-1", "decision": "warn", "reporter_member_id": reporter,
                   "owner_member_id": owner, "brokerage_id": office, "business_id": business, "reason": "wrong_price",
                   "restrict_until": "2099-01-01T00:00:00Z", "listing_closed": true}),
        );
        inbox.publish(&decided).await?;
        inbox.publish(&decided).await?;
        let decisions: Vec<(Uuid, Uuid, String, Uuid, Option<Uuid>)> = sqlx::query_as(
            "SELECT event_id, report_id, decision, reporter_member_id, owner_member_id \
             FROM member.listing_report_event",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(decisions, vec![(decided.event_id, report, "warn".to_owned(), reporter, Some(owner))]);
        let told_from: serde_json::Value = sqlx::query_scalar(
            "SELECT jsonb_build_array(brokerage_id, business_id, listing_closed, reason, \
                 restrict_until = '2099-01-01T00:00:00Z') FROM member.listing_report_event",
        )
        .fetch_one(&admin)
        .await?;
        assert_eq!(told_from, json!([office, business, true, "wrong_price", true]));
        let of_the_listing: serde_json::Value =
            sqlx::query_scalar("SELECT jsonb_build_array(visibility, place_id, business_id) FROM member.listing_event")
                .fetch_one(&admin)
                .await?;
        assert_eq!(of_the_listing, json!(["verified_business", "place-1", lister]));
        let held: Vec<(Uuid, String, i32, String, Uuid)> = sqlx::query_as(
            "SELECT event_id, listing_id, version, status, owner_member_id FROM member.listing_event",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(held, vec![(version.event_id, "l-1".to_owned(), 2, "in_review".to_owned(), owner)]);
        Ok(())
    })
    .await
}
