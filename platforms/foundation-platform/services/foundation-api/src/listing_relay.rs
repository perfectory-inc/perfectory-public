//! The listing outbox's relay, a background task of this always-running service.
//!
//! It polls `listing.outbox_event` and delivers each version event into the member service's inbox `member.listing_event` and each report decision event
//! into `member.listing_report_event`, once by its event id, the fields the member service tells a member from and
//! nothing of the listing or the report itself (scale-ledger S82). So an owner hears of a review, and a reporter and
//! an owner of a report's decision, within the poll interval and the member service's own look, and neither service reads the other's schema.
//! It connects as this service's role, a member of the runtime role, which reads and marks the outbox and adds to the
//! inbox; the lease, the retries and the quarantine stay foundation-outbox's.

use std::sync::Arc;

use async_trait::async_trait;
use foundation_outbox::{
    EventBroadcaster, EventEnvelope, OutboxScope, OutboxWorker, PublishError, PublisherConfig,
};
use sqlx::PgPool;
use tokio::sync::watch;

/// An event without all four fields (one written before events carried an owner) is delivered as nothing.
/// The conflict names no column: naming one reads it, and this role only adds to the inbox.
const DELIVER: &str = "INSERT INTO member.listing_event \
         (event_id, listing_id, version, status, owner_member_id, visibility, place_id, business_id, occurred_at) \
     SELECT $1, $2->>'listing_id', ($2->>'version')::integer, $2->>'status', ($2->>'owner_member_id')::uuid, \
         $2->'listing'->>'visibility', $2->'listing'->>'place_id', ($2->>'business_id')::uuid, $3 \
     WHERE $2->>'listing_id' IS NOT NULL AND $2->>'version' IS NOT NULL AND $2->>'status' IS NOT NULL \
         AND $2->>'owner_member_id' IS NOT NULL \
     ON CONFLICT DO NOTHING";

/// A decision event without its report, listing, decision and reporter is delivered as nothing.
const DELIVER_DECISION: &str = "INSERT INTO member.listing_report_event \
         (event_id, report_id, listing_id, decision, reporter_member_id, owner_member_id, brokerage_id, business_id, \
          listing_closed, reason, restrict_until, occurred_at) \
     SELECT $1, ($2->>'report_id')::uuid, $2->>'listing_id', $2->>'decision', ($2->>'reporter_member_id')::uuid, \
         ($2->>'owner_member_id')::uuid, ($2->>'brokerage_id')::uuid, ($2->>'business_id')::uuid, \
         ($2->>'listing_closed')::boolean, $2->>'reason', ($2->>'restrict_until')::timestamptz, $3 \
     WHERE $2->>'report_id' IS NOT NULL AND $2->>'listing_id' IS NOT NULL AND $2->>'decision' IS NOT NULL \
         AND $2->>'reporter_member_id' IS NOT NULL \
     ON CONFLICT DO NOTHING";

/// The listing outbox's receiver: its version and report decision events into the member service's inbox, every
/// other event to no one.
pub struct MemberInbox {
    /// The runtime role's connections.
    pub pool: PgPool,
}

#[async_trait]
impl EventBroadcaster for MemberInbox {
    async fn publish(&self, event: &EventEnvelope) -> Result<(), PublishError> {
        let deliver = match event.event_type.as_str() {
            foundation_outbox::LISTING_VERSION_APPENDED => DELIVER,
            foundation_outbox::LISTING_REPORT_DECIDED => DELIVER_DECISION,
            _ => return Ok(()),
        };
        sqlx::query(deliver)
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

/// Relays the listing outbox until `shutdown` turns true, polling at foundation-outbox's interval.
///
/// # Errors
/// The worker stopped on an error it could not retry past.
pub async fn run(pool: PgPool, shutdown: watch::Receiver<bool>) -> Result<(), PublishError> {
    let inbox = Arc::new(MemberInbox { pool: pool.clone() });
    OutboxWorker::new(
        pool,
        inbox,
        PublisherConfig::default(),
        OutboxScope::Listing,
    )
    .run(shutdown)
    .await
}
