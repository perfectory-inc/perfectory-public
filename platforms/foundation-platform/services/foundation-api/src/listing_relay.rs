//! The listing outbox's relay: a background task of this always-running service polls `listing.outbox_event` and
//! delivers each version event into the member service's inbox `member.listing_event` and each report decision event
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
         (event_id, listing_id, version, status, owner_member_id, visibility, occurred_at) \
     SELECT $1, $2->>'listing_id', ($2->>'version')::integer, $2->>'status', ($2->>'owner_member_id')::uuid, \
         $2->'listing'->>'visibility', $3 \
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
struct MemberInbox {
    pool: PgPool,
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

#[cfg(test)]
mod tests {
    use foundation_outbox::{EventBroadcaster as _, EventEnvelope, OutboxScope};
    use serde_json::json;
    use sqlx::{postgres::PgPoolOptions, PgPool};
    use uuid::Uuid;

    use super::MemberInbox;

    const GRANTS: &str = include_str!("../../../infra/compose/grant-foundation-runtime.sql");

    /// A pool whose one session is the runtime role with what the platform lets it do in the schema member.
    async fn as_runtime_role(pool: &PgPool) -> anyhow::Result<PgPool> {
        sqlx::raw_sql(
            "DO $$ BEGIN CREATE ROLE foundation_api; EXCEPTION WHEN duplicate_object THEN NULL; END $$",
        )
        .execute(pool)
        .await?;
        // Comments go first: one may hold a `;`.
        let statements: String = GRANTS
            .lines()
            .map(|line| line.split("--").next().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n");
        for grant in statements.split(';').filter(|statement| {
            statement.trim_start().starts_with("GRANT")
                && statement.contains("member")
                && statement.split_whitespace().last() == Some("foundation_api")
        }) {
            sqlx::raw_sql(grant).execute(pool).await?;
        }
        Ok(PgPoolOptions::new()
            .max_connections(1)
            .after_connect(|connection, _| {
                Box::pin(async move {
                    sqlx::query("SET ROLE foundation_api")
                        .execute(connection)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(pool.connect_options().as_ref().clone())
            .await?)
    }

    fn event(event_type: &str, payload: serde_json::Value) -> EventEnvelope {
        EventEnvelope {
            event_id: Uuid::now_v7(),
            event_type: event_type.to_owned(),
            payload,
            occurred_at: chrono::Utc::now(),
            scope: OutboxScope::Listing,
        }
    }

    /// A version or report decision event lands in the inbox once however often the runtime role, with its own grants,
    /// delivers it; an ownerless version or other event, never.
    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_listing_version_event_lands_in_the_member_inbox_once(
    ) -> foundation_disposable_database::TestResult {
        foundation_disposable_database::run_in_disposable_database("member_inbox", |pool| async move {
            crate::MIGRATOR.run(&pool).await?;
            let inbox = MemberInbox { pool: as_runtime_role(&pool).await? };
            let owner = Uuid::now_v7();
            let appended = foundation_outbox::LISTING_VERSION_APPENDED;
            let version = event(
                appended,
                json!({"listing_id": "l-1", "version": 2, "status": "in_review", "owner_member_id": owner,
                       "listing": {"visibility": "verified_business"}}),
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
            .fetch_all(&pool)
            .await?;
            assert_eq!(decisions, vec![(decided.event_id, report, "warn".to_owned(), reporter, Some(owner))]);
            let told_from: serde_json::Value = sqlx::query_scalar(
                "SELECT jsonb_build_array(brokerage_id, business_id, listing_closed, reason, \
                     restrict_until = '2099-01-01T00:00:00Z') FROM member.listing_report_event",
            )
            .fetch_one(&pool)
            .await?;
            assert_eq!(told_from, json!([office, business, true, "wrong_price", true]));
            let visibility: Option<String> =
                sqlx::query_scalar("SELECT visibility FROM member.listing_event").fetch_one(&pool).await?;
            assert_eq!(visibility.as_deref(), Some("verified_business"));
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
