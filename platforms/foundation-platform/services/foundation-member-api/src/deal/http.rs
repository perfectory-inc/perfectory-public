//! The routes of a member's requests: what they read before they ask, asking, and what they answer of a listing sent.

use anyhow::Context as _;
use axum::{
    extract::State,
    http::{header::IF_MATCH, HeaderMap, StatusCode},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use service_shell::{Caller, Json, Member, MemberEvenSuspended, Page, PageQuery, Path, Query};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    rules,
    store::{self, DealNotice, Step},
    Actor, Again, Card, Conditions, EndReason, Purpose, Said, Status, Words, ACTION, WORDS,
};
use crate::{refusal::Reason, staff::is_member, vault::Vault, Answer, AppState};

/// 새 의뢰.
// No `Debug`: the note is the member's own words.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewDealRequest {
    /// 무엇에 쓸 곳인가.
    pub purpose: Purpose,
    /// 조건.
    pub conditions: Conditions,
    /// 담당자에게 할 말. 담당자만 본다.
    #[schema(max_length = 500)]
    pub note: Option<String>,
    /// 회원이 본 요율과 문구의 판(`GET /v1/deal-notice` 의 `version`).
    pub notice_version: i32,
}

/// 의뢰 고치기. 보낸 것이 전부이고, 뺀 조건은 없어진다.
// No `Debug`: the note is the member's own words.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DealRequestChange {
    /// 무엇에 쓸 곳인가.
    pub purpose: Purpose,
    /// 조건.
    pub conditions: Conditions,
    /// 담당자에게 할 말.
    #[schema(max_length = 500)]
    pub note: Option<String>,
}

/// 받은 매물에 답하기.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewDealAnswer {
    /// 받은 매물.
    pub listing_id: Uuid,
    /// 답. 바꿀 수 있고 새 답이 맞다.
    pub answer: Said,
}

/// 다시 동의하기.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DealAgreement {
    /// 회원이 본 요율과 중개법인의 판(`GET /v1/deal-notice` 의 `version`).
    pub notice_version: i32,
}

/// 나의 의뢰 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct DealRequest {
    /// 의뢰.
    pub request_id: Uuid,
    /// 판. 고칠 때 `If-Match` 로 보낸다.
    pub version: i32,
    /// 무엇에 쓸 곳인가.
    pub purpose: Purpose,
    /// 조건.
    pub conditions: Conditions,
    /// 지금 상태.
    pub status: Status,
    /// 끝난 까닭. 끝났을 때만.
    #[schema(required = true)]
    pub end_reason: Option<EndReason>,
    /// 동의할 때 본 요율: 거래금액의 몇 퍼센트인가.
    pub fee_percent: f64,
    /// 다시 동의해야 이어지는 의뢰면 그 까닭. 그때까지 담당자는 연락하거나 매물을 보낼 수 없다.
    #[schema(required = true)]
    pub must_agree_again: Option<Again>,
    /// 담당자와의 대화(`GET /v1/me/conversations/{conversation_id}`). 의뢰와 함께 열린다.
    pub conversation_id: Uuid,
    /// 아직 보지 않은 받은 매물 수.
    pub new_listings: i64,
    /// 의뢰한 때.
    pub created_at: DateTime<Utc>,
    /// 끝난 때.
    #[schema(required = true)]
    pub ended_at: Option<DateTime<Utc>>,
}

/// 나의 의뢰 하나와 받은 매물들.
// No `Debug`: the note is the member's own words.
#[derive(Serialize, ToSchema)]
pub struct DealRequestDetail {
    /// 의뢰.
    pub request: DealRequest,
    /// 담당자에게 한 말.
    #[schema(required = true)]
    pub note: Option<String>,
    /// 받은 매물들, 새로 받은 것부터.
    pub listings: Vec<DealListing>,
}

/// 받은 매물 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct DealListing {
    /// 매물. 카드가 있으면 `GET /v1/listings/{listing_id}` 로 연다.
    pub listing_id: Uuid,
    /// 카드. 거래되었거나 내렸거나 담당자가 거두어 지금은 볼 수 없으면 null.
    #[schema(required = true)]
    pub card: Option<Card>,
    /// 아직 보지 않았다.
    pub new: bool,
    /// 받은 때.
    pub sent_at: DateTime<Utc>,
    /// 나의 답.
    #[schema(required = true)]
    pub answer: Option<Said>,
    /// 답한 때.
    #[schema(required = true)]
    pub answered_at: Option<DateTime<Utc>>,
}

impl From<&store::Row> for DealRequest {
    fn from(row: &store::Row) -> Self {
        Self {
            request_id: row.request_id,
            version: row.asked_version,
            purpose: row.purpose,
            conditions: row.conditions.0.clone(),
            status: row.status,
            end_reason: row.end_reason,
            fee_percent: row.fee_percent,
            must_agree_again: row.must_agree_again(),
            conversation_id: row.conversation_id,
            new_listings: row.new_listings,
            created_at: row.created_at,
            ended_at: row.ended_at,
        }
    }
}

impl From<store::Sent> for DealListing {
    fn from(sent: store::Sent) -> Self {
        Self {
            listing_id: sent.listing_id,
            card: sent.card.map(|card| card.0),
            new: !sent.seen,
            sent_at: sent.sent_at,
            answer: sent.answer,
            answered_at: sent.answered_at,
        }
    }
}

/// `said` sealed with `member_id`'s key, for a step to be.
pub(super) async fn sealed(
    vault: &dyn Vault,
    member_id: Uuid,
    said: Option<&str>,
) -> anyhow::Result<Words> {
    let step_id = Uuid::now_v7();
    let sealed = match said {
        Some(said) => Some(vault.seal(member_id, WORDS, step_id, said).await?),
        None => None,
    };
    Ok(Words { step_id, sealed })
}

/// What `words` of `member_id` say.
pub(super) async fn opened(
    vault: &dyn Vault,
    member_id: Uuid,
    words: &Words,
) -> anyhow::Result<Option<String>> {
    match &words.sealed {
        Some(sealed) => vault
            .open(member_id, WORDS, words.step_id, sealed)
            .await
            .map(Some),
        None => Ok(None),
    }
}

/// The version a write names in `If-Match`, by its strong tag `"<version>"`.
pub(super) fn named(headers: &HeaderMap) -> Result<i32, Reason> {
    let tag = headers.get(IF_MATCH).ok_or(Reason::VersionUnnamed)?;
    tag.to_str()
        .ok()
        .and_then(|tag| {
            tag.trim()
                .strip_prefix('"')?
                .strip_suffix('"')?
                .parse()
                .ok()
        })
        .ok_or(Reason::VersionChanged)
}

/// The id a screen gives a write (`Idempotency-Key`), so that one sent again is done once.
pub(super) fn key(headers: &HeaderMap) -> Result<Uuid, Reason> {
    headers
        .get("idempotency-key")
        .and_then(|key| Uuid::try_parse(key.to_str().ok()?).ok())
        .ok_or(Reason::BadIdempotencyKey)
}

/// `member_id`'s request `request_id`: another's is none.
async fn theirs(state: &AppState, member_id: Uuid, request_id: Uuid) -> Answer<DealRequestDetail> {
    let mut reads = state.pool.acquire().await?;
    let row = store::one(&mut reads, request_id)
        .await?
        .filter(|row| row.member_id == member_id)
        .ok_or(Reason::NoSuchDeal)?;
    let sent = store::sent(&mut reads, request_id).await?;
    // Opening asks S3 and KMS: no connection waits with it.
    drop(reads);
    Ok(DealRequestDetail {
        request: DealRequest::from(&row),
        note: opened(state.vault.as_ref(), member_id, &row.words()).await?,
        listings: sent.into_iter().map(DealListing::from).collect(),
    })
}

/// 의뢰하기 전에 보이는 것: 요율과 의뢰를 받는 중개법인의 법정 표시. 화면은 신청 칸보다 먼저 이것을 읽는다.
#[utoipa::path(
    get,
    path = "/v1/deal-notice",
    operation_id = "dealNotice",
    responses(
        (status = 200, description = "지금 요율과 중개법인.", body = DealNotice),
        (status = 503, description = "아직 의뢰를 받지 않는다(`deals_unready`): 요율, 중개법인, 정보를 넘기는 약관 가운데 정해지지 않은 것이 있거나, 약관의 받는 자에 그 중개법인이 없다."),
    )
)]
pub(crate) async fn notice(State(state): State<AppState>) -> Answer<Json<DealNotice>> {
    let mut reads = state.pool.acquire().await?;
    let notice = store::notice(&mut reads)
        .await?
        .ok_or(Reason::DealsUnready)?;
    unconsented(&state, &mut reads, None).await?;
    Ok(Json(notice))
}

/// Whether the terms a request asks are published, or it is refused, and whether `member_id` (with none, anyone) has some
/// of them left to consent to.
async fn unconsented(
    state: &AppState,
    reads: &mut sqlx::PgConnection,
    member_id: Option<Uuid>,
) -> Answer<bool> {
    let terms = state
        .queries
        .action_terms(reads, ACTION, member_id)
        .await?
        .context("x-member.consents has no deal_request")?;
    if terms["published"] != true {
        return Err(Reason::DealsUnready.into());
    }
    Ok(terms["required"]
        .as_array()
        .is_none_or(|required| !required.is_empty()))
}

/// The terms `member_id` agreed to with the notice in force, whose version they name: refused while anything is left.
async fn agreed(
    state: &AppState,
    tx: &mut sqlx::PgConnection,
    member_id: Uuid,
    notice_version: i32,
) -> Answer<String> {
    let notice = store::notice(tx).await?.ok_or(Reason::DealsUnready)?;
    let left = unconsented(state, tx, Some(member_id)).await?;
    if !store::callable(tx, member_id).await? {
        return Err(Reason::NotVerified.into());
    }
    if left {
        return Err(Reason::ConsentRequired.into());
    }
    if notice.version != notice_version {
        return Err(Reason::NoticeChanged.into());
    }
    Ok(notice.terms_id)
}

/// 공장 찾기 도움받기를 의뢰한다. 개수에 한도가 없고, 열린 의뢰가 있으면 같은 담당자가 맡는다.
#[utoipa::path(
    post,
    path = "/v1/me/deal-requests",
    operation_id = "newDealRequest",
    params(("Idempotency-Key" = Uuid, Header, description = "화면이 만든 UUID. 같은 값으로 다시 보내면 처음 만든 의뢰가 온다.")),
    request_body = NewDealRequest,
    responses(
        (status = 201, description = "의뢰가 접수됐다.", body = DealRequestDetail),
        (status = 200, description = "같은 열쇠로 이미 만든 의뢰.", body = DealRequestDetail),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 403, description = "본인인증을 하지 않았거나 휴대폰 번호가 없다(`not_verified`), 정보를 넘기는 데 동의하지 않았다(`consent_required`: 남은 약관은 `GET /v1/me/consents/actions/deal_request`)."),
        (status = 409, description = "요율이나 문구가 바뀌었다(`notice_changed`). `GET /v1/deal-notice` 를 다시 읽어 보인다."),
        (status = 422, description = "조건이 맞지 않다."),
        (status = 503, description = "아직 의뢰를 받지 않는다(`deals_unready`)."),
    )
)]
pub(crate) async fn ask(
    State(state): State<AppState>,
    caller: Caller<Member>,
    headers: HeaderMap,
    Json(new): Json<NewDealRequest>,
) -> Answer<(StatusCode, Json<DealRequestDetail>)> {
    let member_id = caller.member_id;
    let idempotency_key = key(&headers)?;
    if !rules::sound(&new.conditions) {
        return Err(Reason::ValuesInvalid.into());
    }
    let note = rules::note(new.note.as_deref())?;
    // Sealing asks S3 and KMS, so it is done before the transaction.
    let words = sealed(state.vault.as_ref(), member_id, note).await?;
    let mut tx = state.pool.begin().await?;
    store::lock(&mut tx, member_id).await?;
    // They may have left since the door let them in.
    if !is_member(&mut tx, member_id).await? {
        return Err(Reason::NoSuchMember.into());
    }
    let before = store::asked(&mut tx, member_id, idempotency_key).await?;
    let (status, request_id) = if let Some(request_id) = before {
        (StatusCode::OK, request_id)
    } else {
        let terms = agreed(&state, &mut tx, member_id, new.notice_version).await?;
        let asked = store::Asked {
            purpose: new.purpose,
            conditions: &new.conditions,
            words: &words,
        };
        let agreed = (new.notice_version, terms.as_str());
        let request_id = store::ask(&mut tx, member_id, &asked, agreed, idempotency_key).await?;
        store::tell_member(&mut tx, "deal_request_received", request_id).await?;
        store::tell_brokerage(&mut tx, "deal_request_new", request_id).await?;
        (StatusCode::CREATED, request_id)
    };
    tx.commit().await?;
    Ok((status, Json(theirs(&state, member_id, request_id).await?)))
}

/// 나의 의뢰들, 새것부터. 끝난 것도 나온다.
#[utoipa::path(
    get,
    path = "/v1/me/deal-requests",
    operation_id = "myDealRequests",
    params(PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<DealRequest>))
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<DealRequest>>> {
    let after = page.after()?;
    let mut reads = state.pool.acquire().await?;
    let rows = store::of_member(&mut reads, caller.member_id, after, page.read()).await?;
    let requests = rows.iter().map(DealRequest::from).collect();
    Ok(Json(page.page(requests, |request| request.request_id)))
}

/// 나의 의뢰 하나와 받은 매물들.
#[utoipa::path(
    get,
    path = "/v1/me/deal-requests/{request_id}",
    operation_id = "myDealRequest",
    params(("request_id" = Uuid, Path, description = "의뢰.")),
    responses(
        (status = 200, description = "의뢰.", body = DealRequestDetail),
        (status = 404, description = "나의 의뢰가 아니다."),
    )
)]
pub(crate) async fn my_one(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Path(request_id): Path<Uuid>,
) -> Answer<Json<DealRequestDetail>> {
    Ok(Json(theirs(&state, caller.member_id, request_id).await?))
}

/// `member_id`'s request `request_id`, open and held, to write.
async fn open_to(
    tx: &mut sqlx::PgConnection,
    member_id: Uuid,
    request_id: Uuid,
) -> Answer<store::Row> {
    let row = store::one_to_write(tx, request_id)
        .await?
        .filter(|row| row.member_id == member_id)
        .ok_or(Reason::NoSuchDeal)?;
    if !row.open() {
        return Err(Reason::DealEnded.into());
    }
    Ok(row)
}

/// 의뢰의 조건을 고친다.
#[utoipa::path(
    put,
    path = "/v1/me/deal-requests/{request_id}",
    operation_id = "changeDealRequest",
    params(
        ("request_id" = Uuid, Path, description = "의뢰."),
        ("If-Match" = String, Header, description = "고치는 의뢰의 판, `\"<version>\"`."),
    ),
    request_body = DealRequestChange,
    responses(
        (status = 200, description = "고친 의뢰.", body = DealRequestDetail),
        (status = 404, description = "나의 의뢰가 아니다."),
        (status = 409, description = "끝난 의뢰다(`request_ended`)."),
        (status = 412, description = "그 사이 다른 화면에서 고쳤다(`version_changed`)."),
        (status = 422, description = "조건이 맞지 않다."),
        (status = 428, description = "`If-Match` 가 없다."),
    )
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(request_id): Path<Uuid>,
    headers: HeaderMap,
    Json(change): Json<DealRequestChange>,
) -> Answer<Json<DealRequestDetail>> {
    let member_id = caller.member_id;
    let version = named(&headers)?;
    if !rules::sound(&change.conditions) {
        return Err(Reason::ValuesInvalid.into());
    }
    let note = rules::note(change.note.as_deref())?;
    let words = sealed(state.vault.as_ref(), member_id, note).await?;
    let mut tx = state.pool.begin().await?;
    let row = open_to(&mut tx, member_id, request_id).await?;
    if row.asked_version != version {
        return Err(Reason::VersionChanged.into());
    }
    let asked = store::Asked {
        purpose: change.purpose,
        conditions: &change.conditions,
        words: &words,
    };
    store::change(&mut tx, request_id, &asked).await?;
    tx.commit().await?;
    Ok(Json(theirs(&state, member_id, request_id).await?))
}

/// 멈춘 의뢰(`must_agree_again`)를 다시 잇는다. 지금 약관에 먼저 동의한다. 멈추지 않은 의뢰면 아무 일도 없다.
#[utoipa::path(
    post,
    path = "/v1/me/deal-requests/{request_id}/agreement",
    operation_id = "agreeToDealBrokerage",
    params(("request_id" = Uuid, Path, description = "의뢰.")),
    request_body = DealAgreement,
    responses(
        (status = 200, description = "이어지는 의뢰.", body = DealRequestDetail),
        (status = 403, description = "정보를 넘기는 지금 약관에 동의하지 않았다(`consent_required`: 남은 약관은 `GET /v1/me/consents/actions/deal_request`), 휴대폰 번호가 없다(`not_verified`)."),
        (status = 404, description = "나의 의뢰가 아니다."),
        (status = 409, description = "끝난 의뢰거나(`request_ended`), 요율이나 중개법인이 또 바뀌었다(`notice_changed`). `GET /v1/deal-notice` 를 다시 읽어 보인다."),
        (status = 503, description = "아직 의뢰를 받지 않는다(`deals_unready`)."),
    )
)]
pub(crate) async fn agree(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(request_id): Path<Uuid>,
    Json(DealAgreement { notice_version }): Json<DealAgreement>,
) -> Answer<Json<DealRequestDetail>> {
    let member_id = caller.member_id;
    let mut tx = state.pool.begin().await?;
    if open_to(&mut tx, member_id, request_id)
        .await?
        .must_agree_again()
        .is_some()
    {
        let terms = agreed(&state, &mut tx, member_id, notice_version).await?;
        store::agree(&mut tx, request_id, (notice_version, &terms)).await?;
        store::tell_brokerage(&mut tx, "deal_request_new", request_id).await?;
    }
    tx.commit().await?;
    Ok(Json(theirs(&state, member_id, request_id).await?))
}

/// 받은 매물을 봤다. 새 매물 수가 0 이 된다.
#[utoipa::path(
    post,
    path = "/v1/me/deal-requests/{request_id}/seen",
    operation_id = "seeDealListings",
    params(("request_id" = Uuid, Path, description = "의뢰.")),
    responses((status = 204, description = "봤다고 적었다."))
)]
pub(crate) async fn see(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(request_id): Path<Uuid>,
) -> Answer<StatusCode> {
    let mut writes = state.pool.acquire().await?;
    store::seen(&mut writes, caller.member_id, request_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 받은 매물에 답한다.
#[utoipa::path(
    post,
    path = "/v1/me/deal-requests/{request_id}/answers",
    operation_id = "answerDealListing",
    params(("request_id" = Uuid, Path, description = "의뢰.")),
    request_body = NewDealAnswer,
    responses(
        (status = 200, description = "답한 뒤의 의뢰.", body = DealRequestDetail),
        (status = 404, description = "나의 의뢰가 아니다."),
        (status = 409, description = "끝난 의뢰거나(`request_ended`), 지금은 볼 수 없는 매물이다(`not_offered`)."),
        (status = 422, description = "직거래 매물에는 보러 가겠다고 답할 수 없다."),
    )
)]
pub(crate) async fn answer(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(request_id): Path<Uuid>,
    Json(new): Json<NewDealAnswer>,
) -> Answer<Json<DealRequestDetail>> {
    let (member_id, listing_id) = (caller.member_id, new.listing_id);
    let mut tx = state.pool.begin().await?;
    open_to(&mut tx, member_id, request_id).await?;
    if !store::is_sent(&mut tx, request_id, listing_id).await? {
        return Err(Reason::NotOffered.into());
    }
    let card = store::offered(&mut tx, listing_id)
        .await?
        .ok_or(Reason::NotOffered)?;
    if !rules::takes(card.handled_by, new.answer) {
        return Err(Reason::ValuesInvalid.into());
    }
    if store::answer(&mut tx, request_id, listing_id, new.answer).await? {
        let step = Step {
            listing_id: Some(listing_id),
            detail: serde_json::json!({ "answer": new.answer }),
            ..Step::of("answered", Actor::Member)
        };
        store::record(&mut tx, request_id, &step).await?;
        store::tell_brokerage(&mut tx, "deal_answered", request_id).await?;
    }
    tx.commit().await?;
    Ok(Json(theirs(&state, member_id, request_id).await?))
}

/// 그만 찾는다. 담당자의 목록에서 바로 빠지고, 받아서 열렸던 매물이 닫힌다. 끝난 의뢰는 다시 열리지 않는다.
#[utoipa::path(
    post,
    path = "/v1/me/deal-requests/{request_id}/end",
    operation_id = "endDealRequest",
    params(("request_id" = Uuid, Path, description = "의뢰.")),
    responses(
        (status = 200, description = "끝난 의뢰. 이미 끝난 의뢰면 그대로.", body = DealRequestDetail),
        (status = 404, description = "나의 의뢰가 아니다."),
    )
)]
pub(crate) async fn end(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Path(request_id): Path<Uuid>,
) -> Answer<Json<DealRequestDetail>> {
    let member_id = caller.member_id;
    let mut tx = state.pool.begin().await?;
    let only = Some((request_id, None));
    store::end(
        &mut tx,
        member_id,
        only,
        Actor::Member,
        EndReason::Withdrawn,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(theirs(&state, member_id, request_id).await?))
}
