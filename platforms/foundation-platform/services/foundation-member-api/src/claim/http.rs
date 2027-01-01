//! The routes of claims: a member's own, and staff's.

use std::collections::BTreeSet;

use axum::{extract::State as Extracted, http::StatusCode};
use chrono::{DateTime, NaiveDate, Utc};
use foundation_shared_kernel::{ClaimId, DocumentId, MemberId, OrganizationId};
use serde::{Deserialize, Serialize};
use service_shell::{commit, Caller, Json, Member, Page, PageQuery, Path, Query, Staff};
use utoipa::{IntoParams, ToSchema};

use super::{
    file, rules, staff,
    store::{self, Basis, Move, Told},
    BeingChecked, EndReason, NextStep, RefusalReason, State, StillRepresents, WaitReason,
};
use crate::{
    document::{self, Field},
    membership::store::{self as places, By},
    organization::{Kind, Organization},
    refusal::Reason,
    staff::names,
    Answer, AppState,
};

/// 새 신청. 갈래마다 내는 값이 다르다.
#[derive(Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NewClaim {
    /// 중개사무소의 대표: 본인인증한 이름을 명부에서 찾는다. 바로 정해진다.
    Brokerage(NewBrokerageClaim),
    /// 사업자: 사업자등록번호·개업일·대표자는 국세청 진위확인이 맞아야 한다. 그 밖의 칸은 등록증을 올렸으면 등록증이 대신한다.
    Business(Box<NewBusinessClaim>),
}

/// 중개사무소의 대표가 내는 신청.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewBrokerageClaim {
    /// 중개사무소 등록번호.
    #[schema(min_length = 1, max_length = 64)]
    pub registration_number: String,
    /// 대표자 이름. 본인인증한 이름과 같아야 한다.
    #[schema(min_length = 1, max_length = 50)]
    pub representative_name: String,
}

/// 사업자의 대표, 또는 대표를 대신하는 직원이 내는 신청. 값은 사업자등록증에 적힌 그대로다.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewBusinessClaim {
    /// 사업자등록번호 10자리.
    #[schema(pattern = "^[0-9]{10}$")]
    pub registration_number: String,
    /// 개업일.
    pub opened_on: NaiveDate,
    /// 대표자 이름. 대표 본인이면 본인인증한 이름과 같아야 하고, 국세청에는 이 이름으로 묻는다.
    #[schema(min_length = 1, max_length = 50)]
    pub representative_name: String,
    /// 상호.
    #[schema(min_length = 1, max_length = 200)]
    pub trade_name: String,
    /// 사업장 소재지(동·층·호까지).
    #[schema(min_length = 1, max_length = 300)]
    pub address: String,
    /// 첫 업태. 국세청이 맞다고 한 것만 남긴다.
    #[schema(max_length = 100)]
    pub sector: Option<String>,
    /// 첫 종목.
    #[schema(max_length = 100)]
    pub item: Option<String>,
    /// 법인등록번호 13자리. 영리법인의 번호(가운데 두 자리 81·85·86·87·88)면 있어야 한다. 개인사업자의 번호면 보지 않는다.
    #[schema(pattern = "^[0-9]{6}-?[0-9]{7}$")]
    pub corporate_registration_number: Option<String>,
    /// 올린 사업자등록증의 서류 id. 직접 적었으면 뺀다.
    #[schema(value_type = Option<uuid::Uuid>)]
    pub certificate_id: Option<DocumentId>,
    /// 대표를 대신하는 직원이면 낸다. 대표 본인이면 뺀다.
    pub delegated: Option<Delegation>,
    /// 국세청이 답하지 않아 받아 둔 나의 신청을 다른 번호로 고쳐 내는 것이면 그 신청의 id: 그 신청은 거둔다. 같은 번호로 고쳐 내면 빼도 그 신청이 바뀐다.
    #[schema(value_type = Option<uuid::Uuid>)]
    pub instead_of: Option<ClaimId>,
}

/// 대표를 대신하는 직원의 서류.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Delegation {
    /// 올린 위임장의 서류 id.
    #[schema(value_type = uuid::Uuid)]
    pub power_of_attorney_id: DocumentId,
    /// 올린 대표의 인감증명서의 서류 id.
    #[schema(value_type = uuid::Uuid)]
    pub seal_certificate_id: DocumentId,
}

/// 나의 신청 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Claim {
    /// 신청 id.
    #[schema(value_type = uuid::Uuid)]
    pub claim_id: ClaimId,
    /// 갈래.
    pub kind: Kind,
    /// 사무소나 회사의 이름. 바로 막힌 신청이면 null.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 상태.
    pub state: State,
    /// 직원이 확인하고 있는 것. `waiting` 일 때만 있다.
    #[schema(required = true)]
    pub being_checked: Option<BeingChecked>,
    /// 다음에 할 일. `refused` 일 때 있고, `waiting` 이면 등록증을 다시 찍어 바로 끝낼 수 있을 때만 있다(`retake_certificate`: 새 등록증으로 다시 신청한다).
    #[schema(required = true)]
    pub next_step: Option<NextStep>,
    /// 국세청 기록과 다른 칸. `next_step` 이 `check_values` 일 때만 있다. 앞의 셋(번호·개업일·대표자)이면 그 가운데 하나가 다르다.
    pub differing_fields: Vec<Field>,
    /// 참이면 국세청이 아직 답하지 않았다. 적은 값을 그대로 받아 두고 저절로 다시 물으며, 정해지면 알린다. 그동안 같은 번호로 다시 신청해 값을 고칠 수 있다.
    pub tax_office_silent: bool,
    /// 들어간 조직 id. `joined` 일 때만 있다.
    #[schema(required = true)]
    #[schema(value_type = Option<uuid::Uuid>)]
    pub organization_id: Option<OrganizationId>,
    /// 신청한 때.
    pub claimed_at: DateTime<Utc>,
    /// 정해진 때. 아직이면 null.
    #[schema(required = true)]
    pub decided_at: Option<DateTime<Utc>>,
}

impl From<Told> for Claim {
    fn from(told: Told) -> Self {
        let next_step = match (told.waits_for, told.refusal_reason) {
            (Some(WaitReason::Unconfirmed), _) => Some(NextStep::RetakeCertificate),
            (_, refused) => refused.map(RefusalReason::next_step),
        };
        let differing_fields = if next_step == Some(NextStep::CheckValues) {
            told.unconfirmed
        } else {
            Vec::new()
        };
        Self {
            claim_id: told.claim_id,
            kind: told.kind,
            name: told.name,
            state: told.state,
            being_checked: told.waits_for.map(WaitReason::being_checked),
            next_step,
            differing_fields,
            tax_office_silent: told.silent,
            organization_id: told.organization_id,
            claimed_at: told.claimed_at,
            decided_at: told.decided_at,
        }
    }
}

/// 맞지 않았던 서류만 바꿔 내기.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplacedPapers {
    /// 새로 올린 위임장의 서류 id.
    #[schema(value_type = Option<uuid::Uuid>)]
    pub power_of_attorney_id: Option<DocumentId>,
    /// 새로 올린 인감증명서의 서류 id.
    #[schema(value_type = Option<uuid::Uuid>)]
    pub seal_certificate_id: Option<DocumentId>,
}

/// 직원 목록의 거르기.
#[derive(Clone, Copy, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StaffClaimFilter {
    /// 상태. 없으면 `waiting`.
    #[param(inline)]
    pub state: Option<State>,
}

/// 직원이 보는 신청 한 줄. 주소와 이름은 싣지 않는다.
#[derive(Clone, Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct StaffClaimRow {
    /// 신청 id.
    #[schema(value_type = uuid::Uuid)]
    pub claim_id: ClaimId,
    /// 신청한 회원 id.
    #[schema(value_type = uuid::Uuid)]
    pub member_id: MemberId,
    /// 참이면 시험 회원의 신청이다. 본인인증 없이 신청했고, 출시일에 회원과 함께 지워진다.
    pub test_member: bool,
    /// 갈래.
    pub kind: Kind,
    /// 사무소나 회사의 이름.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 등록번호.
    #[schema(required = true)]
    pub registration_number: Option<String>,
    /// 상태.
    pub state: State,
    /// 기다리는 까닭. `waiting` 일 때만 있다.
    #[schema(required = true)]
    pub waits_for: Option<WaitReason>,
    /// 받지 않은 까닭. `refused` 일 때만 있다.
    #[schema(required = true)]
    pub refusal_reason: Option<RefusalReason>,
    /// 참이면 서류의 번호를 먼저 가려야 결정할 수 있다.
    pub masking_waits: bool,
    /// 신청한 때.
    pub claimed_at: DateTime<Utc>,
}

/// 직원이 연 신청 하나: 결정에 필요한 것 전부. 볼 때마다 감사 기록 하나를 남긴다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StaffClaim {
    /// 목록의 줄.
    #[serde(flatten)]
    pub row: StaffClaimRow,
    /// 신청한 회원의 이름. 회원 정보에 이름이 없으면 null.
    #[schema(required = true)]
    pub member_name: Option<String>,
    /// 국세청에 물은 값. 중개사무소의 신청이면 null.
    #[schema(required = true)]
    pub confirmed: Option<ConfirmedBusiness>,
    /// 이 신청이 들어가는(들어간) 이미 있는 사업자. 받으면 그 사업자의 매물 전체를 보고 고친다. 새로 생기는 사업자나 중개사무소의 신청이면 null.
    #[schema(required = true)]
    pub joins: Option<Organization>,
    /// 지금 이 사업자의 대표들과, 국세청에 다시 물은 답.
    pub representatives: Vec<EarlierRepresentative>,
    /// `named_in_building` 의 근거인 명부 사무소. 그 밖에는 null.
    #[schema(required = true)]
    pub roster_office: Option<RosterOffice>,
    /// 낸 서류의 id: 등록증, 위임장, 인감증명서. `GET /v1/staff/documents/{document_id}` 로 연다.
    #[schema(value_type = Vec<uuid::Uuid>)]
    pub document_ids: Vec<DocumentId>,
    /// 지금까지의 결정, 오래된 것부터.
    pub decisions: Vec<ClaimDecision>,
    /// 받지 않을 때 고를 수 있는 까닭. 기다리는 신청이 아니면 비어 있다.
    pub refusal_choices: Vec<RefusalChoice>,
    /// 지금 본 모습의 지문. 결정에 그대로 보낸다. 그 사이 바뀌었으면 409.
    pub fingerprint: String,
}

/// 받지 않는 까닭 하나와, 그때 회원에게 나가는 다음 할 일.
#[derive(Clone, Copy, Debug, Serialize, ToSchema)]
pub struct RefusalChoice {
    /// 까닭.
    pub reason: RefusalReason,
    /// 회원에게 나가는 다음 할 일.
    pub next_step: NextStep,
}

/// 신청의 값. `unconfirmed` 밖의 칸은 국세청이 맞다고 했다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ConfirmedBusiness {
    /// 개업일.
    pub opened_on: NaiveDate,
    /// 상호.
    pub trade_name: String,
    /// 업태. 국세청이 답했는데 맞다고 하지 않았으면 null.
    #[schema(required = true)]
    pub sector: Option<String>,
    /// 종목. 국세청이 답했는데 맞다고 하지 않았으면 null.
    #[schema(required = true)]
    pub item: Option<String>,
    /// 법인등록번호. 개인사업자면 null.
    #[schema(required = true)]
    pub corporate_registration_number: Option<String>,
    /// 국세청이 맞다고 하지 않은 칸. 등록증 사진에서 확인한다. 국세청이 아직 답하지 않은 신청이면 적은 칸 전부다.
    pub unconfirmed: Vec<Field>,
}

/// 앞에 있는 대표 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct EarlierRepresentative {
    /// 회원 id.
    #[schema(value_type = uuid::Uuid)]
    pub member_id: MemberId,
    /// 회원의 이름. 회원 정보에 이름이 없으면 null.
    #[schema(required = true)]
    pub member_name: Option<String>,
    /// 국세청의 답.
    pub still_represents: StillRepresents,
    /// 물은 때. 물을 수 없었으면 null.
    #[schema(required = true)]
    pub asked_at: Option<DateTime<Utc>>,
}

/// 같은 건물의 명부 사무소.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RosterOffice {
    /// 중개사무소 등록번호.
    pub registration_number: String,
    /// 동·층·호를 견줄 수 있었나. 거짓이면 한쪽에 없다.
    pub units_compared: bool,
}

/// 신청이 움직인 한 번.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ClaimDecision {
    /// 그 뒤의 상태.
    pub state: State,
    /// 기다리는 까닭.
    #[schema(required = true)]
    pub waits_for: Option<WaitReason>,
    /// 받지 않은 까닭.
    #[schema(required = true)]
    pub refusal_reason: Option<RefusalReason>,
    /// 정한 직원. 저절로 정해졌으면 null.
    #[schema(required = true)]
    pub decided_by_staff_id: Option<String>,
    /// 직원의 메모. 회원에게는 나가지 않는다.
    #[schema(required = true)]
    pub note: Option<String>,
    /// 정한 때.
    pub decided_at: DateTime<Utc>,
}

/// 직원의 결정. 기다리는 신청에 한 번 한다.
#[derive(Deserialize, ToSchema)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum StaffDecision {
    /// 받는다.
    Approve(Approval),
    /// 받지 않는다. 회원에게는 까닭에서 정해진 다음 할 일만 나간다.
    Refuse(RefusalOrder),
}

/// 신청을 받는다.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    /// 참이면 앞 대표들을 끝내고 받는다. 거짓이면 모두 대표로 둔다.
    pub end_earlier_representatives: bool,
    /// 앞 대표를 끝내는 까닭. 국세청이 모두 아니라고 했으면 뺄 수 있고, 하나라도 답이 없거나 물을 수 없으면 있어야 한다.
    pub end_reason: Option<EndReason>,
    /// 확인한 서류와 방법. 개인정보는 적지 않는다.
    #[schema(min_length = 1, max_length = 2000)]
    pub note: String,
    /// 본 모습의 지문.
    pub fingerprint: String,
}

/// 신청을 받지 않는다.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RefusalOrder {
    /// 까닭. 신청의 `refusal_choices` 가운데 하나다.
    pub reason: RefusalReason,
    /// 확인한 서류와 방법. 개인정보는 적지 않는다.
    #[schema(min_length = 1, max_length = 2000)]
    pub note: String,
    /// 본 모습의 지문.
    pub fingerprint: String,
}

/// 신청한다. 같은 곳의 기다리는 신청이 있으면 그 신청을 답한다. 아직 명부에 없는 번호의 중개사무소는 `checking` 으로 받아 두고, 명부에 오르면 저절로 정하고 알린다. 막힌 신청도 200 이고 `state` 가 `refused` 다(하루 실패 수에 센다). 국세청이 답하지 않으면 적은 값 그대로 `checking` 으로 받아 두고(`tax_office_silent`) 저절로 다시 묻는다.
#[utoipa::path(
    post,
    path = "/v1/me/claims",
    operation_id = "claimOrganization",
    request_body = NewClaim,
    responses(
        (status = 200, description = "신청과 지금 상태.", body = Claim),
        (status = 403, description = "code: not_verified 견줄 본인인증한 이름이 없다. 본인인증을 하고 다시 한다."),
        (status = 422, description = "code: corporate_number_missing 법인의 번호인데 법인등록번호가 없다. 그 밖에는 본문의 값이 모양에 맞지 않거나, 서류가 이 회원의 것이 아니다."),
        (status = 429, description = "code: too_many_failures 지난 하루 막힌 신청이 너무 많다, still_answering 앞의 신청에 답하는 중이다."),
        (status = 503, description = "명부가 답하지 않는다."),
    )
)]
pub(crate) async fn new(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Member>,
    Json(new): Json<NewClaim>,
) -> Answer<Json<Claim>> {
    let claim_id = file::file(&state, caller.member_id, &new).await?;
    told(&state, caller.member_id, claim_id).await
}

/// The claim `claim_id` of `member_id` as they see it.
async fn told(state: &AppState, member_id: MemberId, claim_id: ClaimId) -> Answer<Json<Claim>> {
    let mut reads = state.pool.acquire().await?;
    let told = store::told(&mut reads, member_id, Some(claim_id)).await?;
    Ok(Json(
        told.into_iter().next().ok_or(Reason::NoSuchClaim)?.into(),
    ))
}

/// 나의 신청들, 새것부터 20건.
#[utoipa::path(
    get,
    path = "/v1/me/claims",
    operation_id = "myClaims",
    responses((status = 200, description = "신청들.", body = [Claim]))
)]
pub(crate) async fn mine(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Member>,
) -> Answer<Json<Vec<Claim>>> {
    let mut reads = state.pool.acquire().await?;
    let told = store::told(&mut reads, caller.member_id, None).await?;
    Ok(Json(told.into_iter().map(Claim::from).collect()))
}

/// 아직 정해지지 않은 나의 신청을 거둔다. 적은 값은 지워지고, 나의 목록에 더는 없다.
#[utoipa::path(
    delete,
    path = "/v1/me/claims/{claim_id}",
    operation_id = "withdrawClaim",
    params(("claim_id" = Uuid, Path)),
    responses(
        (status = 204, description = "거뒀다."),
        (status = 404, description = "그런 신청이 없다."),
        (status = 409, description = "code: already_decided 이미 정해졌다. 다시 읽는다."),
    )
)]
pub(crate) async fn withdraw(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Member>,
    Path(claim_id): Path<ClaimId>,
) -> Answer<StatusCode> {
    file::withdraw(&state, caller.member_id, claim_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 맞지 않았던 위임장이나 인감증명서만 바꿔 다시 낸다. 직원 확인으로 돌아간다.
#[utoipa::path(
    post,
    path = "/v1/me/claims/{claim_id}/papers",
    operation_id = "replaceClaimPapers",
    params(("claim_id" = Uuid, Path)),
    request_body = ReplacedPapers,
    responses(
        (status = 200, description = "신청과 지금 상태.", body = Claim),
        (status = 404, description = "그런 신청이 없다."),
        (status = 409, description = "서류를 바꿔 낼 수 있는 신청이 아니다."),
        (status = 422, description = "바꿀 서류가 없거나 이 회원의 것이 아니다."),
    )
)]
pub(crate) async fn replace_papers(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Member>,
    Path(claim_id): Path<ClaimId>,
    Json(papers): Json<ReplacedPapers>,
) -> Answer<Json<Claim>> {
    let member_id = caller.member_id;
    let mut tx = state.pool.begin().await?;
    places::hold(&mut tx, member_id).await?;
    let claim = store::one(&mut tx, claim_id)
        .await?
        .filter(|claim| claim.member_id == member_id)
        .ok_or(Reason::NoSuchClaim)?;
    let replaceable = rules::replaceable(claim.state, claim.refusal_reason);
    if replaceable == (false, false) {
        return Err(Reason::PapersNotReplaceable.into());
    }
    let (power_of_attorney_id, seal_certificate_id) =
        (papers.power_of_attorney_id, papers.seal_certificate_id);
    if replaceable
        != (
            power_of_attorney_id.is_some(),
            seal_certificate_id.is_some(),
        )
    {
        return Err(Reason::ValuesInvalid.into());
    }
    let given: Vec<(DocumentId, document::Kind)> = power_of_attorney_id
        .map(|id| (id, document::Kind::PowerOfAttorney))
        .into_iter()
        .chain(seal_certificate_id.map(|id| (id, document::Kind::SealCertificate)))
        .collect();
    if !document::store::theirs(&mut tx, member_id, &given).await? {
        return Err(Reason::PaperNotTheirs.into());
    }
    // They claimed it again since, and that one waits or stands.
    let number = &claim.registration_number;
    if store::standing(&mut tx, member_id, claim.kind, number)
        .await?
        .is_some()
    {
        return Err(Reason::PapersNotReplaceable.into());
    }
    store::replace_papers(&mut tx, claim_id, power_of_attorney_id, seal_certificate_id).await?;
    let to = Move::Wait(WaitReason::Delegated);
    store::decide(
        &mut tx,
        claim_id,
        to,
        &Basis::default(),
        By::Member(member_id),
    )
    .await?;
    commit(tx).await?;
    told(&state, member_id, claim_id).await
}

/// 직원이 신청들을 본다. 기다리는 것은 오래된 것부터, 그 밖은 새것부터.
#[utoipa::path(
    get,
    path = "/v1/staff/claims",
    operation_id = "staffClaims",
    params(StaffClaimFilter, PageQuery),
    responses((status = 200, description = "신청 한 쪽.", body = Page<StaffClaimRow>))
)]
pub(crate) async fn staff_list(
    Extracted(state): Extracted<AppState>,
    _: Caller<Staff>,
    Query(filter): Query<StaffClaimFilter>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<StaffClaimRow>>> {
    let mut reads = state.pool.acquire().await?;
    let shown = filter.state.unwrap_or(State::Waiting);
    let rows = staff::list(&mut reads, shown, page.after()?, page.read()).await?;
    Ok(Json(page.page(rows, |row| row.claim_id)))
}

/// The claim `claim_id` as staff see it.
async fn opened(state: &AppState, claim_id: ClaimId) -> Answer<Json<StaffClaim>> {
    let mut reads = state.pool.acquire().await?;
    let mut claim = staff::one(&mut reads, claim_id).await?;
    drop(reads);
    let earlier = claim.representatives.iter().map(|one| one.member_id);
    let whose: BTreeSet<MemberId> = earlier.chain([claim.row.member_id]).collect();
    let names = names(&state.pool, state.vault.as_ref(), whose).await?;
    claim.member_name = names.get(&claim.row.member_id).cloned();
    for one in &mut claim.representatives {
        one.member_name = names.get(&one.member_id).cloned();
    }
    Ok(Json(claim))
}

/// 직원이 신청 하나를 연다.
#[utoipa::path(
    get,
    path = "/v1/staff/claims/{claim_id}",
    operation_id = "staffClaim",
    params(("claim_id" = Uuid, Path)),
    responses(
        (status = 200, description = "신청.", body = StaffClaim),
        (status = 404, description = "그런 신청이 없거나 회원이 탈퇴했다."),
    )
)]
pub(crate) async fn staff_one(
    Extracted(state): Extracted<AppState>,
    _: Caller<Staff>,
    Path(claim_id): Path<ClaimId>,
) -> Answer<Json<StaffClaim>> {
    opened(&state, claim_id).await
}

/// 앞 대표들이 여전히 대표인지 국세청에 다시 묻는다.
#[utoipa::path(
    post,
    path = "/v1/staff/claims/{claim_id}/ask-representatives",
    operation_id = "staffAskRepresentatives",
    params(("claim_id" = Uuid, Path)),
    responses(
        (status = 200, description = "새 답이 든 신청.", body = StaffClaim),
        (status = 404, description = "그런 신청이 없거나 회원이 탈퇴했다."),
        (status = 409, description = "기다리는 신청이 아니다."),
    )
)]
pub(crate) async fn staff_ask(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Staff>,
    Path(claim_id): Path<ClaimId>,
) -> Answer<Json<StaffClaim>> {
    staff::ask_again(&state, &caller.staff_id, claim_id).await?;
    opened(&state, claim_id).await
}

/// 직원이 기다리는 신청을 정한다. 회원과, 끝난 앞 대표에게 알림이 간다.
#[utoipa::path(
    post,
    path = "/v1/staff/claims/{claim_id}",
    operation_id = "staffDecideClaim",
    params(("claim_id" = Uuid, Path)),
    request_body = StaffDecision,
    responses(
        (status = 200, description = "정한 뒤의 신청.", body = StaffClaim),
        (status = 404, description = "그런 신청이 없거나 회원이 탈퇴했다."),
        (status = 409, description = "code: changed 본 뒤에 바뀌었다(다시 연다), not_waiting 이미 정해졌다, masking_waits 서류의 번호를 먼저 가린다, in_other_kind 회원이 그 사이 다른 갈래의 조직에 들어갔다, organization_not_open 폐업했다, member_suspended 회원의 이용이 정지됐다."),
        (status = 422, description = "code: evidence_invalid 메모가 비었거나 길다, certificate_missing 국세청이 답하지 않은 신청인데 등록증이 없다, end_reason_missing 국세청이 아니라고 하지 않은 앞 대표를 끝내는 까닭이 없다, values_invalid 이 신청에 고를 수 없는 까닭이다."),
    )
)]
pub(crate) async fn staff_decide(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Staff>,
    Path(claim_id): Path<ClaimId>,
    Json(decision): Json<StaffDecision>,
) -> Answer<Json<StaffClaim>> {
    staff::decide(&state, &caller.staff_id, claim_id, &decision).await?;
    opened(&state, claim_id).await
}
