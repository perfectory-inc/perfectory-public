//! The Postgres operator action ledger, `catalog.operator_action` (root ADR-0282 §2).

use async_trait::async_trait;
use catalog_application::ports::{
    OperatorActionLedger, OperatorActionLedgerError, OperatorActionRecord,
};
use catalog_domain::operator_action::RUN_NOW;
use sqlx::PgPool;

/// Appends operator requests to `catalog.operator_action`; the table's triggers keep it append-only
/// and write each request's audit row in the same transaction (root ADR-0569 §3).
pub struct PgOperatorActionLedger {
    pool: PgPool,
}

impl PgOperatorActionLedger {
    /// Creates the ledger over a pool.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl OperatorActionLedger for PgOperatorActionLedger {
    async fn record(&self, record: &OperatorActionRecord) -> Result<(), OperatorActionLedgerError> {
        // The table's audit trigger writes the audit row in this same statement: both or neither.
        sqlx::query(
            "INSERT INTO catalog.operator_action
                 (id, job_id, action, actor, reason, requested_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(record.id)
        .bind(&record.lane_id)
        .bind(RUN_NOW)
        .bind(record.actor.to_string())
        .bind(&record.reason)
        .bind(record.requested_at)
        .bind(record.expires_at)
        .execute(&self.pool)
        .await
        .map_err(|error| OperatorActionLedgerError::Unavailable(error.to_string()))?;
        Ok(())
    }
}
