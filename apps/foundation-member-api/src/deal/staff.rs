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
    office::{self, StaffDealProposal},
    rules,
    store::{
        self, DealCandidate, DealMatch, Listed, ListingUnderContract, OtherDealRequest,
        StaffDealRow, Step,
    },
    Actor, Again, Card, Conditions, DealContract, EndReason, HandledBy, Purpose, Said, Side,
    Status, Words,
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
    /// 사는 의뢰만, 또는 파는 의뢰만. 없으면 모두.
    #[param(inline)]
    side: Option<Side>,
    /// 이 시군구(5자리)에서 찾거나 파는 것. 어디든 좋다는 의뢰와 어디인지 아직 모르는 의뢰도 들어간다.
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
    /// 쉬는 의뢰다: 아직 찾는지 물었는데 오래 답이 없다. 회원이 답할 때까지 목록에 없고, 담당자가 하는 일을 받지 않는다.
    pub resting: bool,
    /// 회원이 다시 동의해야 이어지는 의뢰면 그 까닭. 그동안 회원이 한 말과 메모와 연락처는 닫히고, 매물을 보낼 수 없다.
    #[schema(required = true)]
    pub must_agree_again: Option<Again>,
    /// 사는 의뢰인가 파는 의뢰인가.
    pub side: Side,
    /// 무엇을 하려고 하는 의뢰인가.
    pub purpose: Purpose,
    /// 조건.
    pub conditions: Conditions,
    /// 파는 매물. 사는 의뢰거나 아직 올린 매물이 없으면 null.
    #[schema(required = true)]
    pub listing_id: Option<Uuid>,
    /// 파는 매물의 카드. 지금 나와 있지 않으면 null.
    #[schema(required = true)]
    pub listing: Option<Card>,
    /// 파는 매물의 판. 계약을 적거나 매물을 돌려줄 때 매물 서비스에 `If-Match` 로 보낸다.
    #[schema(required = true)]
    pub listing_version: Option<i32>,
    /// 파는 매물의 중개 계약. 아직 쓰지 않았거나, 매물이 돌아갔으면 null. 의뢰가 끝나도 계약은 끝나는 날까지 간다.
    #[schema(required = true)]
    pub contract: Option<DealContract>,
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
    /// 잔금을 치를 날. 계약했을 때만(`settling`).
    #[schema(required = true)]
    pub settle_on: Option<NaiveDate>,
    /// 같은 회원의 다른 열린 의뢰들. 같은 담당자가 맡는다.
    pub other_requests: Vec<OtherDealRequest>,
    /// 보낸 매물과 회원이 중개를 맡긴 매물들, 새것부터.
    pub listings: Vec<StaffDealListing>,
    /// 이름과 연락처를 빼고 알린 지역 중개사무소의 수.
    pub offices_told: i64,
    /// 알린 사무소들이 제안한 매물, 새것부터. 담당자가 보내야 회원에게 간다.
    pub proposals: Vec<StaffDealProposal>,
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
    /// 무엇: asked 의뢰함, changed 조건을 고침, confirmed 아직 찾는다고 답함, assigned 맡음(`detail.to`), unassigned 맡은 사람을 비움(`detail.from`), called 전화함(`detail.reached`), sent 보냄, unsent 거둠, answered 답함(`detail.answer`, 중개를 맡겼으면 그때 본 `detail.fee_percent`), `seller_refused` 맡긴 매물의 파는 분이 중개법인의 연락을 그만 받기로 함, listed 맡은 곳을 매물로 올림, `offices_told` 지역 중개사에게 알림(`detail.offices`: 이번에 새로 알린 사무소의 수), contracted 매수자와 중개 계약함(`detail.starts_on`, `detail.ends_on`), `sale_signed` 매매 계약함(`detail.signed_on`, `detail.settle_on`), `sale_broken` 매매 계약이 깨짐, `next_contact` 다음에 연락할 날(`detail.on`), memo 메모, agreed 다시 동의함, ended 끝남(`detail.reason`).
    #[schema(
        pattern = "^(asked|changed|confirmed|assigned|unassigned|called|sent|unsent|answered|seller_refused|listed|offices_told|contracted|sale_signed|sale_broken|next_contact|memo|agreed|ended)$"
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
    /// 주소로 맡긴 곳을 중개법인의 매물로 올렸다. 파는 의뢰만. 다시 적으면 새 매물이 맞다.
    Listed {
        /// 올린 매물.
        listing_id: Uuid,
    },
    /// 활동지역이 의뢰의 지역과 겹치는 중개사무소에 이름과 연락처를 빼고 알린다. 사는 의뢰만. 이미 알린 사무소에는 다시 가지 않는다. 몇 곳에 새로 알렸는지는 `detail.offices` 이고, 0 이면 알릴 곳이 없었다.
    OfficesTold {},
    /// 매수자와 중개 계약서를 썼다. 사는 의뢰만. 매도자의 계약은 매물에 적는다.
    Contracted {
        /// 시작일.
        starts_on: NaiveDate,
        /// 끝나는 날.
        ends_on: NaiveDate,
    },
    /// 매매 계약을 했다. 의뢰는 잔금을 기다린다(`settling`). 다시 적으면 새 날짜가 맞다.
    SaleSigned {
        /// 계약한 매물: 이 의뢰에 보낸 매물이나, 파는 의뢰의 매물.
        listing_id: Uuid,
        /// 계약한 날.
        signed_on: NaiveDate,
        /// 잔금을 치를 날.
        settle_on: NaiveDate,
    },
    /// 매매 계약이 깨졌다. 다시 찾는 중이 된다.
    SaleBroken {},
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
        side: which.side,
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

/// 중개법인이 맡은 매물들과 그 계약, 끝나는 날이 가까운 것부터.
#[utoipa::path(
    get,
    path = "/v1/staff/listings-under-contract",
    operation_id = "staffListingsUnderContract",
    params(PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<ListingUnderContract>))
)]
pub(crate) async fn under_contract(
    State(state): State<AppState>,
    _: Caller<Staff>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<ListingUnderContract>>> {
    let after = page.after_as(|token| {
        let (ends_on, listing_id) = token.split_once('.')?;
        Some((ends_on.parse().ok()?, Uuid::try_parse(listing_id).ok()?))
    })?;
    let mut reads = state.pool.acquire().await?;
    let rows = store::under_contract(&mut reads, after, page.read()).await?;
    Ok(Json(page.page(rows, |row| {
        format!("{}.{}", row.ends_on, row.listing_id)
    })))
}

/// The request `request_id` with its words opened, on record as read by `staff`: every answer that shows them comes from here.
async fn whole(state: &AppState, staff: &str, request_id: Uuid) -> Answer<StaffDealRequest> {
    let mut reads = state.pool.acquire().await?;
    let row = store::one(&mut reads, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?;
    let sent = store::sent(&mut reads, request_id, false).await?;
    let listing = match row.listing_id {
        Some(listing_id) => store::offered(&mut reads, listing_id).await?,
        None => None,
    };
    let steps = store::steps(&mut reads, request_id, MOST_STEPS).await?;
    let other_requests = store::others(&mut reads, row.member_id, request_id).await?;
    let proposals = office::proposed(&mut reads, request_id).await?;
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
        resting: row.resting,
        must_agree_again: row.must_agree_again(),
        side: row.purpose.side(),
        purpose: row.purpose,
        note,
        conditions: row.conditions.0,
        listing_id: row.listing_id,
        listing,
        listing_version: row.listing_version,
        contract: row.contract.map(|contract| contract.0),
        status: row.status,
        end_reason: row.end_reason,
        fee_percent: row.fee_percent,
        assigned_to: row.assigned_to,
        next_contact_on: row.next_contact_on,
        settle_on: row.settle_on,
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
        offices_told: row.offices_told,
        proposals,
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
        (status = 409, description = "끝났거나 쉬는 의뢰다(`request_ended`)."),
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
    if !row.at_work() {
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

/// Whether `row` looks for a place to buy: a seller is sent nothing.
const fn buyers(row: &store::Row) -> Result<(), Reason> {
    match row.purpose.side() {
        Side::Buy => Ok(()),
        Side::Sell => Err(Reason::ValuesInvalid),
    }
}

/// 이 의뢰에 보낼 수 있는 매매 매물들, 새것부터: 중개법인이 맡은 매물(비공개 포함), 공동중개하기로 한 사무소의 매물과 직거래 매물(비공개 제외).
#[utoipa::path(
    get,
    path = "/v1/staff/deal-requests/{request_id}/listings",
    operation_id = "staffDealCandidates",
    params(("request_id" = Uuid, Path, description = "의뢰."), CandidateQuery, PageQuery),
    responses(
        (status = 200, description = "한 쪽.", body = Page<DealCandidate>),
        (status = 404, description = "그런 의뢰가 없다."),
        (status = 422, description = "파는 의뢰다."),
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
    buyers(
        &store::one(&mut reads, request_id)
            .await?
            .ok_or(Reason::NoSuchDeal)?,
    )?;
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
        (status = 409, description = "끝났거나 쉬는 의뢰거나(`request_ended`), 지금 보낼 수 없는 매물이거나(`not_offered`), 정지된 회원이다(`member_suspended`)."),
        (status = 422, description = "파는 의뢰다."),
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
        if !row.at_work() {
            return Err(Reason::DealEnded.into());
        }
        buyers(&row)?;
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
            office::tell_sent(&mut tx, request_id, listing_id).await?;
        }
    }
    tx.commit().await?;
    Ok(Json(whole(&state, &caller.staff_id, request_id).await?))
}

/// 담당자가 한 일을 적는다: 맡음, 전화, 거둠, 올림, 지역 중개사에게 알림, 중개 계약, 매매 계약과 깨짐, 다음에 연락할 날, 메모, 끝냄.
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
        (status = 403, description = "회원이 아직 다시 동의하지 않아 지역 중개사에게 알릴 수 없다(`consent_required`)."),
        (status = 404, description = "그런 의뢰가 없다."),
        (status = 409, description = "끝났거나 쉬는 의뢰거나(`request_ended`), 보낸 매물이나 이 의뢰의 매물이나 중개법인의 매물이 아니거나(`not_offered`), 다른 의뢰가 파는 매물이거나(`already_entrusted`), 맡지 않은 의뢰의 매매 계약이거나 하지 않은 계약이 깨졌다고 했거나 계약한 의뢰를 알리려 하거나(`wrong_stage`), 정지된 회원의 의뢰를 알리려 하거나(`member_suspended`), 아직 서로 다른 날 세 번 걸지 않았다(`called_too_few`)."),
        (status = 412, description = "그 사이 의뢰가 바뀌었다(`version_changed`)."),
        (status = 422, description = "메모나 날이 맞지 않거나, 사는 의뢰와 파는 의뢰를 바꾸어 적었다."),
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
        if !row.at_work() {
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

/// Whether `listing_id`, which its agent listed, may be what the request `row` sells: the brokerage's own, and no other's.
async fn may_list(tx: &mut sqlx::PgConnection, row: &store::Row, listing_id: Uuid) -> Answer<()> {
    if row.conditions.site.is_none() {
        return Err(Reason::ValuesInvalid.into());
    }
    let sold_by = store::sold_by(tx, listing_id).await?;
    if sold_by.is_some_and(|(request_id, _)| request_id != row.request_id) {
        return Err(Reason::AlreadyEntrusted.into());
    }
    match store::offered(tx, listing_id).await? {
        Some(card) if card.handled_by == HandledBy::PlatformBrokerage => Ok(()),
        _ => Err(Reason::NotOffered.into()),
    }
}

/// Whether a sale of `listing_id` may be signed for `row`, on `signed_on` with its balance due `settle_on`.
async fn may_sign(
    tx: &mut sqlx::PgConnection,
    row: &store::Row,
    listing_id: Uuid,
    (signed_on, settle_on): (NaiveDate, NaiveDate),
) -> Answer<()> {
    if row.status == Status::Received {
        return Err(Reason::WrongStage.into());
    }
    if settle_on < signed_on || store::to_come(tx, signed_on).await? {
        return Err(Reason::ValuesInvalid.into());
    }
    let of_it = match row.purpose.side() {
        Side::Buy => store::is_sent(tx, row.request_id, listing_id).await?,
        Side::Sell => row.listing_id == Some(listing_id),
    };
    if of_it {
        Ok(())
    } else {
        Err(Reason::NotOffered.into())
    }
}

/// Whether local offices may be told of `row`: it looks for a place to buy, and its member may be sent one.
fn may_tell(row: &store::Row) -> Result<(), Reason> {
    buyers(row)?;
    if row.status == Status::Settling {
        Err(Reason::WrongStage)
    } else if row.must_agree_again().is_some() {
        Err(Reason::ConsentRequired)
    } else if row.suspended {
        Err(Reason::MemberSuspended)
    } else {
        Ok(())
    }
}

/// Does `what`, asked with `key`, to the open request `row`, for the staff member `agent`.
// One arm a kind of work: splitting it would only scatter them.
#[allow(clippy::too_many_lines)]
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
        DealWork::Listed { listing_id } => {
            may_list(tx, row, listing_id).await?;
            store::listed(tx, request_id, listing_id).await?;
            let listed = Step {
                listing_id: Some(listing_id),
                ..step("listed")
            };
            store::record(tx, request_id, &listed).await?;
        }
        DealWork::OfficesTold {} => {
            may_tell(row)?;
            let told = Step {
                detail: json!({ "offices": office::tell(tx, request_id).await? }),
                ..step("offices_told")
            };
            store::record(tx, request_id, &told).await?;
        }
        DealWork::Contracted { starts_on, ends_on } => {
            buyers(row)?;
            if ends_on < starts_on {
                return Err(Reason::ValuesInvalid.into());
            }
            let contracted = Step {
                detail: json!({ "starts_on": starts_on, "ends_on": ends_on }),
                ..step("contracted")
            };
            store::record(tx, request_id, &contracted).await?;
        }
        DealWork::SaleSigned {
            listing_id,
            signed_on,
            settle_on,
        } => {
            may_sign(tx, row, listing_id, (signed_on, settle_on)).await?;
            store::settle(tx, request_id, Some(settle_on)).await?;
            let signed = Step {
                listing_id: Some(listing_id),
                detail: json!({ "signed_on": signed_on, "settle_on": settle_on }),
                ..step("sale_signed")
            };
            store::record(tx, request_id, &signed).await?;
        }
        DealWork::SaleBroken {} => {
            if row.status != Status::Settling {
                return Err(Reason::WrongStage.into());
            }
            store::settle(tx, request_id, None).await?;
            store::record(tx, request_id, &step("sale_broken")).await?;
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
