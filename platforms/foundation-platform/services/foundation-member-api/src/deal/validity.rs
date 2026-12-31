//! Whether a buyer still looks for a place: the daily run asks, and a request nobody answers for rests until they do.
//!
//! What its member does for it ([`super::store::record`]) answers, and so does writing to its agent
//! ([`answered_by_writing`]). What it rests from is read against the day (`lapses_on`): its agent's work, the list of
//! requests, the offices told of it and the listings sent.

use anyhow::Context as _;
use chrono::NaiveDate;
use serde::Deserialize;
use service_shell::commit;
use sqlx::{Acquire, PgConnection, Postgres};
use uuid::Uuid;

/// The listings' contract, whose days a request is asked by too.
const CONTRACT: &str = include_str!("../../../../config/listing.contract.json");

/// When a request is asked of and how long it is worked on unanswered (`x-listing.validity`).
#[derive(Debug, Deserialize)]
pub struct Validity {
    ask_again_days: i32,
    lapses_after_days: i32,
    /// The day those begin to count: unset, none rests.
    pub lapses_from: Option<NaiveDate>,
}

impl Validity {
    /// The contract's days.
    ///
    /// # Errors
    /// The contract does not hold them.
    pub fn from_contract() -> anyhow::Result<Self> {
        let contract: serde_json::Value = serde_json::from_str(CONTRACT)?;
        serde_json::from_value(contract["x-listing"]["validity"].clone())
            .context("listing.contract.json says no validity")
    }
}

/// Asks the members whose buying requests have been still for as long as `validity` says, once each: how many were asked.
///
/// Until when each unanswered one is worked on is written with it. One whose sale is signed waits for its balance,
/// and one that waits for its member to agree again asks them that already. Run twice, or a day late, it does the same.
///
/// # Errors
/// The store cannot be written.
pub async fn ask(
    store: impl Acquire<'_, Database = Postgres>,
    validity: &Validity,
) -> sqlx::Result<u64> {
    let mut tx = store.begin().await?;
    let asked = sqlx::query(
        "WITH due AS (UPDATE member.deal_request r SET asked_at = now() FROM member.acting_member m \
             WHERE m.member_id = r.member_id AND r.side = 'buy' AND r.status IN ('received', 'working') \
               AND r.asked_at IS NULL AND r.confirmed_on + $1::int <= listing.today() \
               AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id) \
             RETURNING r.request_id, r.member_id) \
         INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
         SELECT gen_random_uuid(), member_id, 'deal_still_looking', 'deal_request', request_id::text FROM due",
    )
    .bind(validity.ask_again_days)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query(
        "UPDATE member.deal_request r SET lapses_on = days.lapses_on FROM (SELECT request_id, \
             CASE WHEN $1::date IS NOT NULL THEN greatest((asked_at AT TIME ZONE 'Asia/Seoul')::date, $1) + $2::int END AS lapses_on \
             FROM member.deal_request WHERE asked_at IS NOT NULL AND status <> 'ended') days \
         WHERE days.request_id = r.request_id AND r.asked_at IS NOT NULL AND r.lapses_on IS DISTINCT FROM days.lapses_on",
    )
    .bind(validity.lapses_from)
    .bind(validity.lapses_after_days)
    .execute(&mut *tx)
    .await?;
    commit(tx).await?;
    Ok(asked)
}

/// Takes what `member_id` writes in `conversation_id` as their answer, when a request of theirs it is about was asked of.
///
/// A message from a request that rests would reach no one's list.
///
/// # Errors
/// The store cannot be written.
pub async fn answered_by_writing(
    tx: &mut PgConnection,
    member_id: Uuid,
    conversation_id: Uuid,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.deal_request r SET confirmed_on = listing.today(), asked_at = NULL, lapses_on = NULL \
         FROM member.conversation c WHERE c.conversation_id = $1 AND c.request_id = r.request_id AND r.member_id = $2 \
           AND r.asked_at IS NOT NULL",
    )
    .bind(conversation_id)
    .bind(member_id)
    .execute(tx)
    .await?;
    Ok(())
}
