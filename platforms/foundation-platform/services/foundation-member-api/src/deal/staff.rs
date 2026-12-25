//! The routes of the agents: the open requests, one of them, its member's contact, the listings to send, and what is done.
//!
//! A `deal_staff` role reads; only a `deal_agents` role writes, for an agent of the brokerage alone may
//! offer a listing.

use axum::{extract::State, http::HeaderMap};
use chrono::{DateTime, NaiveDate, Utc};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{Caller, Json, Page, PageQuery, Path, Query, Staff};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{
    http::{key, named, opened, sealed},
    rules,
    store::{self, DealCandidate, DealMatch, Listed, OtherDealRequest, StaffDealRow, Step},
    Actor, Again, Card, Conditions, EndReason, HandledBy, Purpose, Said, Status, Words,
};
use crate::{
    refusal::Reason,
    staff::{evidence, looked},
    vault::Vault,
    Answer, AppState,
};

/// The most steps shown of a request.
const MOST_STEPS: i64 = 200;
/// How many memos are opened at once.
const OPENED_AT_ONCE: usize = 10;

/// 어떤 의뢰들을 볼까.
#[derive(Clone, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct StaffDealQuery {
    /// 이 상태인 것. 없으면 끝나지 않은 것 모두.
    #[param(inline)]
    status: Option<Status>,
    /// 이 시군구(5자리)에서 찾는 것. 어디든 좋다는 의뢰도 들어간다.
    region: Option<String>,
    /// 누가 맡은 것. 없으면 모두.
    #[param(inline)]
    assigned: Option<Assigned>,
}

/// 누가 맡은 의뢰인가.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum Assigned {
    /// 내가 맡은 것.
    Me,
    /// 맡은 사람이 없는 것.
    Nobody,
}

/// 어떤 매물들을 볼까.
#[derive(Clone, Copy, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct CandidateQuery {
    /// 의뢰의 조건에 얼마나 맞는 것. 없으면 모두 맞는 것.
    #[serde(default, rename = "match")]
    #[param(inline, required = false)]
    fits: DealMatch,
    /// 이쪽이 맡은 매물만. 없으면 모두.
    #[param(inline)]
    handled_by: Option<HandledBy>,
}

/// 담당자가 보는 의뢰 하나.
// No `Debug`: it holds the member's words and the agents' memos.
#[derive(Serialize, ToSchema)]
pub struct StaffDealRequest {
    /// 사람이 부르는 의뢰 번호.
    pub number: i64,
    /// 의뢰.
    pub request_id: Uuid,
    /// 판. 일을 적을 때 `If-Match` 로 보낸다.
    pub version: i32,
    /// 회원과의 대화(`GET /v1/staff/conversations/{conversation_id}/messages`).
    pub conversation_id: Uuid,
    /// 의뢰한 회원의 id.
    pub member_id: Uuid,
    /// 정지된 회원이다. 매물을 새로 보낼 수 없다.
    pub suspended: bool,
    /// 회원이 다시 동의해야 이어지는 의뢰면 그 까닭. 그동안 회원이 한 말과 메모와 연락처는 닫히고, 매물을 보낼 수 없다.
    #[schema(required = true)]
    pub must_agree_again: Option<Again>,
    /// 무엇에 쓸 곳인가.
    pub purpose: Purpose,
    /// 조건.
    pub conditions: Conditions,
    /// 회원이 담당자에게 한 말. 회원이 다시 동의해야 하거나(`must_agree_again`) 동의를 거두었으면 null.
    #[schema(required = true)]
    pub note: Option<String>,
    /// 지금 상태.
    pub status: Status,
    /// 끝난 까닭. 끝났을 때만.
    #[schema(required = true)]
    pub end_reason: Option<EndReason>,
    /// 회원이 본 요율: 거래금액의 몇 퍼센트인가.
    pub fee_percent: f64,
    /// 맡은 직원의 id.
    #[schema(required = true)]
    pub assigned_to: Option<String>,
    /// 다음에 연락할 날.
    #[schema(required = true)]
    pub next_contact_on: Option<NaiveDate>,
    /// 같은 회원의 다른 열린 의뢰들. 같은 담당자가 맡는다.
    pub other_requests: Vec<OtherDealRequest>,
    /// 보낸 매물과 회원이 중개를 맡긴 매물들, 새것부터.
    pub listings: Vec<StaffDealListing>,
    /// 있었던 일, 새것부터 200개까지.
    pub steps: Vec<DealStep>,
    /// 의뢰한 때.
    pub created_at: DateTime<Utc>,
    /// 끝난 때.
    #[schema(required = true)]
    pub ended_at: Option<DateTime<Utc>>,
}

/// 보낸 매물 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
#[allow(clippy::struct_excessive_bools)]
pub struct StaffDealListing {
    /// 매물.
    pub listing_id: Uuid,
    /// 카드. 회원이 지금 볼 수 없으면 null.
    #[schema(required = true)]
    pub card: Option<Card>,
    /// 거두지 않았다.
    pub sent: bool,
    /// 회원이 스스로 찾아 중개를 맡겼다. 담당자가 보낸 것이 아니라 거둘 수 없다.
    pub by_member: bool,
    /// 파는 분이 중개법인의 연락을 받지 않는다. 번호도 대화도 막히고, 회원이 직접 연락할 수만 있다.
    pub direct_only: bool,
    /// 보냈거나 맡긴 때.
    pub sent_at: DateTime<Utc>,
    /// 회원이 봤다.
    pub seen: bool,
    /// 회원의 답.
    #[schema(required = true)]
    pub answer: Option<Said>,
    /// 답한 때.
    #[schema(required = true)]
    pub answered_at: Option<DateTime<Utc>>,
}

/// 의뢰에 있었던 일 하나.
// No `Debug`: a memo may name a person.
#[derive(Serialize, ToSchema)]
pub struct DealStep {
    /// 무엇: asked 의뢰함, changed 조건을 고침, assigned 맡음(`detail.to`), called 전화함(`detail.reached`), sent 보냄, unsent 거둠, answered 답함(`detail.answer`, 중개를 맡겼으면 그때 본 `detail.fee_percent`), `seller_refused` 맡긴 매물의 파는 분이 중개법인의 연락을 그만 받기로 함, `next_contact` 다음에 연락할 날(`detail.on`), memo 메모, agreed 다시 동의함, ended 끝남(`detail.reason`).
    #[schema(
        pattern = "^(asked|changed|assigned|called|sent|unsent|answered|next_contact|memo|agreed|ended)$"
    )]
    pub kind: String,
    /// 누가: `member`, `system`, 아니면 직원의 id(`assigned_to` 와 같은 값).
    pub actor: String,
    /// 어느 매물.
    #[schema(required = true)]
    pub listing_id: Option<Uuid>,
    /// 자세한 것.
    pub detail: Value,
    /// 메모, 또는 그때 회원이 담당자에게 한 말. `note` 와 같은 때 null.
    #[schema(required = true)]
    pub words: Option<String>,
    /// 때.
    pub recorded_at: DateTime<Utc>,
}

/// 한 사람의 연락처.
// No `Debug`: a person's name and phone.
#[derive(Serialize, ToSchema)]
pub struct DealContact {
    /// 이름.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 휴대폰 번호.
    #[schema(required = true)]
    pub phone: Option<String>,
}

/// 담당자가 한 일.
// No `Debug`: a memo may name a person.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewDealStep {
    /// 무엇을 했나.
    pub what: DealWork,
    /// 메모. 어느 일에나 붙일 수 있고, 회원에게 보이지 않는다.
    #[schema(min_length = 1, max_length = 2000)]
    pub memo: Option<String>,
}

/// 담당자가 하는 일.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DealWork {
    /// 내가 맡는다. 같은 회원의 열린 의뢰가 모두 온다. 다른 담당자의 것도 넘겨받는다.
    Assigned {},
    /// 전화했다.
    Called {
        /// 통화했나.
        reached: bool,
    },
    /// 보낸 매물을 거둔다.
    Unsent {
        /// 매물.
        listing_id: Uuid,
    },
    /// 다음에 연락할 날을 적는다.
    NextContact {
        /// 내일부터의 날. null 이면 지운다.
        on: Option<NaiveDate>,
    },
    /// 메모만 남긴다. `memo` 가 꼭 있어야 한다.
    Memo {},
    /// 끝낸다.
    Ended {
        /// 까닭. 연락이 안 되어 끝내려면 서로 다른 날 세 번 걸어 본 뒤여야 한다.
        reason: DealClosing,
    },
}

/// 담당자가 의뢰를 끝내는 까닭.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DealClosing {
    /// 거래됨.
    Traded,
    /// 다른 곳에서 거래됨.
    TradedElsewhere,
    /// 회원이 그만두겠다고 함.
    Withdrawn,
    /// 연락이 되지 않음.
    Unreachable,
}

impl From<DealClosing> for EndReason {
    fn from(closing: DealClosing) -> Self {
        match closing {
            DealClosing::Traded => Self::Traded,
            DealClosing::TradedElsewhere => Self::TradedElsewhere,
            DealClosing::Withdrawn => Self::Withdrawn,
            DealClosing::Unreachable => Self::Unreachable,
        }
    }
}

/// 매물 보내기.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DealSend {
    /// 보낼 매물.
    pub listing_id: Uuid,
}

/// 의뢰의 목록. 이름과 연락처는 없다. 연락할 날이 된 것, 오래 기다린 것, 연락할 날이 아직인 것의 차례다.
#[utoipa::path(
    get,
    path = "/v1/staff/deal-requests",
    operation_id = "staffDealRequests",
    params(StaffDealQuery, PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<StaffDealRow>))
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Query(which): Query<StaffDealQuery>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<StaffDealRow>>> {
    let listed = Listed {
        status: which.status,
        region: which.region.as_deref(),
        assigned_to: which.assigned.map(|assigned| match assigned {
            Assigned::Me => Some(&*caller.staff_id),
            Assigned::Nobody => None,
        }),
        after: page.after_as(|token| {
            let (place, request_id) = token.split_once('.')?;
            Some((place.to_owned(), Uuid::try_parse(request_id).ok()?))
        })?,
    };
    let mut reads = state.pool.acquire().await?;
    let rows = store::list(&mut reads, &listed, page.read()).await?;
    Ok(Json(page.page(rows, |row| {
        format!("{}.{}", row.place, row.request_id)
    })))
}

/// The request `request_id` with its words opened, on record as read by `staff`: every answer that shows them comes from here.
async fn whole(state: &AppState, staff: &str, request_id: Uuid) -> Answer<StaffDealRequest> {
    let mut reads = state.pool.acquire().await?;
    let row = store::one(&mut reads, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?;
    let sent = store::sent(&mut reads, request_id, false).await?;
    let steps = store::steps(&mut reads, request_id, MOST_STEPS).await?;
    let other_requests = store::others(&mut reads, row.member_id, request_id).await?;
    let disclosed = row.disclosed();
    // Opening asks S3 and KMS: no connection waits with it.
    drop(reads);
    let vault = state.vault.as_ref();
    // Gathered first: a stream of a closure over borrowed steps is not `Send` to the compiler.
    let opening: Vec<_> = steps
        .into_iter()
        .map(|step| async move {
            let words = Words {
                step_id: step.step_id,
                sealed: step.words.filter(|_| disclosed),
            };
            anyhow::Ok(DealStep {
                kind: step.kind,
                actor: match step.actor.strip_prefix("staff:") {
                    Some(staff_id) => staff_id.to_owned(),
                    None => step.actor,
                },
                listing_id: step.listing_id,
                detail: step.detail,
                words: opened(vault, row.member_id, &words).await?,
                recorded_at: step.recorded_at,
            })
        })
        .collect();
    let steps = stream::iter(opening)
        .buffered(OPENED_AT_ONCE)
        .try_collect()
        .await?;
    let note = if disclosed {
        opened(vault, row.member_id, &row.words()).await?
    } else {
        None
    };
    looked(
        &state.pool,
        staff,
        "staff.deal_request_read",
        &request_id.to_string(),
        &json!({ "member_id": row.member_id }),
    )
    .await?;
    Ok(StaffDealRequest {
        number: row.number,
        request_id,
        version: row.version,
        conversation_id: row.conversation_id,
        member_id: row.member_id,
        suspended: row.suspended,
        must_agree_again: row.must_agree_again(),
        purpose: row.purpose,
        note,
        conditions: row.conditions.0,
        status: row.status,
        end_reason: row.end_reason,
        fee_percent: row.fee_percent,
        assigned_to: row.assigned_to,
        next_contact_on: row.next_contact_on,
        other_requests,
        listings: sent
            .into_iter()
            .map(|sent| StaffDealListing {
                listing_id: sent.listing_id,
                card: sent.card.map(|card| card.0),
                sent: sent.sent,
                by_member: sent.by_member,
                direct_only: sent.direct_only,
                sent_at: sent.sent_at,
                seen: sent.seen,
                answer: sent.answer,
                answered_at: sent.answered_at,
            })
            .collect(),
        steps,
        created_at: row.created_at,
        ended_at: row.ended_at,
    })
}

/// 의뢰 하나: 조건, 회원이 한 말, 보낸 매물과 답, 있었던 일. 이름과 연락처는 없다. 열 때마다 감사 기록이 남는다.
#[utoipa::path(
    get,
    path = "/v1/staff/deal-requests/{request_id}",
    operation_id = "staffDealRequest",
    params(("request_id" = Uuid, Path, description = "의뢰.")),
    responses(
        (status = 200, description = "의뢰.", body = StaffDealRequest),
        (status = 404, description = "그런 의뢰가 없다."),
    )
)]
pub(crate) async fn one(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(request_id): Path<Uuid>,
) -> Answer<Json<StaffDealRequest>> {
    Ok(Json(whole(&state, &caller.staff_id, request_id).await?))
}

/// What the sealed `contact` of `member_id` says.
pub(super) async fn told(
    vault: &dyn Vault,
    member_id: Uuid,
    contact: store::Contact,
) -> anyhow::Result<DealContact> {
    let open = |column: &'static str, value: Option<Vec<u8>>| async move {
        match value {
            Some(value) => vault
                .open(member_id, column, contact.contact_id, &value)
                .await
                .map(Some),
            None => Ok(None),
        }
    };
    Ok(DealContact {
        name: open("name", contact.name).await?,
        phone: open("phone", contact.phone).await?,
    })
}

/// 의뢰한 회원의 이름과 휴대폰 번호. 열린 의뢰만 되고, 볼 때마다 감사 기록이 남는다.
#[utoipa::path(
    post,
    path = "/v1/staff/deal-requests/{request_id}/contact",
    operation_id = "staffDealContact",
    params(("request_id" = Uuid, Path, description = "의뢰.")),
    responses(
        (status = 200, description = "연락처.", body = DealContact),
        (status = 403, description = "회원이 아직 다시 동의하지 않았다(`consent_required`: 까닭은 의뢰의 `must_agree_again`)."),
        (status = 404, description = "그런 의뢰가 없다."),
        (status = 409, description = "끝난 의뢰다(`request_ended`)."),
    )
)]
pub(crate) async fn contact(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(request_id): Path<Uuid>,
) -> Answer<Json<DealContact>> {
    let mut reads = state.pool.acquire().await?;
    let row = store::one(&mut reads, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?;
    if !row.open() {
        return Err(Reason::DealEnded.into());
    }
    if !row.disclosed() {
        return Err(Reason::ConsentRequired.into());
    }
    let sealed = store::contact(&mut reads, row.member_id)
        .await?
        .ok_or(Reason::NoSuchMember)?;
    drop(reads);
    let contact = told(state.vault.as_ref(), row.member_id, sealed).await?;
    looked(
        &state.pool,
        &caller.staff_id,
        "staff.deal_contact",
        &request_id.to_string(),
        &json!({ "member_id": row.member_id }),
    )
    .await?;
    Ok(Json(contact))
}

/// 이 의뢰에 보낼 수 있는 매매 매물들, 새것부터: 중개법인이 맡은 매물(비공개 포함)과 직거래 매물(비공개 제외).
#[utoipa::path(
    get,
    path = "/v1/staff/deal-requests/{request_id}/listings",
    operation_id = "staffDealCandidates",
    params(("request_id" = Uuid, Path, description = "의뢰."), CandidateQuery, PageQuery),
    responses(
        (status = 200, description = "한 쪽.", body = Page<DealCandidate>),
        (status = 404, description = "그런 의뢰가 없다."),
    )
)]
pub(crate) async fn candidates(
    State(state): State<AppState>,
    _: Caller<Staff>,
    Path(request_id): Path<Uuid>,
    Query(CandidateQuery { fits, handled_by }): Query<CandidateQuery>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<DealCandidate>>> {
    let after = page.after()?;
    let mut reads = state.pool.acquire().await?;
    store::one(&mut reads, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?;
    let rows = store::candidates(
        &mut reads,
        request_id,
        (fits, handled_by),
        after,
        page.read(),
    )
    .await?;
    Ok(Json(page.page(rows, |row| row.listing_id)))
}

/// 매물을 회원에게 보낸다. 전체 공개되지 않은 매물도 이 의뢰가 열려 있는 동안 이 회원에게만 열린다. 이미 보낸 것이면 아무 일도 없다.
#[utoipa::path(
    post,
    path = "/v1/staff/deal-requests/{request_id}/sends",
    operation_id = "sendDealListing",
    params(
        ("request_id" = Uuid, Path, description = "의뢰."),
        ("Idempotency-Key" = Uuid, Header, description = "화면이 만든 UUID. 같은 값으로 다시 보내면 한 번만 보낸다."),
    ),
    request_body = DealSend,
    responses(
        (status = 200, description = "보낸 뒤의 의뢰.", body = StaffDealRequest),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 403, description = "회원이 아직 다시 동의하지 않았다(`consent_required`: 까닭은 의뢰의 `must_agree_again`)."),
        (status = 404, description = "그런 의뢰가 없다."),
        (status = 409, description = "끝난 의뢰거나(`request_ended`), 지금 보낼 수 없는 매물이거나(`not_offered`), 정지된 회원이다(`member_suspended`)."),
    )
)]
pub(crate) async fn send(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(request_id): Path<Uuid>,
    headers: HeaderMap,
    Json(DealSend { listing_id }): Json<DealSend>,
) -> Answer<Json<StaffDealRequest>> {
    let idempotency_key = key(&headers)?;
    let mut tx = state.pool.begin().await?;
    let row = store::one_to_write(&mut tx, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?;
    if !store::taken(&mut tx, request_id, idempotency_key).await? {
        if !row.open() {
            return Err(Reason::DealEnded.into());
        }
        if row.must_agree_again().is_some() {
            return Err(Reason::ConsentRequired.into());
        }
        if row.suspended {
            return Err(Reason::MemberSuspended.into());
        }
        if store::offered(&mut tx, listing_id).await?.is_none() {
            return Err(Reason::NotOffered.into());
        }
        if store::send(&mut tx, request_id, listing_id).await? {
            let step = Step {
                listing_id: Some(listing_id),
                idempotency_key: Some(idempotency_key),
                ..Step::of("sent", Actor::Staff(&caller.staff_id))
            };
            store::record(&mut tx, request_id, &step).await?;
            store::tell_member(&mut tx, "deal_listing_sent", request_id).await?;
        }
    }
    tx.commit().await?;
    Ok(Json(whole(&state, &caller.staff_id, request_id).await?))
}

/// 담당자가 한 일을 적는다: 맡음, 전화, 거둠, 다음에 연락할 날, 메모, 끝냄.
#[utoipa::path(
    post,
    path = "/v1/staff/deal-requests/{request_id}/steps",
    operation_id = "recordDealStep",
    params(
        ("request_id" = Uuid, Path, description = "의뢰."),
        ("If-Match" = String, Header, description = "담당자가 본 의뢰의 판, `\"<version>\"`."),
        ("Idempotency-Key" = Uuid, Header, description = "화면이 만든 UUID. 같은 값으로 다시 보내면 한 번만 적는다."),
    ),
    request_body = NewDealStep,
    responses(
        (status = 200, description = "적은 뒤의 의뢰.", body = StaffDealRequest),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 404, description = "그런 의뢰가 없다."),
        (status = 409, description = "끝난 의뢰거나(`request_ended`), 보낸 매물이 아니거나(`not_offered`), 아직 서로 다른 날 세 번 걸지 않았다(`called_too_few`)."),
        (status = 412, description = "그 사이 의뢰가 바뀌었다(`version_changed`)."),
        (status = 422, description = "메모나 날이 맞지 않다."),
        (status = 428, description = "`If-Match` 가 없다."),
    )
)]
pub(crate) async fn step(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(request_id): Path<Uuid>,
    headers: HeaderMap,
    Json(new): Json<NewDealStep>,
) -> Answer<Json<StaffDealRequest>> {
    let (version, idempotency_key) = (named(&headers)?, key(&headers)?);
    let memo = new
        .memo
        .as_deref()
        .map(|memo| evidence(memo).ok_or(Reason::EvidenceInvalid))
        .transpose()?;
    if matches!(new.what, DealWork::Memo {}) && memo.is_none() {
        return Err(Reason::EvidenceInvalid.into());
    }
    // Whose key it is sealed with; the words are sealed before anything is held.
    let mut reads = state.pool.acquire().await?;
    let member_id = store::one(&mut reads, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?
        .member_id;
    drop(reads);
    let words = sealed(state.vault.as_ref(), member_id, memo).await?;

    let mut tx = state.pool.begin().await?;
    let row = store::one_to_write(&mut tx, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?;
    if !store::taken(&mut tx, request_id, idempotency_key).await? {
        if !row.open() {
            return Err(Reason::DealEnded.into());
        }
        if row.version != version {
            return Err(Reason::VersionChanged.into());
        }
        take(
            &mut tx,
            &row,
            &caller.staff_id,
            (new.what, idempotency_key),
            &words,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(whole(&state, &caller.staff_id, request_id).await?))
}

/// Does `what`, asked with `key`, to the open request `row`, for the staff member `agent`.
async fn take(
    tx: &mut sqlx::PgConnection,
    row: &store::Row,
    agent: &str,
    (what, key): (DealWork, Uuid),
    words: &Words,
) -> Answer<()> {
    let request_id = row.request_id;
    let actor = Actor::Staff(agent);
    let step = |kind| Step {
        words: Some(words),
        idempotency_key: Some(key),
        ..Step::of(kind, actor)
    };
    // What moves more than the one request keeps its memo as a step of its own.
    let memo = Step {
        words: Some(words),
        ..Step::of("memo", actor)
    };
    match what {
        DealWork::Assigned {} => {
            if words.sealed.is_some() {
                store::record(tx, request_id, &memo).await?;
            }
            store::assign(tx, row.member_id, agent, actor, Some((request_id, key))).await?;
        }
        DealWork::Called { reached } => {
            let called = Step {
                detail: json!({ "reached": reached }),
                ..step("called")
            };
            store::record(tx, request_id, &called).await?;
        }
        DealWork::Unsent { listing_id } => {
            if !store::unsend(tx, request_id, listing_id).await? {
                return Err(Reason::NotOffered.into());
            }
            let unsent = Step {
                listing_id: Some(listing_id),
                ..step("unsent")
            };
            store::record(tx, request_id, &unsent).await?;
        }
        DealWork::NextContact { on } => {
            if let Some(day) = on {
                if !store::to_come(tx, day).await? {
                    return Err(Reason::ValuesInvalid.into());
                }
            }
            store::plan(tx, request_id, on).await?;
            let planned = Step {
                detail: json!({ "on": on }),
                ..step("next_contact")
            };
            store::record(tx, request_id, &planned).await?;
        }
        DealWork::Memo {} => store::record(tx, request_id, &step("memo")).await?,
        DealWork::Ended { reason } => {
            if matches!(reason, DealClosing::Unreachable)
                && store::days_called_in_vain(tx, request_id).await? < rules::DAYS_CALLED
            {
                return Err(Reason::CalledTooFew.into());
            }
            if words.sealed.is_some() {
                store::record(tx, request_id, &memo).await?;
            }
            let only = Some((request_id, Some(key)));
            store::end(tx, row.member_id, only, actor, reason.into()).await?;
        }
    }
    Ok(())
}
