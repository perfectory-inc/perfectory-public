//! `PostgreSQL` store for review items, claims, decisions and approvals.
//!
//! Every write runs in one transaction that locks the review item first, then reruns the domain
//! rules against the rows stored at that instant. The tables enforce what must hold even if a
//! future caller skips this crate: decisions, approvals and folds are append-only, and the approver
//! of a decision cannot be its decider (`20260930120000_lineage_stewardship.sql`).

use std::collections::{BTreeMap, HashSet};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use foundation_shared_kernel::{ReviewDecisionId, ReviewItemId};
use sqlx::{postgres::PgRow, PgPool, Postgres, Row, Transaction};
use stewardship_application::{
    DecideCommand, DecideOutcome, DecisionRecord, LineageStewardshipStore, ReviewItemFilter,
    ReviewItemView,
};
use stewardship_domain::fold::{
    FoldableDecision, LegalDongDecision, LegalDongDecisionExport,
    LEGAL_DONG_DECISIONS_SCHEMA_VERSION,
};
use stewardship_domain::handoff::ReviewHandoff;
use stewardship_domain::{
    check_approval, check_decision, check_idempotency_key, claim_expiry, status_from_wire, Claim,
    ItemKind, Outcome, ReviewItem, StewardshipError,
};
use uuid::Uuid;

/// The `PostgreSQL` implementation of [`LineageStewardshipStore`].
#[derive(Clone)]
pub struct PgLineageStewardshipStore {
    pool: PgPool,
}

impl PgLineageStewardshipStore {
    /// Creates a store over the Foundation database pool.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Every standing decision that writes lineage: lineage-writing, standing (not
    /// superseded), in effect (no second person needed, or approved), and on an item whose
    /// snapshots are known. Oldest first, so a correction folds after what it corrects.
    ///
    /// A fold record is not read: a table rebuilt from Bronze lost every row an earlier fold put in
    /// it, so the decisions come back from here and the append leaves out those the table holds
    /// (coordinator 2026-12-08, W121g).
    ///
    /// # Errors
    /// Returns a persistence failure.
    pub async fn foldable_decisions(&self) -> Result<Vec<FoldableDecision>, StewardshipError> {
        let rows = sqlx::query(
            "SELECT d.decision_id, d.subject_code, d.outcome, d.predecessor_code, d.reason_code,
                    d.decided_by, d.decided_at, d.evidence_etag, d.idempotency_key,
                    i.candidates_json, i.from_snapshot_id, i.to_snapshot_id
             FROM catalog.lineage_steward_decision d
             JOIN catalog.lineage_review_item i USING (item_id)
             LEFT JOIN catalog.lineage_steward_approval a USING (decision_id)
             WHERE d.unit = 'parcel' AND d.outcome IN ('link', 'not_a_link')
               AND (NOT d.requires_approval OR a.verdict = 'approved')
               AND NOT EXISTS (SELECT 1 FROM catalog.lineage_steward_decision s
                               WHERE s.supersedes_decision_id = d.decision_id)
               AND i.from_snapshot_id IS NOT NULL AND i.to_snapshot_id IS NOT NULL
               -- A decision on evidence that has since changed has lapsed.
               AND d.evidence_etag = i.evidence_etag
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
                    candidates_json: row.try_get("candidates_json").map_err(map_sqlx)?,
                    from_snapshot_id: row.try_get("from_snapshot_id").map_err(map_sqlx)?,
                    to_snapshot_id: row.try_get("to_snapshot_id").map_err(map_sqlx)?,
                })
            })
            .collect()
    }

    /// The 법정동 pairs a steward approved: approvals (`link`) that stand — not
    /// superseded, the latest lineage-writing decision of their item, on the item's current evidence.
    /// A decision whose item left the list (the change was paired since) or whose evidence changed has
    /// lapsed and is not exported. Oldest first.
    ///
    /// A fold record is not read: the change table rebuilt from Bronze lost the steward rows earlier
    /// runs appended, and the pairing leaves out every `change_key` the table holds, so exporting
    /// them again is idempotent (coordinator 2026-12-08, W121g: 4 such rows of 인천).
    ///
    /// # Errors
    /// Returns a persistence failure.
    pub async fn legal_dong_decisions(&self) -> Result<LegalDongDecisionExport, StewardshipError> {
        let review_items: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM catalog.lineage_review_item WHERE unit = 'legal_dong'",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let rows = sqlx::query(
            "SELECT d.decision_id, d.subject_code, d.predecessor_code, d.decided_by, d.decided_at,
                    d.reason_code, d.note
             FROM catalog.lineage_steward_decision d
             JOIN catalog.lineage_review_item i USING (item_id)
             LEFT JOIN catalog.lineage_steward_approval a USING (decision_id)
             WHERE d.unit = 'legal_dong' AND d.outcome = 'link'
               AND (NOT d.requires_approval OR a.verdict = 'approved')
               AND d.evidence_etag = i.evidence_etag
               AND NOT EXISTS (SELECT 1 FROM catalog.lineage_steward_decision s
                               WHERE s.supersedes_decision_id = d.decision_id)
               AND NOT EXISTS (SELECT 1 FROM catalog.lineage_steward_decision l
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
                    decided_by: row.try_get("decided_by").map_err(map_sqlx)?,
                    decided_at: row.try_get("decided_at").map_err(map_sqlx)?,
                    reason_code: reason.as_deref().map(parse_reason).transpose()?,
                    note: row.try_get("note").map_err(map_sqlx)?,
                })
            })
            .collect::<Result<Vec<_>, StewardshipError>>()?;
        Ok(LegalDongDecisionExport {
            schema_version: LEGAL_DONG_DECISIONS_SCHEMA_VERSION.to_owned(),
            review_items: usize::try_from(review_items).unwrap_or_default(),
            decision_count: decisions.len(),
            decisions,
        })
    }

    /// Records that the lakehouse holds these decisions (after the fold job appended them).
    /// Recording one twice changes nothing.
    ///
    /// # Errors
    /// Returns [`StewardshipError::InvalidInput`] for a blank run id, or a persistence failure.
    pub async fn record_folds(
        &self,
        decision_ids: &[Uuid],
        derivation_run_id: &str,
    ) -> Result<u64, StewardshipError> {
        if derivation_run_id.trim().is_empty() {
            return Err(StewardshipError::InvalidInput(
                "derivation_run_id is blank".to_owned(),
            ));
        }
        let inserted = sqlx::query(
            "INSERT INTO catalog.lineage_steward_fold (decision_id, derivation_run_id)
             SELECT id, $2 FROM UNNEST($1::uuid[]) AS t(id)
             ON CONFLICT (decision_id) DO NOTHING",
        )
        .bind(decision_ids)
        .bind(derivation_run_id)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(inserted.rows_affected())
    }

    /// Replaces a list's review items with the whole list a run handed off.
    ///
    /// One transaction: the list's items are deleted and the handoff's inserted, so a reader sees
    /// the old list or the new one, never half of each. A `place_reference` list is one source's:
    /// every other source's items stay. Claims on items that left the queue go
    /// with them; decisions stay (they are history, keyed by item id, not by queue membership).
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
        let loaded = sqlx::query(&format!(
            "SELECT max(queue_published_at) AS published, array_agg(item_id) AS ids
             FROM catalog.lineage_review_item WHERE {OF_THE_LIST}"
        ))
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
        let previous: Vec<ReviewItemId> = loaded
            .try_get::<Option<Vec<ReviewItemId>>, _>("ids")
            .map_err(map_sqlx)?
            .unwrap_or_default();
        let incoming: HashSet<ReviewItemId> = handoff
            .items
            .iter()
            .map(|item| ReviewItemId::new(item.item_id))
            .collect();
        let removed: Vec<ReviewItemId> = previous
            .iter()
            .filter(|id| !incoming.contains(id))
            .copied()
            .collect();

        sqlx::query("DELETE FROM catalog.lineage_review_claim WHERE item_id = ANY($1)")
            .bind(&removed)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        sqlx::query(&format!(
            "DELETE FROM catalog.lineage_review_item WHERE {OF_THE_LIST}"
        ))
        .bind(&handoff.unit)
        .bind(&handoff.source)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let items = &handoff.items;
        sqlx::query(
            "INSERT INTO catalog.lineage_review_item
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
        let kept = previous.len() - removed.len();
        Ok(LoadVerdict {
            previous: previous.len(),
            loaded: items.len(),
            added: items.len() - kept,
            removed: removed.len(),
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
             FROM catalog.lineage_review_item WHERE unit = $1 GROUP BY 1",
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

#[allow(clippy::needless_pass_by_value)]
fn map_sqlx(error: sqlx::Error) -> StewardshipError {
    StewardshipError::Persistence(error.to_string())
}

const DECISION_COLUMNS: &str = "d.decision_id, d.item_id, d.subject_code, d.outcome, \
     d.predecessor_code, d.reason_code, d.note, d.decided_by, d.decided_at, d.requires_approval, \
     d.supersedes_decision_id, a.verdict";

/// The items of one list: a unit's (`$1`), or of `place_reference` one source's (`$2`).
const OF_THE_LIST: &str =
    "unit = $1 AND ($2::text IS NULL OR split_part(subject_code, '|', 1) = $2)";

const ITEM_COLUMNS: &str =
    "i.item_id, i.unit, i.subject_code, i.status, i.candidates_json, i.evidence_json";

fn parse_outcome(value: &str) -> Result<Outcome, StewardshipError> {
    match value {
        "link" => Ok(Outcome::Link),
        "not_a_link" => Ok(Outcome::NotALink),
        "unsure" => Ok(Outcome::Unsure),
        "escalate" => Ok(Outcome::Escalate),
        other => Err(StewardshipError::InvalidItem(format!(
            "unknown outcome {other}"
        ))),
    }
}

fn parse_reason(value: &str) -> Result<stewardship_domain::ReasonCode, StewardshipError> {
    use stewardship_domain::ReasonCode;
    match value {
        "building_register" => Ok(ReasonCode::BuildingRegister),
        "ownership_record" => Ok(ReasonCode::OwnershipRecord),
        "site_survey" => Ok(ReasonCode::SiteSurvey),
        "official_document" => Ok(ReasonCode::OfficialDocument),
        "cadastral_map" => Ok(ReasonCode::CadastralMap),
        "other" => Ok(ReasonCode::Other),
        other => Err(StewardshipError::InvalidItem(format!(
            "unknown reason {other}"
        ))),
    }
}

const fn outcome_wire(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Link => "link",
        Outcome::NotALink => "not_a_link",
        Outcome::Unsure => "unsure",
        Outcome::Escalate => "escalate",
    }
}

/// The statuses a list leaves out: those the data decides, when only actionable items are asked for.
fn hidden_statuses(actionable_only: bool) -> Vec<String> {
    stewardship_domain::STATUSES
        .into_iter()
        .filter(|status| actionable_only && status.data_decides())
        .map(|status| status.to_string())
        .collect()
}

fn row_to_item(row: &PgRow) -> Result<ReviewItem, StewardshipError> {
    Ok(ReviewItem {
        item_id: row.try_get("item_id").map_err(map_sqlx)?,
        kind: ItemKind::from_wire(&row.try_get::<String, _>("unit").map_err(map_sqlx)?)?,
        subject_code: row.try_get("subject_code").map_err(map_sqlx)?,
        status: status_from_wire(&row.try_get::<String, _>("status").map_err(map_sqlx)?)?,
        candidates_json: row.try_get("candidates_json").map_err(map_sqlx)?,
        evidence_json: row.try_get("evidence_json").map_err(map_sqlx)?,
    })
}

fn row_to_decision(row: &PgRow) -> Result<DecisionRecord, StewardshipError> {
    Ok(DecisionRecord {
        decision_id: row.try_get("decision_id").map_err(map_sqlx)?,
        item_id: row.try_get("item_id").map_err(map_sqlx)?,
        subject_code: row.try_get("subject_code").map_err(map_sqlx)?,
        outcome: parse_outcome(&row.try_get::<String, _>("outcome").map_err(map_sqlx)?)?,
        candidate_code: row.try_get("predecessor_code").map_err(map_sqlx)?,
        reason_code: row
            .try_get::<Option<String>, _>("reason_code")
            .map_err(map_sqlx)?
            .as_deref()
            .map(parse_reason)
            .transpose()?,
        note: row.try_get("note").map_err(map_sqlx)?,
        decided_by: row.try_get("decided_by").map_err(map_sqlx)?,
        decided_at: row.try_get("decided_at").map_err(map_sqlx)?,
        requires_approval: row.try_get("requires_approval").map_err(map_sqlx)?,
        approval: row.try_get("verdict").map_err(map_sqlx)?,
        supersedes_decision_id: row.try_get("supersedes_decision_id").map_err(map_sqlx)?,
    })
}

async fn live_claim<'e, E>(
    executor: E,
    item_id: ReviewItemId,
    now: DateTime<Utc>,
) -> Result<Option<Claim>, StewardshipError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let row = sqlx::query(
        "SELECT claimed_by, expires_at FROM catalog.lineage_review_claim
         WHERE item_id = $1 AND expires_at > $2",
    )
    .bind(item_id)
    .bind(now)
    .fetch_optional(executor)
    .await
    .map_err(map_sqlx)?;
    row.map(|row| {
        Ok(Claim {
            claimed_by: row.try_get("claimed_by").map_err(map_sqlx)?,
            expires_at: row.try_get("expires_at").map_err(map_sqlx)?,
        })
    })
    .transpose()
}

async fn decisions_of<'e, E>(
    executor: E,
    item_ids: &[ReviewItemId],
) -> Result<Vec<DecisionRecord>, StewardshipError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let rows = sqlx::query(&format!(
        "SELECT {DECISION_COLUMNS}
         FROM catalog.lineage_steward_decision d
         LEFT JOIN catalog.lineage_steward_approval a USING (decision_id)
         WHERE d.item_id = ANY($1)
         ORDER BY d.decided_at DESC, d.decision_id DESC"
    ))
    .bind(item_ids)
    .fetch_all(executor)
    .await
    .map_err(map_sqlx)?;
    rows.iter().map(row_to_decision).collect()
}

async fn decision_by_id(
    tx: &mut Transaction<'_, Postgres>,
    decision_id: ReviewDecisionId,
) -> Result<Option<DecisionRecord>, StewardshipError> {
    let row = sqlx::query(&format!(
        "SELECT {DECISION_COLUMNS}
         FROM catalog.lineage_steward_decision d
         LEFT JOIN catalog.lineage_steward_approval a USING (decision_id)
         WHERE d.decision_id = $1"
    ))
    .bind(decision_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_sqlx)?;
    row.as_ref().map(row_to_decision).transpose()
}

/// The decision a key already produced, if the same steward used it before.
async fn replay(
    tx: &mut Transaction<'_, Postgres>,
    decider: &str,
    key: &str,
    request_sha256: &str,
) -> Result<Option<DecisionRecord>, StewardshipError> {
    let row = sqlx::query(
        "SELECT decision_id, request_sha256 FROM catalog.lineage_steward_decision
         WHERE decided_by = $1 AND idempotency_key = $2",
    )
    .bind(decider)
    .bind(key)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_sqlx)?;
    let Some(row) = row else { return Ok(None) };
    let stored: String = row.try_get("request_sha256").map_err(map_sqlx)?;
    if stored != request_sha256 {
        return Err(StewardshipError::IdempotencyConflict);
    }
    decision_by_id(tx, row.try_get("decision_id").map_err(map_sqlx)?).await
}

#[async_trait]
impl LineageStewardshipStore for PgLineageStewardshipStore {
    async fn list_items(
        &self,
        filter: ReviewItemFilter,
        now: DateTime<Utc>,
    ) -> Result<Vec<ReviewItemView>, StewardshipError> {
        // An item is decided when a lineage-writing decision on its current evidence stands:
        // not superseded, and not refused by a second person.
        let rows = sqlx::query(&format!(
            "SELECT {ITEM_COLUMNS}
             FROM catalog.lineage_review_item i
             WHERE ($1::text IS NULL OR i.status = $1)
               AND ($6::text IS NULL OR i.unit = $6)
               AND ($2::text IS NULL OR starts_with(i.subject_code, $2))
               AND ($3::text IS NULL OR i.subject_code > $3)
               AND i.status <> ALL($7::text[])
               AND (NOT $4 OR NOT EXISTS (
                    SELECT 1 FROM catalog.lineage_steward_decision d
                    LEFT JOIN catalog.lineage_steward_approval a USING (decision_id)
                    WHERE d.item_id = i.item_id
                      AND d.evidence_etag = i.evidence_etag
                      AND d.outcome IN ('link', 'not_a_link')
                      AND a.verdict IS DISTINCT FROM 'rejected'
                      AND NOT EXISTS (
                          SELECT 1 FROM catalog.lineage_steward_decision s
                          WHERE s.supersedes_decision_id = d.decision_id)))
             ORDER BY i.subject_code
             LIMIT $5"
        ))
        .bind(filter.status.map(|status| status.to_string()))
        .bind(filter.code_prefix)
        .bind(filter.after_subject_code)
        .bind(filter.undecided_only)
        .bind(i64::from(filter.limit))
        .bind(filter.kind.map(ItemKind::wire))
        .bind(hidden_statuses(filter.actionable_only))
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let items = rows
            .iter()
            .map(row_to_item)
            .collect::<Result<Vec<_>, _>>()?;
        let ids = items.iter().map(|item| item.item_id).collect::<Vec<_>>();
        let decisions = decisions_of(&self.pool, &ids).await?;
        let claims = sqlx::query(
            "SELECT item_id, claimed_by, expires_at FROM catalog.lineage_review_claim
             WHERE item_id = ANY($1) AND expires_at > $2",
        )
        .bind(&ids)
        .bind(now)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let mut views = Vec::with_capacity(items.len());
        for item in items {
            let mut claim = None;
            for row in &claims {
                if row
                    .try_get::<ReviewItemId, _>("item_id")
                    .map_err(map_sqlx)?
                    == item.item_id
                {
                    claim = Some(Claim {
                        claimed_by: row.try_get("claimed_by").map_err(map_sqlx)?,
                        expires_at: row.try_get("expires_at").map_err(map_sqlx)?,
                    });
                }
            }
            let own = decisions
                .iter()
                .filter(|d| d.item_id == item.item_id)
                .cloned()
                .collect();
            views.push(ReviewItemView {
                item,
                claim,
                decisions: own,
            });
        }
        Ok(views)
    }

    async fn get_item(
        &self,
        item_id: ReviewItemId,
        now: DateTime<Utc>,
    ) -> Result<ReviewItemView, StewardshipError> {
        let row = sqlx::query(&format!(
            "SELECT {ITEM_COLUMNS} FROM catalog.lineage_review_item i WHERE i.item_id = $1"
        ))
        .bind(item_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or(StewardshipError::ItemNotFound)?;
        Ok(ReviewItemView {
            item: row_to_item(&row)?,
            claim: live_claim(&self.pool, item_id, now).await?,
            decisions: decisions_of(&self.pool, &[item_id]).await?,
        })
    }

    async fn claim(
        &self,
        item_id: ReviewItemId,
        steward: &str,
        now: DateTime<Utc>,
    ) -> Result<Claim, StewardshipError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        lock_item(&mut tx, item_id).await?;
        if let Some(held) = live_claim(&mut *tx, item_id, now).await? {
            if held.claimed_by != steward {
                return Err(StewardshipError::ClaimedByAnother {
                    until: held.expires_at,
                });
            }
        }
        let claim = Claim {
            claimed_by: steward.to_owned(),
            expires_at: claim_expiry(now),
        };
        sqlx::query(
            "INSERT INTO catalog.lineage_review_claim (item_id, claimed_by, claimed_at, expires_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (item_id) DO UPDATE
             SET claimed_by = EXCLUDED.claimed_by, claimed_at = EXCLUDED.claimed_at,
                 expires_at = EXCLUDED.expires_at",
        )
        .bind(item_id)
        .bind(steward)
        .bind(now)
        .bind(claim.expires_at)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(claim)
    }

    async fn release(&self, item_id: ReviewItemId, steward: &str) -> Result<(), StewardshipError> {
        sqlx::query(
            "DELETE FROM catalog.lineage_review_claim WHERE item_id = $1 AND claimed_by = $2",
        )
        .bind(item_id)
        .bind(steward)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn decide(&self, command: DecideCommand) -> Result<DecideOutcome, StewardshipError> {
        let request_sha256 = command.draft.request_sha256()?;
        if !command.dry_run {
            check_idempotency_key(&command.idempotency_key)?;
        }
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        if !command.dry_run {
            if let Some(previous) = replay(
                &mut tx,
                &command.decider,
                &command.idempotency_key,
                &request_sha256,
            )
            .await?
            {
                return Ok(DecideOutcome::Replayed(previous));
            }
        }
        let item = lock_item(&mut tx, command.item_id).await?;
        let claim = live_claim(&mut *tx, command.item_id, command.now).await?;
        let requires_approval = check_decision(
            &item,
            &command.draft,
            &command.decider,
            claim.as_ref(),
            command.now,
        )?;

        check_references(&mut tx, &command, &item).await?;
        if command.dry_run {
            tx.rollback().await.map_err(map_sqlx)?;
            return Ok(DecideOutcome::WouldRecord { requires_approval });
        }

        let decision_id = ReviewDecisionId::now_v7();
        let draft = &command.draft;
        let inserted = sqlx::query(
            "INSERT INTO catalog.lineage_steward_decision
             (decision_id, item_id, unit, subject_code, outcome, predecessor_code, reason_code, note,
              evidence_etag, idempotency_key, request_sha256, decided_by, decided_at,
              supersedes_decision_id, requires_approval)
             SELECT $1, i.item_id, i.unit, i.subject_code, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12
             FROM catalog.lineage_review_item i WHERE i.item_id = $13",
        )
        .bind(decision_id)
        .bind(outcome_wire(draft.outcome))
        .bind(draft.candidate_code.as_deref())
        .bind(draft.reason_code.map(reason_wire))
        .bind(draft.note.trim())
        .bind(&draft.evidence_etag)
        .bind(&command.idempotency_key)
        .bind(&request_sha256)
        .bind(&command.decider)
        .bind(command.now)
        .bind(draft.supersedes_decision_id)
        .bind(requires_approval)
        .bind(command.item_id)
        .execute(&mut *tx)
        .await;
        if let Err(error) = inserted {
            // A concurrent request with the same key won the unique index; answer with its result.
            if error
                .as_database_error()
                .is_some_and(sqlx::error::DatabaseError::is_unique_violation)
            {
                drop(tx);
                let mut retry = self.pool.begin().await.map_err(map_sqlx)?;
                return replay(
                    &mut retry,
                    &command.decider,
                    &command.idempotency_key,
                    &request_sha256,
                )
                .await?
                .map(DecideOutcome::Replayed)
                .ok_or_else(|| map_sqlx(error));
            }
            return Err(map_sqlx(error));
        }
        sqlx::query(
            "DELETE FROM catalog.lineage_review_claim WHERE item_id = $1 AND claimed_by = $2",
        )
        .bind(command.item_id)
        .bind(&command.decider)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let record = decision_by_id(&mut tx, decision_id).await?.ok_or_else(|| {
            StewardshipError::Persistence("inserted decision is not readable".to_owned())
        })?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(DecideOutcome::Recorded(record))
    }

    async fn approve(
        &self,
        decision_id: ReviewDecisionId,
        approver: &str,
        accept: bool,
        note: String,
    ) -> Result<DecisionRecord, StewardshipError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        sqlx::query(
            "SELECT 1 FROM catalog.lineage_steward_decision WHERE decision_id = $1 FOR UPDATE",
        )
        .bind(decision_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| StewardshipError::InvalidState("decision not found".to_owned()))?;
        let decision = decision_by_id(&mut tx, decision_id)
            .await?
            .ok_or_else(|| StewardshipError::InvalidState("decision not found".to_owned()))?;
        check_approval(&decision.decided_by, decision.requires_approval, approver)?;
        if decision.approval.is_some() {
            return Err(StewardshipError::InvalidState(
                "decision already has a verdict".to_owned(),
            ));
        }
        if note.chars().count() > stewardship_domain::NOTE_MAX_CHARS {
            return Err(StewardshipError::InvalidInput(
                "note is too long".to_owned(),
            ));
        }
        sqlx::query(
            "INSERT INTO catalog.lineage_steward_approval (approval_id, decision_id, verdict, note, approved_by)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(decision_id)
        .bind(if accept { "approved" } else { "rejected" })
        .bind(note.trim())
        .bind(approver)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let record = decision_by_id(&mut tx, decision_id).await?.ok_or_else(|| {
            StewardshipError::Persistence("approved decision is not readable".to_owned())
        })?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(record)
    }
}

/// The rules that need other stored decisions: a superseded decision belongs to this item, and
/// one older parcel is not already the same land as another newer one. Several
/// abolished 법정동 codes may go into one new code (a merger), so that rule is the parcels' only.
async fn check_references(
    tx: &mut Transaction<'_, Postgres>,
    command: &DecideCommand,
    item: &ReviewItem,
) -> Result<(), StewardshipError> {
    let subject_code = item.subject_code.as_str();
    if let Some(superseded) = command.draft.supersedes_decision_id {
        let target = decision_by_id(tx, superseded).await?;
        if target.is_none_or(|d| d.item_id != command.item_id) {
            return Err(StewardshipError::InvalidInput(
                "supersedes_decision_id names no decision of this item".to_owned(),
            ));
        }
    }
    if let (ItemKind::Parcel, Outcome::Link, Some(predecessor)) = (
        item.kind,
        command.draft.outcome,
        command.draft.candidate_code.as_deref(),
    ) {
        // One older parcel cannot be the same land as two newer ones.
        let taken = sqlx::query(
            "SELECT d.subject_code FROM catalog.lineage_steward_decision d
             LEFT JOIN catalog.lineage_steward_approval a USING (decision_id)
             WHERE d.unit = 'parcel' AND d.outcome = 'link' AND d.predecessor_code = $1
               AND d.subject_code <> $2
               AND a.verdict IS DISTINCT FROM 'rejected'
               AND NOT EXISTS (SELECT 1 FROM catalog.lineage_steward_decision s
                               WHERE s.supersedes_decision_id = d.decision_id)
             LIMIT 1",
        )
        .bind(predecessor)
        .bind(subject_code)
        .fetch_optional(&mut **tx)
        .await
        .map_err(map_sqlx)?;
        if let Some(row) = taken {
            return Err(StewardshipError::PredecessorTaken {
                predecessor: predecessor.to_owned(),
                other: row.try_get("subject_code").map_err(map_sqlx)?,
            });
        }
    }
    Ok(())
}

async fn lock_item(
    tx: &mut Transaction<'_, Postgres>,
    item_id: ReviewItemId,
) -> Result<ReviewItem, StewardshipError> {
    let row = sqlx::query(&format!(
        "SELECT {ITEM_COLUMNS} FROM catalog.lineage_review_item i WHERE i.item_id = $1 FOR UPDATE"
    ))
    .bind(item_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_sqlx)?
    .ok_or(StewardshipError::ItemNotFound)?;
    row_to_item(&row)
}

const fn reason_wire(reason: stewardship_domain::ReasonCode) -> &'static str {
    use stewardship_domain::ReasonCode;
    match reason {
        ReasonCode::BuildingRegister => "building_register",
        ReasonCode::OwnershipRecord => "ownership_record",
        ReasonCode::SiteSurvey => "site_survey",
        ReasonCode::OfficialDocument => "official_document",
        ReasonCode::CadastralMap => "cadastral_map",
        ReasonCode::Other => "other",
    }
}
