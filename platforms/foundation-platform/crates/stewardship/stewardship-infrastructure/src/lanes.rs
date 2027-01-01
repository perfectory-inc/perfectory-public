//! What the lanes do with the review: put its lists in place and read what staff decided. They hold neither a claim nor a
//! decision: those are staff's alone to write.

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use stewardship_domain::fold::{
    FoldableDecision, LegalDongDecision, LegalDongDecisionExport,
    LEGAL_DONG_DECISIONS_SCHEMA_VERSION,
};
use stewardship_domain::handoff::ReviewHandoff;
use stewardship_domain::{ItemKind, StewardshipError};
use uuid::Uuid;

use crate::{map_sqlx, parse_outcome, parse_reason};

/// The items of one list: a unit's (`$1`), or of `place_reference` one source's (`$2`).
const OF_THE_LIST: &str =
    "unit = $1 AND ($2::text IS NULL OR split_part(subject_code, '|', 1) = $2)";

/// The review as the lanes have it.
#[derive(Clone)]
pub struct PgLineageReviewLists {
    pool: PgPool,
}

impl PgLineageReviewLists {
    /// The review in `pool`, signed in as the lanes.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Every standing decision that writes lineage: lineage-writing, standing (not
    /// superseded), in effect (no second person needed, or approved), and made on a lineage whose
    /// snapshots are known. Oldest first, so a correction folds after what it corrects.
    ///
    /// The review list is not asked, so a lineage built again from nothing takes its decisions back: each holds what it
    /// was made on, and every reader of the lineage leaves out one whose evidence has changed since.
    ///
    /// # Errors
    /// Returns a persistence failure.
    pub async fn foldable_decisions(&self) -> Result<Vec<FoldableDecision>, StewardshipError> {
        let rows = sqlx::query(
            "SELECT d.decision_id, d.subject_code, d.outcome, d.predecessor_code, d.reason_code,
                    d.decided_by, d.decided_at, d.evidence_etag, d.idempotency_key,
                    d.relation, d.from_snapshot_id, d.to_snapshot_id
             FROM staff.lineage_steward_decision d
             LEFT JOIN staff.lineage_steward_approval a USING (decision_id)
             WHERE d.unit = 'parcel' AND d.outcome IN ('link', 'not_a_link')
               AND (NOT d.requires_approval OR a.verdict = 'approved')
               AND NOT EXISTS (SELECT 1 FROM staff.lineage_steward_decision s
                               WHERE s.supersedes_decision_id = d.decision_id)
               AND d.from_snapshot_id IS NOT NULL AND d.to_snapshot_id IS NOT NULL
             ORDER BY d.decided_at, d.decision_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        rows.iter()
            .map(|row| {
                let reason: Option<String> = row.try_get("reason_code").map_err(map_sqlx)?;
                Ok(FoldableDecision {
                    decision_id: row.try_get("decision_id").map_err(map_sqlx)?,
                    subject_code: row.try_get("subject_code").map_err(map_sqlx)?,
                    outcome: parse_outcome(
                        &row.try_get::<String, _>("outcome").map_err(map_sqlx)?,
                    )?,
                    predecessor_code: row.try_get("predecessor_code").map_err(map_sqlx)?,
                    reason_code: reason.as_deref().map(parse_reason).transpose()?,
                    decided_by: row.try_get("decided_by").map_err(map_sqlx)?,
                    decided_at: row.try_get("decided_at").map_err(map_sqlx)?,
                    evidence_etag: row.try_get("evidence_etag").map_err(map_sqlx)?,
                    idempotency_key: row.try_get("idempotency_key").map_err(map_sqlx)?,
                    relation: row.try_get("relation").map_err(map_sqlx)?,
                    from_snapshot_id: row.try_get("from_snapshot_id").map_err(map_sqlx)?,
                    to_snapshot_id: row.try_get("to_snapshot_id").map_err(map_sqlx)?,
                })
            })
            .collect()
    }

    /// The 법정동 pairs a steward approved: approvals (`link`) that stand — not
    /// superseded, the latest lineage-writing decision of their item. Oldest first. The pairing checks each against the
    /// codes and the list it makes itself, leaves out one made on other candidates than that list offers, and every pair its
    /// table holds.
    ///
    /// # Errors
    /// Returns a persistence failure.
    pub async fn legal_dong_decisions(&self) -> Result<LegalDongDecisionExport, StewardshipError> {
        let rows = sqlx::query(
            "SELECT d.decision_id, d.subject_code, d.predecessor_code, d.decided_by, d.decided_at,
                    d.evidence_etag, d.reason_code, d.note
             FROM staff.lineage_steward_decision d
             LEFT JOIN staff.lineage_steward_approval a USING (decision_id)
             WHERE d.unit = 'legal_dong' AND d.outcome = 'link'
               AND (NOT d.requires_approval OR a.verdict = 'approved')
               AND NOT EXISTS (SELECT 1 FROM staff.lineage_steward_decision s
                               WHERE s.supersedes_decision_id = d.decision_id)
               AND NOT EXISTS (SELECT 1 FROM staff.lineage_steward_decision l
                               WHERE l.item_id = d.item_id
                                 AND l.outcome IN ('link', 'not_a_link')
                                 AND (l.decided_at, l.decision_id) > (d.decided_at, d.decision_id))
             ORDER BY d.decided_at, d.decision_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let decisions = rows
            .iter()
            .map(|row| {
                let reason: Option<String> = row.try_get("reason_code").map_err(map_sqlx)?;
                Ok(LegalDongDecision {
                    decision_id: row.try_get("decision_id").map_err(map_sqlx)?,
                    old_code: row.try_get("subject_code").map_err(map_sqlx)?,
                    new_code: row
                        .try_get::<Option<String>, _>("predecessor_code")
                        .map_err(map_sqlx)?
                        .unwrap_or_default(),
                    evidence_etag: row.try_get("evidence_etag").map_err(map_sqlx)?,
                    decided_by: row.try_get("decided_by").map_err(map_sqlx)?,
                    decided_at: row.try_get("decided_at").map_err(map_sqlx)?,
                    reason_code: reason.as_deref().map(parse_reason).transpose()?,
                    note: row.try_get("note").map_err(map_sqlx)?,
                })
            })
            .collect::<Result<Vec<_>, StewardshipError>>()?;
        Ok(LegalDongDecisionExport {
            schema_version: LEGAL_DONG_DECISIONS_SCHEMA_VERSION.to_owned(),
            decision_count: decisions.len(),
            decisions,
        })
    }

    /// Replaces a list's review items with the whole list a run handed off.
    ///
    /// One transaction: the list's items are deleted and the handoff's inserted, so a reader sees
    /// the old list or the new one, never half of each. A `place_reference` list is one source's:
    /// every other source's items stay. What staff hold and decided is theirs: a claim
    /// on an item that left ends by itself, and a decision stays.
    /// A handoff older than the one loaded is refused — the projection never moves back in time.
    ///
    /// # Errors
    /// Returns [`StewardshipError::InvalidState`] for an older handoff, or a persistence failure.
    pub async fn replace_review_items(
        &self,
        handoff: &ReviewHandoff,
    ) -> Result<LoadVerdict, StewardshipError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // Serialize concurrent loads of the unit before reading what is loaded.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('lineage_review_item:' || $1))")
            .bind(&handoff.unit)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        let loaded = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT max(queue_published_at) AS published, array_agg(item_id) AS ids
             FROM lineage.review_item WHERE {OF_THE_LIST}"
        )))
        .bind(&handoff.unit)
        .bind(&handoff.source)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let published: Option<DateTime<Utc>> = loaded.try_get("published").map_err(map_sqlx)?;
        if let Some(at) = published.filter(|at| *at > handoff.published_at_utc) {
            return Err(StewardshipError::InvalidState(format!(
                "the loaded queue was published at {at} and this handoff at {}; refusing to go back",
                handoff.published_at_utc
            )));
        }
        let previous: Vec<Uuid> = loaded
            .try_get::<Option<Vec<Uuid>>, _>("ids")
            .map_err(map_sqlx)?
            .unwrap_or_default();
        let incoming: HashSet<Uuid> = handoff.items.iter().map(|item| item.item_id).collect();
        let kept = previous.iter().filter(|id| incoming.contains(id)).count();

        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM lineage.review_item WHERE {OF_THE_LIST}"
        )))
        .bind(&handoff.unit)
        .bind(&handoff.source)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let items = &handoff.items;
        sqlx::query(
            "INSERT INTO lineage.review_item
             (item_id, unit, subject_code, status, candidates_json, evidence_etag,
              from_snapshot_id, to_snapshot_id, evidence_json, queue_published_at)
             SELECT id, $1, code, status, candidates, etag, from_id, to_id, evidence, $2
             FROM UNNEST($3::uuid[], $4::text[], $5::text[], $6::text[], $7::text[], $8::text[], $9::text[],
                         $10::text[])
                  AS t(id, code, status, candidates, etag, from_id, to_id, evidence)",
        )
        .bind(&handoff.unit)
        .bind(handoff.published_at_utc)
        .bind(items.iter().map(|i| i.item_id).collect::<Vec<_>>())
        .bind(items.iter().map(|i| i.subject_code.clone()).collect::<Vec<_>>())
        .bind(items.iter().map(|i| i.status.to_string()).collect::<Vec<_>>())
        .bind(items.iter().map(|i| i.candidates_json.clone()).collect::<Vec<_>>())
        .bind(items.iter().map(|i| i.evidence_etag.clone()).collect::<Vec<_>>())
        .bind(items.iter().map(|i| i.from_snapshot_id.clone()).collect::<Vec<_>>())
        .bind(items.iter().map(|i| i.to_snapshot_id.clone()).collect::<Vec<_>>())
        .bind(items.iter().map(|i| i.evidence_json.clone()).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(LoadVerdict {
            previous: previous.len(),
            loaded: items.len(),
            added: items.len() - kept,
            removed: previous.len() - kept,
        })
    }

    /// The sources whose `place_reference` lists hold an item, each with the snapshot every item of its
    /// list was read at; `None` where they were not read at one.
    ///
    /// # Errors
    /// Returns a persistence failure.
    pub async fn sources_read(&self) -> Result<BTreeMap<String, Option<String>>, StewardshipError> {
        let read: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT split_part(subject_code, '|', 1),
                    CASE WHEN count(*) = count(to_snapshot_id)
                          AND min(to_snapshot_id) = max(to_snapshot_id) THEN min(to_snapshot_id) END
             FROM lineage.review_item WHERE unit = $1 GROUP BY 1",
        )
        .bind(ItemKind::PlaceReference.wire())
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(read.into_iter().collect())
    }
}

/// What a load changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoadVerdict {
    /// Items before the load.
    pub previous: usize,
    /// Items after it.
    pub loaded: usize,
    /// Items that were not there before.
    pub added: usize,
    /// Items that left the queue.
    pub removed: usize,
}
