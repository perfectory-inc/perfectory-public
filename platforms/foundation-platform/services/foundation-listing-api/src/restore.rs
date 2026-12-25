//! What staff took down by mistake, given back: the listing as it was right before, and what a report's decision brought
//! ended with it.
//!
//! Nothing written is rewritten. A listing comes back as a next version of what stood, and what was being changed as one
//! more after it, for a published listing names the version that is out. It asks no review again, but where the property
//! is may have changed under a contract that ended meanwhile, and that waits for one as it does when a contract ends
//! (`entrust`). A decision taken back is a row of `listing.listing_report_undone`, and restricts no one from then on.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{types::Json as Stored, PgConnection};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    audit::{audit_object, Actor},
    fields::{Contract, Fields},
    listing::{
        rules::{self, By, Facts},
        state::{ClosedReason, Publication, PublicationWord, Revision, Step},
        store::Listing,
    },
};

/// 직원이 매물을 내린 일.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct Removal {
    /// 신고를 확인하고 내렸다. 아니면 직원이 살펴보다 내렸다.
    pub by_report: bool,
    /// 직원이 회원에게 적은 까닭. 신고로 내렸으면 null 이고 `report_reason` 이 있다.
    #[schema(required = true)]
    pub reason: Option<String>,
    /// 신고의 까닭 코드(매물 계약의 `x-listing.report.reasons`). 신고한 사람과 신고에 덧붙인 말은 싣지 않는다.
    #[schema(required = true)]
    pub report_reason: Option<String>,
    /// 내린 때.
    pub removed_at: DateTime<Utc>,
}

/// The removal of a closed listing `l` that holds, as [`Removal`].
pub const REMOVED: &str =
    "CASE WHEN l.publication = 'closed' THEN (SELECT to_jsonb(r) FROM listing.removed r \
     WHERE r.listing_id = l.listing_id ORDER BY r.version DESC LIMIT 1) END AS removed";

/// A removal that may be taken back, with what it ended.
#[derive(Debug, sqlx::FromRow)]
pub struct Before {
    /// The version that took the listing down.
    version: i32,
    /// Whether a report's decision did.
    pub by_report: bool,
    publication: PublicationWord,
    closed_reason: Option<ClosedReason>,
    /// What is changed beside what stood: what its lister changes since it was taken down, or else what was being changed
    /// then, unless a contract ended since, which gives that up.
    revision: Option<Revision>,
    body: Option<Stored<Fields>>,
    /// Why a reviewer sent that back, while it was being mended.
    rejection_reason: Option<String>,
    to_mend: Option<Value>,
    /// The owner's fields before a contract that ended since it was taken down.
    owners: Option<Stored<Fields>>,
}

impl Before {
    /// What the removal of `listing_id` that holds ended; none when staff took nothing down that is down still.
    ///
    /// # Errors
    /// The store refuses the read.
    pub async fn of(reads: &mut PgConnection, listing_id: Uuid) -> sqlx::Result<Option<Self>> {
        sqlx::query_as(
            "SELECT r.version, r.by_report, was.publication, was.closed_reason, changed.revision, changed.body, \
                    told.reason AS rejection_reason, told.to_mend, ended.body AS owners \
               FROM listing.removed r \
               JOIN listing.listing l USING (listing_id) \
               JOIN listing.listing_version was ON was.listing_id = r.listing_id AND was.version = r.version - 1 \
               LEFT JOIN LATERAL (SELECT owners.body FROM listing.listing_version back \
                      JOIN listing.entrustment e ON e.listing_id = back.listing_id AND e.version < back.version \
                      JOIN listing.listing_version owners ON owners.listing_id = e.listing_id AND owners.version = e.from_version \
                     WHERE back.listing_id = r.listing_id AND back.version > r.version AND back.action = 'release' \
                     ORDER BY e.version DESC LIMIT 1) ended ON true \
               LEFT JOIN listing.listing_version changed ON changed.listing_id = r.listing_id AND changed.revision <> 'none' \
                AND changed.version = CASE WHEN l.revision <> 'none' THEN l.version WHEN ended.body IS NULL THEN was.version END \
               LEFT JOIN LATERAL (SELECT j.reason, j.to_mend FROM listing.rejection_reason j \
                     WHERE j.listing_id = r.listing_id::text AND j.version <= changed.version \
                       AND changed.revision IN ('draft', 'rejected') \
                       AND NOT EXISTS (SELECT FROM listing.listing_version later WHERE later.listing_id = r.listing_id \
                            AND later.version > j.version AND later.version <= changed.version \
                            AND later.revision NOT IN ('draft', 'rejected')) \
                     ORDER BY j.version DESC LIMIT 1) told ON true \
              WHERE r.listing_id = $1 ORDER BY r.version DESC LIMIT 1",
        )
        .bind(listing_id)
        .fetch_optional(reads)
        .await
    }

    /// `listing` as it comes back.
    ///
    /// # Errors
    /// It has no such step.
    pub fn restored(
        &self,
        contract: &Contract,
        listing: &Listing,
        facts: &Facts,
    ) -> Result<Restored, rules::Refusal> {
        let from = (listing.state.publication, listing.state.revision);
        let none = rules::Refusal::NoSuchStep(from.0, from.1);
        // One of no organization would be anyone's to see: whether it is open is read of its organization.
        if listing.organization.is_none() {
            return Err(none);
        }
        let was = Publication::of(self.publication, self.closed_reason).ok_or(none)?;
        let moved = was == Publication::Published
            && self
                .owners
                .as_ref()
                .is_some_and(|before| contract.reviews_again(&before.0, &listing.standing));
        let changed = self.revision.zip(self.body.as_ref());
        let (to, body) = match changed {
            _ if !moved => ((was, Revision::None), &listing.standing),
            // What its lister changes already goes through the review it needs anyway.
            Some((revision, body)) => ((Publication::Unpublished, revision), &body.0),
            None => (
                (Publication::Unpublished, Revision::InReview),
                &listing.standing,
            ),
        };
        let step = Step::Restore(to.0, to.1);
        let to = rules::step(from, listing.way(), By::Reviewer, step, facts)?;
        let back = Listing {
            updated_at: Utc::now(),
            // It is no newer than it was.
            published_at: listing.published_at,
            ..listing.next(to, body.clone())
        };
        let changing = changed
            .filter(|_| to.1 == Revision::None)
            .map(|(revision, body)| back.next((to.0, revision), body.0.clone()));
        Ok(Restored {
            undoes: json!({ "undoes": self.version }),
            sent_back: self.rejection_reason.as_ref().map_or_else(
                || json!({}),
                |reason| json!({ "rejection_reason": reason, "to_mend": self.to_mend }),
            ),
            back,
            changing,
        })
    }
}

/// What [`Before::restored`] writes, in this order.
#[derive(Debug)]
pub struct Restored {
    /// What stood.
    pub back: Listing,
    /// What its audit event says beside it.
    pub undoes: Value,
    /// What was being changed, when something was.
    pub changing: Option<Listing>,
    /// What that one's says: why it was sent back, while it is mended.
    pub sent_back: Value,
}

/// 직원이 매물을 내린 일을 직원이 보는 대로.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct RemovalRecord {
    /// 신고를 확인하고 내렸다. 아니면 직원이 살펴보다 내렸다.
    pub by_report: bool,
    /// 내리며 적은 까닭. 신고로 내렸으면 null 이고 `report_reason` 이 있다.
    #[schema(required = true)]
    pub reason: Option<String>,
    /// 신고의 까닭 코드(매물 계약의 `x-listing.report.reasons`).
    #[schema(required = true)]
    pub report_reason: Option<String>,
    /// 내리며 남긴 직원끼리의 메모.
    #[schema(required = true)]
    pub note: Option<String>,
    /// 내린 직원의 로그인 번호.
    #[schema(required = true)]
    pub removed_by: Option<String>,
    /// 내린 때.
    pub removed_at: DateTime<Utc>,
    /// 직원이 되돌린 일. 되돌리지 않았으면 null.
    #[schema(required = true)]
    pub undone: Option<TakenBack>,
}

/// Every time staff took `listing_id` down, oldest first.
///
/// # Errors
/// The store refuses the read.
pub async fn records(
    reads: &mut PgConnection,
    listing_id: Uuid,
) -> sqlx::Result<Vec<RemovalRecord>> {
    let rows: Vec<Stored<RemovalRecord>> = sqlx::query_scalar(
        "SELECT to_jsonb(r) FROM listing.removal_record r WHERE r.listing_id = $1 ORDER BY r.version",
    )
    .bind(listing_id)
    .fetch_all(reads)
    .await?;
    Ok(rows.into_iter().map(|Stored(row)| row).collect())
}

/// 결정을 거둔 일.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct TakenBack {
    /// 거둔 까닭. 직원끼리 본다.
    pub reason: String,
    /// 거둔 직원의 로그인 번호.
    pub undone_by: String,
    /// 거둔 때.
    pub undone_at: DateTime<Utc>,
}

/// Takes back the decision on `report_id`, which brought `brought`.
///
/// # Errors
/// The store refuses the write: it is taken back already.
pub async fn undo(
    tx: &mut PgConnection,
    report_id: Uuid,
    brought: &Value,
    staff: &str,
    reason: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO listing.listing_report_undone (report_id, reason, undone_by) VALUES ($1, $2, $3)",
    )
    .bind(report_id)
    .bind(reason)
    .bind(staff)
    .execute(&mut *tx)
    .await?;
    audit_object(
        tx,
        "listing_report",
        "listing_report.undo",
        Actor::Staff(staff),
        &report_id.to_string(),
        Some(brought),
        &json!({ "decision": null }),
        Some(reason),
    )
    .await
}
