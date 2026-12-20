//! The member service's inbox: the relay delivers each version event of the listing service's outbox into
//! `member.listing_event`, once by its event id, the fields the member service tells an owner from and nothing of the
//! listing itself (scale-ledger S82). The member service reads only that table, never the listing schema.

use async_trait::async_trait;
use foundation_outbox::{EventBroadcaster, EventEnvelope, PublishError};
use sqlx::PgPool;

/// An event without all four fields (one written before events carried an owner) is delivered as nothing.
const DELIVER: &str = "INSERT INTO member.listing_event \
         (event_id, listing_id, version, status, owner_member_id, occurred_at) \
     SELECT $1, $2->>'listing_id', ($2->>'version')::integer, $2->>'status', ($2->>'owner_member_id')::uuid, $3 \
     WHERE $2->>'listing_id' IS NOT NULL AND $2->>'version' IS NOT NULL AND $2->>'status' IS NOT NULL \
         AND $2->>'owner_member_id' IS NOT NULL \
     ON CONFLICT (event_id) DO NOTHING";

/// The listing outbox's receiver: its version events into the member service's inbox, every other event to no one.
pub(super) struct MemberInbox {
    pool: PgPool,
}

impl MemberInbox {
    pub(super) const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl EventBroadcaster for MemberInbox {
    async fn publish(&self, event: &EventEnvelope) -> Result<(), PublishError> {
        if event.event_type != foundation_listing_api::VERSION_APPENDED {
            return Ok(());
        }
        sqlx::query(DELIVER)
            .bind(event.event_id)
            .bind(&event.payload)
            .bind(event.occurred_at)
            .execute(&self.pool)
            .await
            .map_err(|error| {
                PublishError::Broadcaster(format!("member inbox delivery failed: {error}"))
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use foundation_outbox::{EventBroadcaster as _, EventEnvelope, OutboxScope};
    use serde_json::json;
    use uuid::Uuid;

    use super::MemberInbox;

    fn event(event_type: &str, payload: serde_json::Value) -> EventEnvelope {
        EventEnvelope {
            event_id: Uuid::now_v7(),
            event_type: event_type.to_owned(),
            payload,
            occurred_at: chrono::Utc::now(),
            scope: OutboxScope::Listing,
        }
    }

    /// A version event lands in the inbox once however often it is delivered; an ownerless or other event, never.
    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_listing_version_event_lands_in_the_member_inbox_once(
    ) -> foundation_disposable_database::TestResult {
        foundation_disposable_database::run_in_disposable_database("member_inbox", |pool| async move {
            sqlx::migrate!("../../migrations").run(&pool).await?;
            let inbox = MemberInbox::new(pool.clone());
            let owner = Uuid::now_v7();
            let appended = foundation_listing_api::VERSION_APPENDED;
            let version = event(
                appended,
                json!({"listing_id": "l-1", "version": 2, "status": "in_review", "owner_member_id": owner}),
            );
            inbox.publish(&version).await?;
            inbox.publish(&version).await?;
            inbox.publish(&event(appended, json!({"listing_id": "l-old", "version": 1, "status": "published"}))).await?;
            inbox.publish(&event("listing.other.v1", json!({"listing_id": "l-1"}))).await?;
            let held: Vec<(Uuid, String, i32, String, Uuid)> = sqlx::query_as(
                "SELECT event_id, listing_id, version, status, owner_member_id FROM member.listing_event",
            )
            .fetch_all(&pool)
            .await?;
            assert_eq!(held, vec![(version.event_id, "l-1".to_owned(), 2, "in_review".to_owned(), owner)]);
            Ok(())
        })
        .await
    }
}
