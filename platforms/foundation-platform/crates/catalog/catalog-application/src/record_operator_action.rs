//! Use case for recording an operator's `run_now` of an AWS lane (root ADR-0282 §1, §2).
//!
//! The ledger row is the request the AWS Dagster's sensor reads (2026-12-11 addendum).

use std::sync::Arc;

use catalog_domain::operator_action::{check_reason, OperatorActionError, RUN_NOW_EXPIRY_MINUTES};
use chrono::{DateTime, Duration, Utc};
use foundation_shared_kernel::ids::StaffId;
use uuid::Uuid;

use crate::ports::{OperatorActionLedger, OperatorActionLedgerError, OperatorActionRecord};

/// A request as the caller sent it, for a lane the caller has checked is listed.
pub struct RecordOperatorActionInput {
    /// The lane's id in the AWS lanes of `orchestration/jobs.v1.json`.
    pub lane_id: String,
    /// Why, in one line.
    pub reason: String,
    /// The authorized staff member.
    pub actor: StaffId,
}

/// Why a request was not recorded.
#[derive(Debug, thiserror::Error)]
pub enum RecordOperatorActionError {
    /// The request failed a rule and never reached the ledger.
    #[error(transparent)]
    Invalid(#[from] OperatorActionError),
    /// The ledger could not be written; nothing was recorded.
    #[error(transparent)]
    Ledger(#[from] OperatorActionLedgerError),
}

/// Checks a request and appends it to the operator action ledger.
pub struct RecordOperatorAction {
    ledger: Arc<dyn OperatorActionLedger>,
}

impl RecordOperatorAction {
    /// Creates the use case over a ledger.
    #[must_use]
    pub fn new(ledger: Arc<dyn OperatorActionLedger>) -> Self {
        Self { ledger }
    }

    /// Records one request at `now`; it expires [`RUN_NOW_EXPIRY_MINUTES`] later.
    ///
    /// # Errors
    ///
    /// Returns [`RecordOperatorActionError::Invalid`] for a reason that is not one line of 1 to
    /// 300 characters; the ledger is not called. Returns [`RecordOperatorActionError::Ledger`]
    /// when the ledger cannot be written.
    pub async fn execute(
        &self,
        input: RecordOperatorActionInput,
        now: DateTime<Utc>,
    ) -> Result<OperatorActionRecord, RecordOperatorActionError> {
        check_reason(&input.reason)?;
        let record = OperatorActionRecord {
            id: Uuid::new_v4(),
            lane_id: input.lane_id,
            actor: input.actor,
            reason: input.reason,
            requested_at: now,
            expires_at: now + Duration::minutes(RUN_NOW_EXPIRY_MINUTES),
        };
        self.ledger.record(&record).await?;
        Ok(record)
    }
}
