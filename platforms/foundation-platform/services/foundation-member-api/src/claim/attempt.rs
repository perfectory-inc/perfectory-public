//! A member's claims and joins are answered one at a time, and stop for the day once too many were refused.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use foundation_shared_kernel::MemberId;
use serde_json::json;
use sqlx::{PgConnection, PgPool};

use crate::{audit, refusal::Reason, Queries};

impl Queries {
    /// Lets the member's claim be answered, held while it is, or says why not now: their claims were refused
    /// `x-member.claims.failures_per_day` times in the last day, one the tax office has yet to answer for counted too, office and business claims together, or another of
    /// theirs is being answered. One at a time, since claims sent together would all pass the count before any of them
    /// is counted.
    pub(crate) async fn may_claim(
        &self,
        pool: &PgPool,
        member_id: MemberId,
    ) -> sqlx::Result<Result<Answering<'_>, Reason>> {
        // shortcut: held in this process, so each copy of the service lets one through; a row in the store is the
        // upgrade once more than a few copies run.
        if !self
            .answering
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(member_id)
        {
            return Ok(Err(Reason::StillAnswering));
        }
        let answering = Answering {
            members: &self.answering,
            member_id,
        };
        let failures: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM member.refused_attempt \
                     WHERE member_id = $1 AND refused_at > now() - interval '1 day') \
                  + (SELECT count(*) FROM member.claim \
                     WHERE member_id = $1 AND ask_again_at IS NOT NULL AND state IN ('checking', 'waiting'))",
        )
        .bind(member_id)
        .fetch_one(pool)
        .await?;
        Ok(if failures < self.claim_failures_per_day {
            Ok(answering)
        } else {
            Err(Reason::TooManyFailures)
        })
    }
}

/// A member's claim being answered; dropped, their next may be.
pub struct Answering<'a> {
    members: &'a Mutex<HashSet<MemberId>>,
    member_id: MemberId,
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        self.members
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.member_id);
    }
}

/// Counts a refused claim or join against `member_id`'s day, `why` in its audit event.
///
/// # Errors
/// The store cannot be written.
pub async fn count(tx: &mut PgConnection, member_id: MemberId, why: &str) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO member.refused_attempt (member_id) VALUES ($1)")
        .bind(member_id)
        .execute(&mut *tx)
        .await?;
    audit(
        tx,
        "claim.refused",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "why": why }),
    )
    .await
}
