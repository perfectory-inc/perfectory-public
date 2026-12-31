//! Staff routes for deciding review items: parcel lineage, and the pairs of
//! abolished 법정동 codes as a second item kind on the same routes.
//!
//! The rules themselves live in `stewardship-domain`; this module only translates HTTP to the store and back.

use std::borrow::Cow;

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use chrono::Utc;
use foundation_contracts::lineage_review::{
    LineageApprovalRequest, LineageApprovalVerdict, LineageDecisionDisposition,
    LineageDecisionOutcome, LineageDecisionRequest, LineageDecisionResponse,
    LineageLegalDongCandidate, LineageLegalDongEvidence, LineagePlaceReferenceEvidence,
    LineageReasonCode, LineageReviewCandidate, LineageReviewClaim, LineageReviewItem,
    LineageReviewItemPage, LineageReviewKind, LineageReviewRow, LineageReviewStatus,
    LineageStewardDecision, StaffWaiting, StaffWaitingQueue,
};
use serde::Deserialize;
use service_shell::{routes, Api, At, Caller, Json, Path, Problem, Query, Staff};
use stewardship_application::{
    DecideCommand, DecideOutcome, DecisionRecord, ReviewItemFilter, ReviewItemView,
};
use stewardship_domain::{
    Candidate, DecisionDraft, ItemKind, LegalDongEvidence, Outcome, ReasonCode, ReviewStatus,
    StewardshipError,
};
use utoipa::{IntoParams, OpenApi};
use uuid::Uuid;

use super::{bad_query, door, Answer};
use crate::state::AppState;

const PAGE_LIMIT_MAX: u32 = 200;
const PAGE_LIMIT_DEFAULT: u32 = 50;

pub(super) fn api() -> Api<AppState> {
    Api::new()
        .route(door::lineage(), routes!(waiting))
        .route(door::lineage(), routes!(list_items))
        .route(door::lineage(), routes!(get_item))
        .route(door::lineage(), routes!(claim_item))
        .route(door::lineage(), routes!(release_item))
        .route(door::lineage(), routes!(decide_item))
        .route(door::adjudicate(), routes!(rule_on_decision))
}

#[derive(OpenApi)]
#[openapi()]
struct Document;

/// Returns the deterministic `OpenAPI` model of the steward API; the staff console generates its
/// types from the committed copy (`generated/openapi/lineage-review.v1.json`).
#[must_use]
pub fn lineage_review_openapi_document() -> utoipa::openapi::OpenApi {
    Document::openapi().merge_from(api().openapi(At::Console))
}

/// Which review items to list.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ListQuery {
    /// Only this kind.
    kind: Option<LineageReviewKind>,
    /// Only this status.
    status: Option<LineageReviewStatus>,
    /// Only subjects whose code starts with these digits (a sido or sigungu code).
    prefix: Option<String>,
    /// Only items no decision in effect settles.
    #[serde(default)]
    undecided_only: bool,
    /// Leave out items the data decides (`split`, `awaiting_data`): they need no person.
    #[serde(default)]
    actionable_only: bool,
    /// The `next_after` of the previous page.
    after: Option<String>,
    /// Page size, at most 200.
    limit: Option<u32>,
}

/// Decision options.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct DecideQuery {
    /// Run every check and store nothing.
    #[serde(default)]
    dry_run: bool,
}

#[utoipa::path(
    get,
    path = "/catalog/v1/lineage-review/waiting",
    responses(
        (status = 200, description = "How many items wait for a person", body = StaffWaiting),
    )
)]
async fn waiting(State(state): State<AppState>) -> Answer<Json<StaffWaiting>> {
    let queues = state
        .lineage_stewardship
        .waiting()
        .await
        .map_err(refusal)?
        .into_iter()
        .map(|list| StaffWaitingQueue {
            queue: list.queue,
            waiting: list.waiting,
            since: list.since,
        })
        .collect();
    Ok(Json(StaffWaiting { queues }))
}

#[utoipa::path(
    get,
    path = "/catalog/v1/lineage-review/items",
    params(ListQuery),
    responses(
        (status = 200, description = "Review items in subject-code order", body = LineageReviewItemPage),
    )
)]
async fn list_items(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Answer<Json<LineageReviewItemPage>> {
    if let Some(prefix) = query.prefix.as_deref() {
        if prefix.is_empty() || prefix.len() > 19 || !prefix.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad_query("prefix", "숫자 1자리에서 19자리까지입니다."));
        }
    }
    if query.after.as_deref().is_some_and(|after| !is_code(after)) {
        return Err(bad_query("after", "앞 쪽의 마지막 코드가 아닙니다."));
    }
    let limit = query.limit.unwrap_or(PAGE_LIMIT_DEFAULT);
    if limit == 0 || limit > PAGE_LIMIT_MAX {
        return Err(bad_query("limit", "1에서 200까지입니다."));
    }
    let views = state
        .lineage_stewardship
        .list_items(
            ReviewItemFilter {
                kind: query.kind.map(domain_kind),
                status: query.status.map(domain_status),
                code_prefix: query.prefix,
                undecided_only: query.undecided_only,
                actionable_only: query.actionable_only,
                after_subject_code: query.after,
                limit,
            },
            Utc::now(),
        )
        .await
        .map_err(refusal)?;
    let full_page = views.len() == limit as usize;
    let items = views
        .into_iter()
        .map(row_response)
        .collect::<Result<Vec<_>, _>>()?;
    let next_after = if full_page {
        items.last().map(|item| item.subject_code.clone())
    } else {
        None
    };
    Ok(Json(LineageReviewItemPage { items, next_after }))
}

#[utoipa::path(
    get,
    path = "/catalog/v1/lineage-review/items/{id}",
    params(("id" = Uuid, Path, description = "Review item id")),
    responses(
        (status = 200, description = "The item with its candidates, claim and decisions", body = LineageReviewItem),
    )
)]
async fn get_item(
    State(state): State<AppState>,
    Path(item_id): Path<Uuid>,
) -> Answer<Json<LineageReviewItem>> {
    let view = state
        .lineage_stewardship
        .get_item(item_id, Utc::now())
        .await
        .map_err(refusal)?;
    Ok(Json(item_response(view)?))
}

#[utoipa::path(
    post,
    path = "/catalog/v1/lineage-review/items/{id}/claim",
    params(("id" = Uuid, Path, description = "Review item id")),
    responses(
        (status = 200, description = "Claimed or renewed for 30 minutes", body = LineageReviewClaim),
    )
)]
async fn claim_item(
    State(state): State<AppState>,
    Path(item_id): Path<Uuid>,
    caller: Caller<Staff>,
) -> Answer<Json<LineageReviewClaim>> {
    let claim = state
        .lineage_stewardship
        .claim(item_id, &caller.staff_id, Utc::now())
        .await
        .map_err(refusal)?;
    Ok(Json(LineageReviewClaim {
        claimed_by: claim.claimed_by,
        expires_at: claim.expires_at,
    }))
}

#[utoipa::path(
    post,
    path = "/catalog/v1/lineage-review/items/{id}/release",
    params(("id" = Uuid, Path, description = "Review item id")),
    responses(
        (status = 204, description = "The caller's claim, if any, is released"),
    )
)]
async fn release_item(
    State(state): State<AppState>,
    Path(item_id): Path<Uuid>,
    caller: Caller<Staff>,
) -> Answer<StatusCode> {
    state
        .lineage_stewardship
        .release(item_id, &caller.staff_id)
        .await
        .map_err(refusal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/catalog/v1/lineage-review/items/{id}/decisions",
    request_body = LineageDecisionRequest,
    params(
        ("id" = Uuid, Path, description = "Review item id"),
        ("Idempotency-Key" = Option<String>, Header, description = "Required unless dry_run: 8-200 printable ASCII characters"),
        DecideQuery
    ),
    responses(
        (status = 200, description = "Recorded, replayed, or dry run passed", body = LineageDecisionResponse),
    )
)]
async fn decide_item(
    State(state): State<AppState>,
    Path(item_id): Path<Uuid>,
    Query(query): Query<DecideQuery>,
    headers: HeaderMap,
    caller: Caller<Staff>,
    Json(body): Json<LineageDecisionRequest>,
) -> Answer<Json<LineageDecisionResponse>> {
    let idempotency_key = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    if idempotency_key.is_empty() && !query.dry_run {
        return Err(bad_decision("Idempotency-Key 머리말이 있어야 합니다."));
    }
    if body
        .candidate_code
        .as_deref()
        .is_some_and(|code| !is_code(code))
    {
        return Err(bad_decision("고른 후보의 코드를 읽지 못했습니다."));
    }
    let supersedes_decision_id = body
        .supersedes_decision_id
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_| bad_decision("supersedes_decision_id 가 UUID 가 아닙니다."))?;
    let outcome = state
        .lineage_stewardship
        .decide(DecideCommand {
            item_id,
            draft: DecisionDraft {
                outcome: domain_outcome(body.outcome),
                candidate_code: body.candidate_code,
                reason_code: body.reason_code.map(domain_reason),
                note: body.note,
                evidence_etag: body.evidence_etag,
                supersedes_decision_id,
            },
            decider: caller.staff_id.clone(),
            idempotency_key,
            dry_run: query.dry_run,
            now: Utc::now(),
        })
        .await
        .map_err(refusal)?;
    Ok(Json(match outcome {
        DecideOutcome::Recorded(record) => {
            decision_response(LineageDecisionDisposition::Recorded, record)
        }
        DecideOutcome::Replayed(record) => {
            decision_response(LineageDecisionDisposition::Replayed, record)
        }
        DecideOutcome::WouldRecord { requires_approval } => LineageDecisionResponse {
            disposition: LineageDecisionDisposition::DryRunPassed,
            requires_approval,
            decision: None,
        },
    }))
}

#[utoipa::path(
    post,
    path = "/catalog/v1/lineage-review/decisions/{id}/approval",
    request_body = LineageApprovalRequest,
    params(("id" = Uuid, Path, description = "Decision id")),
    responses(
        (status = 200, description = "The ruling is recorded", body = LineageStewardDecision),
    )
)]
async fn rule_on_decision(
    State(state): State<AppState>,
    Path(decision_id): Path<Uuid>,
    caller: Caller<Staff>,
    Json(body): Json<LineageApprovalRequest>,
) -> Answer<Json<LineageStewardDecision>> {
    let record = state
        .lineage_stewardship
        .approve(
            decision_id,
            &caller.staff_id,
            body.verdict == LineageApprovalVerdict::Approved,
            body.note,
        )
        .await
        .map_err(refusal)?;
    Ok(Json(decision_view(record)))
}

/// Whether it is a subject or candidate code of any kind: a 19-digit PNU, a 10-digit 법정동 code or a
/// place reference. The store checks the item's own kind.
fn is_code(value: &str) -> bool {
    [
        ItemKind::Parcel,
        ItemKind::LegalDong,
        ItemKind::PlaceReference,
    ]
    .iter()
    .any(|kind| kind.is_code(value))
}

fn row_response(view: ReviewItemView) -> Answer<LineageReviewRow> {
    let item = view.item;
    let legal_dong = legal_dong_response(&item).map_err(refusal)?;
    let offered = item.candidates().map_err(refusal)?.len();
    let rows = item.place_reference().map_err(refusal)?;
    Ok(LineageReviewRow {
        item_id: item.item_id.to_string(),
        kind: contract_kind(item.kind),
        subject_code: item.subject_code,
        status: contract_status(item.status),
        candidates: legal_dong
            .as_ref()
            .map_or(offered, |evidence| evidence.candidates.len()),
        name: legal_dong.map(|evidence| evidence.name),
        rows: rows.map(|evidence| evidence.rows),
        claimed: view.claim.is_some(),
        decisions: view.decisions.len(),
    })
}

fn item_response(view: ReviewItemView) -> Answer<LineageReviewItem> {
    let candidates = view.item.candidates().map_err(refusal)?;
    let legal_dong = legal_dong_response(&view.item).map_err(refusal)?;
    let place_reference = view
        .item
        .place_reference()
        .map_err(refusal)?
        .map(|evidence| LineagePlaceReferenceEvidence {
            source: evidence.source,
            reason: evidence.reason,
            legal_dong_code: evidence.legal_dong_code,
            rows: evidence.rows,
            sample_row_keys: evidence.sample_row_keys,
        });
    Ok(LineageReviewItem {
        item_id: view.item.item_id.to_string(),
        kind: contract_kind(view.item.kind),
        evidence_etag: view.item.evidence_etag(),
        subject_code: view.item.subject_code,
        status: contract_status(view.item.status),
        candidates: candidates.into_iter().map(candidate_response).collect(),
        legal_dong,
        place_reference,
        claim: view.claim.map(|claim| LineageReviewClaim {
            claimed_by: claim.claimed_by,
            expires_at: claim.expires_at,
        }),
        decisions: view.decisions.into_iter().map(decision_view).collect(),
    })
}

fn legal_dong_response(
    item: &stewardship_domain::ReviewItem,
) -> Result<Option<LineageLegalDongEvidence>, StewardshipError> {
    let Some(text) = item.evidence_json.as_deref() else {
        return Ok(None);
    };
    let evidence: LegalDongEvidence = serde_json::from_str(text)
        .map_err(|error| StewardshipError::InvalidItem(format!("evidence_json: {error}")))?;
    Ok(Some(LineageLegalDongEvidence {
        name: evidence.name,
        level: evidence.level,
        abolished_date: evidence.abolished_date,
        rule: evidence.rule,
        jibun: evidence.jibun,
        split_into: evidence.split_into,
        waiting_for: evidence.waiting_for,
        official_history: evidence.official_history,
        official_partial_moves: evidence.official_partial_moves,
        candidates: item
            .legal_dong_candidates()?
            .into_iter()
            .map(|candidate| LineageLegalDongCandidate {
                code: candidate.code,
                name: candidate.name,
                created_date: candidate.created_date,
            })
            .collect(),
    }))
}

fn candidate_response(candidate: Candidate) -> LineageReviewCandidate {
    LineageReviewCandidate {
        predecessor_pnu: candidate.predecessor_pnu,
        relation: candidate.relation,
        grade: candidate.grade,
        evidence_kind: candidate.evidence_kind,
        evidence_ref: candidate.evidence_ref,
        in_effect: candidate.in_effect,
    }
}

fn decision_response(
    disposition: LineageDecisionDisposition,
    record: DecisionRecord,
) -> LineageDecisionResponse {
    LineageDecisionResponse {
        disposition,
        requires_approval: record.requires_approval,
        decision: Some(decision_view(record)),
    }
}

fn decision_view(record: DecisionRecord) -> LineageStewardDecision {
    LineageStewardDecision {
        decision_id: record.decision_id.to_string(),
        outcome: contract_outcome(record.outcome),
        candidate_code: record.candidate_code,
        reason_code: record.reason_code.map(contract_reason),
        note: record.note,
        decided_by: record.decided_by,
        decided_at: record.decided_at,
        requires_approval: record.requires_approval,
        approval: record.approval,
        supersedes_decision_id: record.supersedes_decision_id.map(|id| id.to_string()),
    }
}

const fn domain_kind(kind: LineageReviewKind) -> ItemKind {
    match kind {
        LineageReviewKind::Parcel => ItemKind::Parcel,
        LineageReviewKind::LegalDong => ItemKind::LegalDong,
        LineageReviewKind::PlaceReference => ItemKind::PlaceReference,
    }
}

const fn contract_kind(kind: ItemKind) -> LineageReviewKind {
    match kind {
        ItemKind::Parcel => LineageReviewKind::Parcel,
        ItemKind::LegalDong => LineageReviewKind::LegalDong,
        ItemKind::PlaceReference => LineageReviewKind::PlaceReference,
    }
}

const fn domain_status(status: LineageReviewStatus) -> ReviewStatus {
    match status {
        LineageReviewStatus::NeedsReview => ReviewStatus::NeedsReview,
        LineageReviewStatus::Pending => ReviewStatus::Pending,
        LineageReviewStatus::Sample => ReviewStatus::Sample,
        LineageReviewStatus::Steward => ReviewStatus::Steward,
        LineageReviewStatus::Split => ReviewStatus::Split,
        LineageReviewStatus::AwaitingData => ReviewStatus::AwaitingData,
    }
}

const fn contract_status(status: ReviewStatus) -> LineageReviewStatus {
    match status {
        ReviewStatus::NeedsReview => LineageReviewStatus::NeedsReview,
        ReviewStatus::Pending => LineageReviewStatus::Pending,
        ReviewStatus::Sample => LineageReviewStatus::Sample,
        ReviewStatus::Steward => LineageReviewStatus::Steward,
        ReviewStatus::Split => LineageReviewStatus::Split,
        ReviewStatus::AwaitingData => LineageReviewStatus::AwaitingData,
    }
}

const fn domain_outcome(outcome: LineageDecisionOutcome) -> Outcome {
    match outcome {
        LineageDecisionOutcome::Link => Outcome::Link,
        LineageDecisionOutcome::NotALink => Outcome::NotALink,
        LineageDecisionOutcome::Unsure => Outcome::Unsure,
        LineageDecisionOutcome::Escalate => Outcome::Escalate,
    }
}

const fn contract_outcome(outcome: Outcome) -> LineageDecisionOutcome {
    match outcome {
        Outcome::Link => LineageDecisionOutcome::Link,
        Outcome::NotALink => LineageDecisionOutcome::NotALink,
        Outcome::Unsure => LineageDecisionOutcome::Unsure,
        Outcome::Escalate => LineageDecisionOutcome::Escalate,
    }
}

const fn domain_reason(reason: LineageReasonCode) -> ReasonCode {
    match reason {
        LineageReasonCode::BuildingRegister => ReasonCode::BuildingRegister,
        LineageReasonCode::OwnershipRecord => ReasonCode::OwnershipRecord,
        LineageReasonCode::SiteSurvey => ReasonCode::SiteSurvey,
        LineageReasonCode::OfficialDocument => ReasonCode::OfficialDocument,
        LineageReasonCode::CadastralMap => ReasonCode::CadastralMap,
        LineageReasonCode::Other => ReasonCode::Other,
    }
}

const fn contract_reason(reason: ReasonCode) -> LineageReasonCode {
    match reason {
        ReasonCode::BuildingRegister => LineageReasonCode::BuildingRegister,
        ReasonCode::OwnershipRecord => LineageReasonCode::OwnershipRecord,
        ReasonCode::SiteSurvey => LineageReasonCode::SiteSurvey,
        ReasonCode::OfficialDocument => LineageReasonCode::OfficialDocument,
        ReasonCode::CadastralMap => LineageReasonCode::CadastralMap,
        ReasonCode::Other => LineageReasonCode::Other,
    }
}

fn bad_decision(says: impl Into<Cow<'static, str>>) -> Problem {
    Problem::new(StatusCode::BAD_REQUEST, "bad_decision", says)
}

fn refusal(error: StewardshipError) -> Problem {
    let (status, code, says) = match error {
        StewardshipError::InvalidInput(says) | StewardshipError::InvalidState(says) => {
            return bad_decision(says)
        }
        StewardshipError::InvalidItem(cause) | StewardshipError::Persistence(cause) => {
            return Problem::internal(cause)
        }
        StewardshipError::NotACandidate(_) => (
            StatusCode::BAD_REQUEST,
            "not_a_candidate",
            "고른 것은 이 항목의 후보가 아닙니다.",
        ),
        StewardshipError::ItemNotFound => (
            StatusCode::NOT_FOUND,
            "no_such_item",
            "그런 검토 항목이 없습니다.",
        ),
        StewardshipError::StaleEvidence { .. } => (
            StatusCode::CONFLICT,
            "stale_evidence",
            "읽은 뒤에 근거가 바뀌었습니다. 다시 읽고 정해 주세요.",
        ),
        StewardshipError::ClaimedByAnother { .. } => (
            StatusCode::CONFLICT,
            "claimed_by_another",
            "다른 직원이 보고 있는 항목입니다.",
        ),
        StewardshipError::IdempotencyConflict => (
            StatusCode::CONFLICT,
            "key_reused",
            "같은 번호로 다른 결정을 이미 보냈습니다.",
        ),
        StewardshipError::PredecessorTaken { .. } => (
            StatusCode::CONFLICT,
            "predecessor_taken",
            "고른 옛 필지는 이미 다른 필지와 같은 땅으로 정해졌습니다.",
        ),
        StewardshipError::DataDecides { .. } => (
            StatusCode::CONFLICT,
            "data_decides",
            "자료가 정하는 항목이라 사람이 정하지 않습니다.",
        ),
        StewardshipError::SelfApproval => (
            StatusCode::FORBIDDEN,
            "own_decision",
            "자기가 한 결정은 다른 사람이 승인합니다.",
        ),
    };
    Problem::new(status, code, says)
}
