//! `PostgreSQL` store for review items, claims, decisions and approvals.
//!
//! Every write runs in one transaction that takes the item's lock first, then reruns the domain rules against the rows
//! stored at that instant. A decision's row is checked by the table, then its line goes to Bronze, and only then is the
//! transaction kept; where that was cut short, whoever decides next reads Bronze first. The tables enforce what must hold
//! even if a future caller skips this crate: decisions and approvals are append-only, and the approver of a decision
//! cannot be its decider.

mod lanes;

use std::{collections::HashSet, sync::Arc};

use async_trait::async_trait;
use chrono::{DateTime, SubsecRound as _, Utc};
use collect::decided;
use foundation_outbox::ObjectStorageService;
use sqlx::{postgres::PgRow, PgPool, Postgres, Row, Transaction};
use stewardship_application::{
    DecideCommand, DecideOutcome, DecisionRecord, LineageStewardshipStore, ReviewItemFilter,
    ReviewItemView,
};
use stewardship_domain::{
    check_approval, check_decision, check_idempotency_key, claim_expiry, status_from_wire, Claim,
    ItemKind, Outcome, ReviewItem, StewardshipError,
};
use tokio::sync::Mutex;
use uuid::Uuid;

pub use lanes::{LoadVerdict, PgLineageReviewLists};

/// The `PostgreSQL` implementation of [`LineageStewardshipStore`]: a decision or an approval stands once Bronze has it, and
/// its row is how the service finds it again.
#[derive(Clone)]
pub struct PgLineageStewardshipStore {
    pool: PgPool,
    originals: Option<Arc<dyn ObjectStorageService>>,
    doubt: Arc<Mutex<Doubt>>,
}

/// Where Bronze may have a line the table lacks: a second verdict beside one that is there already would be undone when
/// the table is made again.
struct Doubt {
    /// Nothing was read from Bronze since the service started.
    unread: bool,
    /// What is being written, by the number it is locked by: left here when the write was cut short, and then whoever holds
    /// the lock next reads Bronze first.
    of: HashSet<Uuid>,
}

/// What staff decide here: its source in Bronze, its table, its number there and when it was made.
struct Made {
    dataset: &'static str,
    table: &'static str,
    id: &'static str,
    at: &'static str,
}

const DECISION: Made = Made {
    dataset: "lineage_decision",
    table: "staff.lineage_steward_decision",
    id: "decision_id",
    at: "decided_at",
};
const APPROVAL: Made = Made {
    dataset: "lineage_approval",
    table: "staff.lineage_steward_approval",
    id: "approval_id",
    at: "approved_at",
};

impl PgLineageStewardshipStore {
    /// The review in `pool`, signed in as staff's service, and where what they decide is kept: without it nothing is
    /// decided.
    #[must_use]
    pub fn new(pool: PgPool, originals: Option<Arc<dyn ObjectStorageService>>) -> Self {
        Self {
            pool,
            originals,
            doubt: Arc::new(Mutex::new(Doubt {
                unread: true,
                of: HashSet::new(),
            })),
        }
    }

    /// Gives each side what only the other has: rows from Bronze after the database was lost or an answer was cut short
    /// between the two, and Bronze the rows made before it was written first. Of two lines with one number the earlier
    /// stands. Returns how many rows and how many files were added.
    ///
    /// # Errors
    /// Bronze or the database refuses, or a line is no row.
    pub async fn reconcile(&self) -> Result<(u64, usize), StewardshipError> {
        let (mut rows, mut files) = (0, 0);
        for made in [DECISION, APPROVAL] {
            let Made {
                dataset,
                table,
                id,
                at,
            } = made;
            let lines = decided::read(self.originals()?, dataset)
                .await
                .map_err(|error| lost(&error))?;
            // One statement: a decision may name another of them that it replaces.
            rows += sqlx::query(&format!(
                "INSERT INTO {table}
                 SELECT (jsonb_populate_record(NULL::{table}, line)).*
                 FROM (SELECT DISTINCT ON (line->>'{id}') line
                       FROM UNNEST($1::text[]) AS file(text), LATERAL (SELECT file.text::jsonb) AS read(line)
                       ORDER BY line->>'{id}', (line->>'{at}')::timestamptz) AS first
                 ORDER BY (line->>'{at}')::timestamptz
                 ON CONFLICT DO NOTHING"
            ))
            .bind(&lines)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?
            .rows_affected();
            let unwritten: Vec<(String, DateTime<Utc>)> = sqlx::query_as(&format!(
                "SELECT to_jsonb(t)::text, t.{at} FROM {table} t
                 WHERE NOT EXISTS (SELECT 1 FROM UNNEST($1::text[]) AS file(text)
                                   WHERE (file.text::jsonb)->>'{id}' = t.{id}::text)"
            ))
            .bind(&lines)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
            files += unwritten.len();
            for (line, when) in unwritten {
                self.keep(dataset, &line, when).await?;
            }
        }
        self.doubt.lock().await.unread = false;
        Ok((rows, files))
    }

    fn originals(&self) -> Result<&dyn ObjectStorageService, StewardshipError> {
        self.originals.as_deref().ok_or_else(|| {
            StewardshipError::Persistence(
                "this service was given no place to keep a decision".to_owned(),
            )
        })
    }

    /// A transaction that holds the lock of `of`, and sees what Bronze has of it.
    async fn locked(&self, of: Uuid) -> Result<Transaction<'static, Postgres>, StewardshipError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        lock(&mut tx, of).await?;
        let doubted = {
            let doubt = self.doubt.lock().await;
            doubt.unread || doubt.of.contains(&of)
        };
        if doubted {
            self.reconcile().await?;
            self.doubt.lock().await.of.remove(&of);
        }
        Ok(tx)
    }

    /// Writes `line` to Bronze and then keeps its row, both under the lock of `of` that `tx` holds.
    async fn keep_both(
        &self,
        tx: Transaction<'_, Postgres>,
        of: Uuid,
        dataset: &str,
        line: &str,
        at: DateTime<Utc>,
    ) -> Result<(), StewardshipError> {
        self.doubt.lock().await.of.insert(of);
        self.keep(dataset, line, at).await?;
        tx.commit().await.map_err(map_sqlx)?;
        self.doubt.lock().await.of.remove(&of);
        Ok(())
    }

    async fn keep(
        &self,
        dataset: &str,
        line: &str,
        at: DateTime<Utc>,
    ) -> Result<(), StewardshipError> {
        decided::write(None, self.originals()?, dataset, line, at)
            .await
            .map_err(|error| lost(&error))
    }
}

/// A number made of what names it, so an answer sent again is the same one.
fn number(named: &str) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_URL, named.as_bytes())
}

fn lost(error: &anyhow::Error) -> StewardshipError {
    StewardshipError::Persistence(format!("{error:#}"))
}

#[allow(clippy::needless_pass_by_value)]
fn map_sqlx(error: sqlx::Error) -> StewardshipError {
    StewardshipError::Persistence(error.to_string())
}

const DECISION_COLUMNS: &str = "d.decision_id, d.item_id, d.subject_code, d.outcome, \
     d.predecessor_code, d.reason_code, d.note, d.decided_by, d.decided_at, d.requires_approval, \
     d.supersedes_decision_id, a.verdict";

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
    item_id: Uuid,
    now: DateTime<Utc>,
) -> Result<Option<Claim>, StewardshipError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let row = sqlx::query(
        "SELECT claimed_by, expires_at FROM staff.lineage_review_claim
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
    item_ids: &[Uuid],
) -> Result<Vec<DecisionRecord>, StewardshipError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let rows = sqlx::query(&format!(
        "SELECT {DECISION_COLUMNS}
         FROM staff.lineage_steward_decision d
         LEFT JOIN staff.lineage_steward_approval a USING (decision_id)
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
    decision_id: Uuid,
) -> Result<Option<DecisionRecord>, StewardshipError> {
    let row = sqlx::query(&format!(
        "SELECT {DECISION_COLUMNS}
         FROM staff.lineage_steward_decision d
         LEFT JOIN staff.lineage_steward_approval a USING (decision_id)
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
        "SELECT decision_id, request_sha256 FROM staff.lineage_steward_decision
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
             FROM lineage.review_item i
             WHERE ($1::text IS NULL OR i.status = $1)
               AND ($6::text IS NULL OR i.unit = $6)
               AND ($2::text IS NULL OR starts_with(i.subject_code, $2))
               AND ($3::text IS NULL OR i.subject_code > $3)
               AND i.status <> ALL($7::text[])
               AND (NOT $4 OR NOT EXISTS (
                    SELECT 1 FROM staff.lineage_steward_decision d
                    LEFT JOIN staff.lineage_steward_approval a USING (decision_id)
                    WHERE d.item_id = i.item_id
                      AND d.evidence_etag = i.evidence_etag
                      AND d.outcome IN ('link', 'not_a_link')
                      AND a.verdict IS DISTINCT FROM 'rejected'
                      AND NOT EXISTS (
                          SELECT 1 FROM staff.lineage_steward_decision s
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
            "SELECT item_id, claimed_by, expires_at FROM staff.lineage_review_claim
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
                if row.try_get::<Uuid, _>("item_id").map_err(map_sqlx)? == item.item_id {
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
        item_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<ReviewItemView, StewardshipError> {
        let row = sqlx::query(&format!(
            "SELECT {ITEM_COLUMNS} FROM lineage.review_item i WHERE i.item_id = $1"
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
        item_id: Uuid,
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
        sqlx::query("DELETE FROM staff.lineage_review_claim WHERE expires_at <= $1")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        let claim = Claim {
            claimed_by: steward.to_owned(),
            expires_at: claim_expiry(now),
        };
        sqlx::query(
            "INSERT INTO staff.lineage_review_claim (item_id, claimed_by, claimed_at, expires_at)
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

    async fn release(&self, item_id: Uuid, steward: &str) -> Result<(), StewardshipError> {
        sqlx::query(
            "DELETE FROM staff.lineage_review_claim WHERE item_id = $1 AND claimed_by = $2",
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
        let mut tx = if command.dry_run {
            self.pool.begin().await.map_err(map_sqlx)?
        } else {
            self.locked(command.item_id).await?
        };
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

        let decision_id = number(&format!(
            "lineage-decision:{}:{}",
            command.decider, command.idempotency_key
        ));
        let draft = &command.draft;
        let candidates = item.candidates()?;
        let relation = candidates
            .iter()
            .find(|c| Some(c.predecessor_pnu.as_str()) == draft.candidate_code.as_deref())
            .map(|c| c.relation.as_str());
        let decided_at = command.now.trunc_subsecs(6);
        let inserted = sqlx::query_scalar::<_, String>(
            "INSERT INTO staff.lineage_steward_decision
             (decision_id, item_id, unit, subject_code, outcome, predecessor_code, reason_code, note,
              evidence_etag, idempotency_key, request_sha256, decided_by, decided_at,
              supersedes_decision_id, requires_approval, relation, from_snapshot_id, to_snapshot_id)
             SELECT $1, i.item_id, i.unit, i.subject_code, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12,
                    $13, i.from_snapshot_id, i.to_snapshot_id
             FROM lineage.review_item i WHERE i.item_id = $14
             RETURNING to_jsonb(lineage_steward_decision)::text",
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
        .bind(decided_at)
        .bind(draft.supersedes_decision_id)
        .bind(requires_approval)
        .bind(relation)
        .bind(command.item_id)
        .fetch_one(&mut *tx)
        .await;
        let line = match inserted {
            Ok(line) => line,
            Err(error) => {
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
        };
        sqlx::query(
            "DELETE FROM staff.lineage_review_claim WHERE item_id = $1 AND claimed_by = $2",
        )
        .bind(command.item_id)
        .bind(&command.decider)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let record = decision_by_id(&mut tx, decision_id).await?.ok_or_else(|| {
            StewardshipError::Persistence("inserted decision is not readable".to_owned())
        })?;
        self.keep_both(tx, command.item_id, DECISION.dataset, &line, decided_at)
            .await?;
        Ok(DecideOutcome::Recorded(record))
    }

    async fn approve(
        &self,
        decision_id: Uuid,
        approver: &str,
        accept: bool,
        note: String,
    ) -> Result<DecisionRecord, StewardshipError> {
        let mut tx = self.locked(decision_id).await?;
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
        let approved_at = Utc::now().trunc_subsecs(6);
        let line: String = sqlx::query_scalar(
            "INSERT INTO staff.lineage_steward_approval
             (approval_id, decision_id, verdict, note, approved_by, approved_at)
             VALUES ($1, $2, $3, $4, $5, $6)
             RETURNING to_jsonb(lineage_steward_approval)::text",
        )
        .bind(number(&format!("lineage-approval:{decision_id}")))
        .bind(decision_id)
        .bind(if accept { "approved" } else { "rejected" })
        .bind(note.trim())
        .bind(approver)
        .bind(approved_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let record = decision_by_id(&mut tx, decision_id).await?.ok_or_else(|| {
            StewardshipError::Persistence("approved decision is not readable".to_owned())
        })?;
        self.keep_both(tx, decision_id, APPROVAL.dataset, &line, approved_at)
            .await?;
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
            "SELECT d.subject_code FROM staff.lineage_steward_decision d
             LEFT JOIN staff.lineage_steward_approval a USING (decision_id)
             WHERE d.unit = 'parcel' AND d.outcome = 'link' AND d.predecessor_code = $1
               AND d.subject_code <> $2
               AND a.verdict IS DISTINCT FROM 'rejected'
               AND NOT EXISTS (SELECT 1 FROM staff.lineage_steward_decision s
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

/// Takes what `of` names for the rest of the transaction. A lock by number: staff's service may read an item and may only
/// add a decision, and a row's own lock asks for the right to change it.
async fn lock(tx: &mut Transaction<'_, Postgres>, of: Uuid) -> Result<(), StewardshipError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('lineage_review:' || $1::text, 0))")
        .bind(of)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

async fn lock_item(
    tx: &mut Transaction<'_, Postgres>,
    item_id: Uuid,
) -> Result<ReviewItem, StewardshipError> {
    lock(tx, item_id).await?;
    let row = sqlx::query(&format!(
        "SELECT {ITEM_COLUMNS} FROM lineage.review_item i WHERE i.item_id = $1"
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
