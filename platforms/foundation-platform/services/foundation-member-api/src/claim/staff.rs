//! What staff see of a claim, and their decision on one that waits.

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use foundation_shared_kernel::{ClaimId, DocumentId, DocumentReadingId, MemberId};
use service_shell::commit;
use sqlx::{types::Json, PgConnection};

use super::{
    decide::{admit, hold_unchanged, review, units_compared, Decider},
    http::{
        Approval, ClaimDecision, ConfirmedBusiness, EarlierRepresentative, RefusalChoice,
        RosterOffice, StaffClaim, StaffClaimRow, StaffDecision,
    },
    rules,
    store::{self, Asked, Basis, Earlier, Move, Row},
    RefusalReason, State, StillRepresents, WaitReason,
};
use crate::{
    document::{sha256, store::unpainted},
    membership::{
        store::{self as places, By, Change},
        EndedReason, VerifiedThrough,
    },
    organization::{self, Kind, Organization},
    refusal::Reason,
    staff::evidence,
    tell::News,
    Answer, AppState,
};

/// The papers of a claim `c` that are kept still, as `p`.
const PAPERS: &str =
    "member.document p WHERE p.document_id IN (c.certificate_id, c.power_of_attorney_id, c.seal_certificate_id)";

/// A claim in the list, of `member.claim c` and `member.organization_standing s`.
fn row() -> String {
    format!(
        "SELECT c.claim_id, c.member_id, \
                EXISTS (SELECT FROM member.synthetic_member t WHERE t.member_id = c.member_id) AS test_member, \
                c.kind, coalesce(c.trade_name, s.name) AS name, c.registration_number, c.state, \
                CASE WHEN c.state = 'waiting' THEN c.state_reason END AS waits_for, \
                CASE WHEN c.state = 'refused' THEN c.state_reason END AS refusal_reason, \
                EXISTS (SELECT FROM {PAPERS} AND {}) AS masking_waits, c.recorded_at AS claimed_at \
         FROM member.claim c LEFT JOIN member.organization_standing s USING (organization_id) \
         JOIN member.member v ON v.member_id = c.member_id AND v.left_at IS NULL",
        unpainted("p.document_id")
    )
}

/// The claims in `state` after `after`: those that wait oldest first, the others newest first. A load member's are the
/// service's own ([`crate::paper_check`]).
///
/// # Errors
/// The store cannot be read.
pub(super) async fn list(
    reads: &mut PgConnection,
    state: State,
    after: Option<ClaimId>,
    most: i64,
) -> sqlx::Result<Vec<StaffClaimRow>> {
    let (which, past, order) = if state == State::Waiting {
        let waits = "c.claim_id IN (SELECT w.item::uuid FROM member.staff_waiting w WHERE w.queue = 'claim')";
        (waits, ">", "ASC")
    } else {
        let stands = "c.state = $1 AND NOT EXISTS (SELECT FROM member.synthetic_member t \
                      WHERE t.member_id = c.member_id AND t.kind = 'load')";
        (stands, "<", "DESC")
    };
    sqlx::query_as(&format!(
        "{} WHERE {which} AND ($2::uuid IS NULL OR c.claim_id {past} $2) ORDER BY c.claim_id {order} LIMIT $3",
        row()
    ))
    .bind(state)
    .bind(after)
    .bind(most)
    .fetch_all(&mut *reads)
    .await
}

/// Everything a decision is made on, as it is now.
struct Seen {
    claim: Row,
    row: StaffClaimRow,
    /// The business it is of, when there is one already.
    joins: Option<Organization>,
    /// What the tax office last said of each who represents its business now.
    asked: Vec<Asked>,
    /// What it said of each asked of at the last decision.
    last_asked: Vec<Asked>,
    /// The papers kept still.
    document_ids: Vec<DocumentId>,
    /// The newest finished reading of each.
    reading_ids: Vec<DocumentReadingId>,
    decisions: Vec<ClaimDecision>,
    fingerprint: String,
    /// The roster office its last decision met.
    office: Option<(String, String)>,
}

/// A move as the store answers it.
#[derive(sqlx::FromRow)]
struct Moved {
    state: State,
    waits_for: Option<WaitReason>,
    refusal_reason: Option<RefusalReason>,
    by_staff_id: Option<String>,
    note: Option<String>,
    recorded_at: DateTime<Utc>,
    office_sigungu_code: Option<String>,
    office_registration_number: Option<String>,
    representatives: Json<Vec<Asked>>,
}

/// What the tax office last said of `earlier`, among `last`: one it was not asked of since they came has no answer.
fn said(earlier: &Earlier, last: &[Asked]) -> Asked {
    last.iter()
        .find(|asked| asked.member_id == earlier.member_id)
        .copied()
        .unwrap_or_else(|| Asked {
            member_id: earlier.member_id,
            still_represents: if earlier.representative_name.is_some() {
                StillRepresents::NoAnswer
            } else {
                StillRepresents::CannotAsk
            },
            asked_at: None,
            ended_for: None,
        })
}

async fn see(reads: &mut PgConnection, claim_id: ClaimId) -> anyhow::Result<Option<Seen>> {
    let Some(claim) = store::one(reads, claim_id).await? else {
        return Ok(None);
    };
    let row: StaffClaimRow = sqlx::query_as(&format!("{} WHERE c.claim_id = $1", row()))
        .bind(claim_id)
        .fetch_one(&mut *reads)
        .await?;
    let moves: Vec<Moved> = sqlx::query_as(
        "SELECT state, CASE WHEN state = 'waiting' THEN state_reason END AS waits_for, \
                CASE WHEN state = 'refused' THEN state_reason END AS refusal_reason, by_staff_id, note, recorded_at, \
                office_sigungu_code, office_registration_number, representatives \
         FROM member.claim_decision WHERE claim_id = $1 ORDER BY step",
    )
    .bind(claim_id)
    .fetch_all(&mut *reads)
    .await?;
    let papers: Vec<(DocumentId, Option<DocumentReadingId>)> = sqlx::query_as(&format!(
        "SELECT p.document_id, (SELECT r.reading_id FROM member.document_reading r \
                WHERE r.document_id = p.document_id AND r.finished_at IS NOT NULL \
                ORDER BY r.finished_at DESC, r.reading_id DESC LIMIT 1) \
         FROM member.claim c CROSS JOIN LATERAL (SELECT p.document_id FROM {PAPERS}) p \
         WHERE c.claim_id = $1 \
         ORDER BY array_position(ARRAY[c.certificate_id, c.power_of_attorney_id, c.seal_certificate_id], p.document_id)"
    ))
    .bind(claim_id)
    .fetch_all(&mut *reads)
    .await?;
    let held = store::business(reads, &claim).await?;
    let joins = match held {
        Some(organization_id) => organization::store::one(reads, organization_id).await?,
        None => None,
    };
    let earlier = store::earlier(reads, held, claim.member_id).await?;
    let last = moves.last();
    let last_asked = last.map_or_else(Vec::new, |last| last.representatives.0.clone());
    // One the store cannot tell yet: the claimant's own corporation, which the tax office said is the same.
    let asked = if held.is_none() {
        last_asked.clone()
    } else {
        earlier.iter().map(|one| said(one, &last_asked)).collect()
    };
    let versions: Vec<(MemberId, i32)> = earlier
        .iter()
        .map(|one| (one.member_id, one.version))
        .collect();
    let reading_ids: Vec<DocumentReadingId> =
        papers.iter().filter_map(|(_, reading)| *reading).collect();
    let looked = serde_json::to_vec(&(moves.len(), held, &versions, &papers, row.masking_waits))?;
    Ok(Some(Seen {
        fingerprint: sha256(&looked),
        office: last.and_then(|last| {
            last.office_sigungu_code
                .clone()
                .zip(last.office_registration_number.clone())
        }),
        decisions: moves
            .into_iter()
            .map(|moved| ClaimDecision {
                state: moved.state,
                waits_for: moved.waits_for,
                refusal_reason: moved.refusal_reason,
                decided_by_staff_id: moved.by_staff_id,
                note: moved.note,
                decided_at: moved.recorded_at,
            })
            .collect(),
        document_ids: papers
            .into_iter()
            .map(|(document_id, _)| document_id)
            .collect(),
        reading_ids,
        claim,
        row,
        joins,
        asked,
        last_asked,
    }))
}

/// The claim `claim_id` as staff see it, but for the members' names.
///
/// # Errors
/// There is none, or the store cannot be read.
pub(super) async fn one(reads: &mut PgConnection, claim_id: ClaimId) -> Answer<StaffClaim> {
    let seen = see(reads, claim_id).await?.ok_or(Reason::NoSuchClaim)?;
    let roster_office = match seen.office {
        Some((sigungu_code, registration_number))
            if seen.row.waits_for == Some(WaitReason::NamedInBuilding) =>
        {
            let unit: Option<Option<String>> = sqlx::query_scalar(
                "SELECT address_unit FROM member.real_estate_broker_office \
                 WHERE sigungu_code = $1 AND registration_no = $2 AND retired_by_load_id IS NULL LIMIT 1",
            )
            .bind(sigungu_code)
            .bind(&registration_number)
            .fetch_optional(&mut *reads)
            .await?;
            Some(RosterOffice {
                registration_number,
                units_compared: units_compared(
                    seen.claim.address_unit.as_deref(),
                    unit.flatten().as_deref(),
                ),
            })
        }
        _ => None,
    };
    let claim = seen.claim;
    let refusal_choices = if claim.state == State::Waiting {
        rules::refusals(claim.power_of_attorney_id.is_some())
            .into_iter()
            .map(|reason| RefusalChoice {
                reason,
                next_step: reason.next_step(),
            })
            .collect()
    } else {
        Vec::new()
    };
    let confirmed = match (claim.kind, claim.opened_on, claim.trade_name) {
        (Kind::Business, Some(opened_on), Some(trade_name)) => Some(ConfirmedBusiness {
            opened_on,
            trade_name,
            sector: claim.sector,
            item: claim.item,
            corporate_registration_number: claim.corporate_registration_number,
            unconfirmed: claim.unconfirmed,
        }),
        _ => None,
    };
    Ok(StaffClaim {
        row: seen.row,
        member_name: None,
        confirmed,
        joins: seen.joins,
        representatives: seen
            .asked
            .into_iter()
            .map(|asked| EarlierRepresentative {
                member_id: asked.member_id,
                member_name: None,
                still_represents: asked.still_represents,
                asked_at: asked.asked_at,
            })
            .collect(),
        roster_office,
        document_ids: seen.document_ids,
        decisions: seen.decisions,
        refusal_choices,
        fingerprint: seen.fingerprint,
    })
}

/// The claim `claim_id`, which must wait for staff.
async fn waiting(state: &AppState, claim_id: ClaimId) -> Answer<Row> {
    let mut reads = state.pool.acquire().await?;
    let claim = store::one(&mut reads, claim_id)
        .await?
        .ok_or(Reason::NoSuchClaim)?;
    if claim.state != State::Waiting {
        return Err(Reason::ClaimNotWaiting.into());
    }
    Ok(claim)
}

/// Asks the tax office of the earlier representatives of a claim that waits, again.
///
/// # Errors
/// The claim is none that waits, or the store fails.
pub(super) async fn ask_again(state: &AppState, staff_id: &str, claim_id: ClaimId) -> Answer<()> {
    let claim = waiting(state, claim_id).await?;
    let decider = Decider::of(state);
    let company = decider.company(&claim).await?;
    let earlier = decider.earlier(&claim, &company).await?;
    let asked = decider.ask(&claim, &company, &earlier).await?;
    let mut tx = state.pool.begin().await?;
    if !hold_unchanged(&mut tx, &claim, &company, &earlier).await? {
        return Err(Reason::ClaimChanged.into());
    }
    if !store::asked_again(&mut tx, claim_id, &asked, staff_id).await? {
        return Err(Reason::ClaimNotWaiting.into());
    }
    commit(tx).await?;
    Ok(())
}

/// The earlier representatives an approval ends, and what is kept of each.
fn ended(approval: &Approval, asked: &[Asked]) -> Result<(Vec<MemberId>, Vec<Asked>), Reason> {
    if !approval.end_earlier_representatives {
        return Ok((Vec::new(), asked.to_vec()));
    }
    let says: Vec<StillRepresents> = asked.iter().map(|one| one.still_represents).collect();
    if !rules::may_end_earlier(&says, approval.end_reason) {
        return Err(Reason::EndReasonMissing);
    }
    let kept = asked
        .iter()
        .map(|one| Asked {
            ended_for: approval
                .end_reason
                .filter(|_| one.still_represents != StillRepresents::No),
            ..*one
        })
        .collect();
    Ok((asked.iter().map(|one| one.member_id).collect(), kept))
}

/// Decides a claim that waits, as `staff_id` says.
///
/// # Errors
/// The claim is none that waits or changed since it was seen, a paper's number is not painted over yet, the note or the
/// reason is missing, or its member may not join.
pub(super) async fn decide(
    state: &AppState,
    staff_id: &str,
    claim_id: ClaimId,
    decision: &StaffDecision,
) -> Answer<()> {
    let (note, fingerprint) = match decision {
        StaffDecision::Approve(order) => (&order.note, &order.fingerprint),
        StaffDecision::Refuse(order) => (&order.note, &order.fingerprint),
    };
    let note = evidence(note).ok_or(Reason::EvidenceInvalid)?;
    let by = By::Staff { id: staff_id, note };
    let claim = waiting(state, claim_id).await?;
    let decider = Decider::of(state);
    let company = match decision {
        StaffDecision::Approve(_) => decider.company(&claim).await?,
        StaffDecision::Refuse(_) => decider.held(&claim).await?,
    };
    let earlier = decider.earlier(&claim, &company).await?;
    let mut tx = state.pool.begin().await?;
    if !hold_unchanged(&mut tx, &claim, &company, &earlier).await? {
        return Err(Reason::ClaimChanged.into());
    }
    let seen = see(&mut tx, claim_id).await?.ok_or(Reason::NoSuchClaim)?;
    // Its member may have written it anew since it was read.
    if seen.claim.state != State::Waiting || seen.fingerprint != *fingerprint {
        return Err(Reason::ClaimChanged.into());
    }
    if seen.row.masking_waits {
        return Err(Reason::PaperUnpainted.into());
    }
    let (to, representatives, told) = match decision {
        StaffDecision::Refuse(order) => {
            if !rules::refusals(claim.power_of_attorney_id.is_some()).contains(&order.reason) {
                return Err(Reason::ValuesInvalid.into());
            }
            // Looked at again while its member was in the business by it.
            if let Some(organization_id) = claim.organization_id {
                let end = Change::End(EndedReason::Removed);
                places::change(&mut tx, organization_id, claim.member_id, end, by).await?;
            }
            let to = Move::Refuse(order.reason);
            (to, seen.asked, News::BusinessClaimRefused)
        }
        StaffDecision::Approve(approval) => {
            // Nothing stands for its values but the certificate staff look at.
            if claim.ask_again_at.is_some() && claim.certificate_id.is_none() {
                return Err(Reason::CertificateMissing.into());
            }
            // The store alone does not say it is of their own corporation: staff saw whom the last decision asked of.
            let whom = earlier.iter().map(|one| one.member_id);
            if company.held.is_none() && !whom.eq(seen.last_asked.iter().map(|one| one.member_id)) {
                return Err(Reason::ClaimChanged.into());
            }
            let asked: Vec<Asked> = earlier
                .iter()
                .map(|one| said(one, &seen.last_asked))
                .collect();
            let (ending, kept) = ended(approval, &asked)?;
            let organization_id = match claim.organization_id {
                // Looked at again, and its member left meanwhile: that puts no one back.
                Some(organization_id)
                    if places::role(&mut tx, organization_id, claim.member_id)
                        .await?
                        .is_none() =>
                {
                    organization_id
                }
                _ => {
                    let staff = VerifiedThrough::Staff;
                    admit(&mut tx, &claim, &company, &ending, staff, by)
                        .await?
                        .map_err(Reason::from)?
                }
            };
            // Whom this approval does not end is looked at by their own claim.
            review(&mut tx, organization_id, &earlier, &kept).await?;
            let to = Move::Join(organization_id);
            (to, kept, News::BusinessClaimApproved)
        }
    };
    let basis = Basis {
        met: None,
        representatives: &representatives,
        reading_ids: seen.reading_ids,
    };
    if !store::decide(&mut tx, claim_id, to, &basis, by).await? {
        return Err(Reason::ClaimNotWaiting.into());
    }
    told.tell(&mut tx, claim.member_id, claim_id.as_uuid(), None)
        .await
        .context("the member could not be told")?;
    commit(tx).await?;
    Ok(())
}
