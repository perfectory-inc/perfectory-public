//! The routes of the agents' conversations.
//!
//! They are every one the brokerage that takes requests holds, about a member's request or about a listing of its own,
//! and those it began for a buyer with who lists a listing themselves.
//!
//! A `deal_staff` role reads and only a `deal_agents` role writes, as of the requests. Every answer that shows a person's
//! words is on record.

use std::collections::BTreeSet;

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;
use serde_json::json;
use service_shell::{Caller, Json, Page, PageQuery, Path, Query, Staff};
use utoipa::IntoParams;
use uuid::Uuid;

use super::{
    all_shown, as_written, found,
    http::{at, mark, place, whose, NewConversation, StartedConversation},
    read, sealed, send,
    store::{self, Listed},
    unsend, words, write, Attached, Conversation, ConversationMessage, ConversationMessages,
    FoundMessages, MessageSearchQuery, MessagesQuery, NewMessage, ReadUpTo, Reader, Side,
};
use crate::{
    deal::{self, http::key, seller::entrusted},
    refusal::Reason,
    staff::looked,
    Answer, AppState,
};

/// 어떤 대화들을 볼까.
#[derive(Clone, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct StaffConversationQuery {
    /// 읽지 않은 글이 있는 것만.
    #[serde(default)]
    #[param(required = false)]
    unread: bool,
    /// 내가 맡은 의뢰의 것과, 매물의 대화면 내가 마지막으로 답한 것만.
    #[serde(default)]
    #[param(required = false)]
    mine: bool,
    /// 상대의 이름이나 매물의 주소, 의뢰 번호에 이 말이 든 것만. 나눈 글에서는 찾지 않는다.
    q: Option<String>,
}

/// 중개법인의 대화들, 마지막 글이 새것부터. 아직 아무도 쓰지 않은 것은 없다. 볼 때마다 감사 기록이 남는다.
#[utoipa::path(
    get,
    path = "/v1/staff/conversations",
    operation_id = "staffConversations",
    params(StaffConversationQuery, PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<Conversation>))
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Query(StaffConversationQuery { unread, mine, q }): Query<StaffConversationQuery>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<Conversation>>> {
    let after = page.after_as(place)?;
    let listed = Listed { unread, mine };
    let mut reads = state.pool.acquire().await?;
    let named = q.as_deref().map(str::trim);
    let rows = store::of_brokerage(&mut reads, &caller, listed, named, after, page.read()).await?;
    drop(reads);
    let rows = page.page(rows, at);
    let members: BTreeSet<Uuid> = rows
        .items
        .iter()
        .flat_map(|row| row.members.clone())
        .collect();
    let items = all_shown(state.vault.as_ref(), Reader::Staff(&caller), rows.items).await?;
    if !items.is_empty() {
        let ids: Vec<Uuid> = items.iter().map(|item| item.conversation_id).collect();
        looked(
            &state.pool,
            &caller.staff_id,
            "staff.conversation_list",
            "conversations",
            &json!({ "conversation_ids": ids, "member_ids": members }),
        )
        .await?;
    }
    Ok(Json(Page {
        items,
        next_page_token: rows.next_page_token,
    }))
}

/// 중개법인의 대화 하나, 목록에서 보이는 그대로. 볼 때마다 감사 기록이 남는다.
#[utoipa::path(
    get,
    path = "/v1/staff/conversations/{conversation_id}",
    operation_id = "staffConversation",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    responses(
        (status = 200, description = "대화.", body = Conversation),
        (status = 404, description = "중개법인의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn shown(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(conversation_id): Path<Uuid>,
) -> Answer<Json<Conversation>> {
    let (members, conversation) = whose(&state, Reader::Staff(&caller), conversation_id).await?;
    looked(
        &state.pool,
        &caller.staff_id,
        "staff.conversation_list",
        "conversations",
        &json!({ "conversation_ids": [conversation_id], "member_ids": members }),
    )
    .await?;
    Ok(Json(conversation))
}

/// 대화의 글들. 새 글은 `after` 로, 지난 글은 `before` 로 읽는다. 글이 실린 답마다 감사 기록이 남는다.
#[utoipa::path(
    get,
    path = "/v1/staff/conversations/{conversation_id}/messages",
    operation_id = "staffConversationMessages",
    params(("conversation_id" = Uuid, Path, description = "대화."), MessagesQuery),
    responses(
        (status = 200, description = "글들.", body = ConversationMessages),
        (status = 403, description = "회원이 아직 다시 동의하지 않았거나 동의를 거두었다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn messages(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(conversation_id): Path<Uuid>,
    Query(query): Query<MessagesQuery>,
) -> Answer<Json<ConversationMessages>> {
    let (row, answer) = read(&state, Reader::Staff(&caller), conversation_id, query).await?;
    was_read(&state, &caller.staff_id, &row, &answer.messages).await?;
    Ok(Json(answer))
}

/// Records that `staff_id` read `messages` of the conversation `row`: a look that finds none shows no one's words.
async fn was_read(
    state: &AppState,
    staff_id: &str,
    row: &store::Row,
    messages: &[ConversationMessage],
) -> anyhow::Result<()> {
    if messages.is_empty() {
        return Ok(());
    }
    looked(
        &state.pool,
        staff_id,
        "staff.conversation_read",
        &row.conversation_id.to_string(),
        &json!({ "member_ids": row.members }),
    )
    .await
}

/// 이 대화에서 이 말이 든 글을 찾는다. 찾은 답마다 감사 기록이 남는다.
#[utoipa::path(
    get,
    path = "/v1/staff/conversations/{conversation_id}/messages/search",
    operation_id = "staffSearchConversation",
    params(("conversation_id" = Uuid, Path, description = "대화."), MessageSearchQuery),
    responses(
        (status = 200, description = "찾은 글들.", body = FoundMessages),
        (status = 403, description = "회원이 아직 다시 동의하지 않았거나 동의를 거두었다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn search(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(conversation_id): Path<Uuid>,
    Query(query): Query<MessageSearchQuery>,
) -> Answer<Json<FoundMessages>> {
    let (row, answer) = found(&state, Reader::Staff(&caller), conversation_id, &query.q).await?;
    was_read(&state, &caller.staff_id, &row, &answer.messages).await?;
    Ok(Json(answer))
}

/// 담당자가 답한다. 글에는 그때의 이름과 중개사 명부의 구분이 적힌다.
#[utoipa::path(
    post,
    path = "/v1/staff/conversations/{conversation_id}/messages",
    operation_id = "staffSendMessage",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("Idempotency-Key" = Uuid, Header, description = "화면이 글마다 만든 UUID. 같은 값으로 다시 보내면 처음 쓴 글이 온다."),
    ),
    request_body = NewMessage,
    responses(
        (status = 200, description = "보낸 글.", body = ConversationMessage),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 403, description = "회원이 아직 다시 동의하지 않았거나 동의를 거두었다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니거나(`no_such_conversation`), 답하려는 글이 없거나 지워졌다(`no_such_message`)."),
        (status = 409, description = "대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄거나(`conversation_paused`), 같은 열쇠로 다른 글을 보냈다(`message_differs`)."),
        (status = 422, description = "사진이나 매물 없이 글이 비었거나 5000자가 넘는다(`message_invalid`). 사진이 30장을 넘거나(`too_many_photos`), 이 대화에 내가 올려 둔 사진이 아니거나 올린 지 12시간이 지났다(`photo_not_ready`). 함께 보낼 매물이 우리 매물이 아니거나 상대가 지금 볼 수 없다(`listing_not_shown`)."),
    )
)]
pub(crate) async fn say(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(conversation_id): Path<Uuid>,
    headers: HeaderMap,
    Json(new): Json<NewMessage>,
) -> Answer<Json<ConversationMessage>> {
    let writer = Reader::Staff(&caller);
    Ok(Json(
        send(&state, writer, conversation_id, key(&headers)?, &new).await?,
    ))
}

/// 담당자가 자기가 쓴 글을 지운다. 회원의 것과 같다: 보낸 지 24시간 안에만 되고, 사진까지 양쪽에서 바로 사라진다. 내용은 30일 동안 잠가 두고, 그 사이 상대가 신고하면 직원이 본다. 화면은 지우기 전에 이것을 한 줄로 알린다. 이미 지운 글이면 아무 일도 없다.
#[utoipa::path(
    delete,
    path = "/v1/staff/conversations/{conversation_id}/messages/{number}",
    operation_id = "staffUnsendMessage",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("number" = i32, Path, description = "글의 순번."),
    ),
    responses(
        (status = 204, description = "지웠다."),
        (status = 404, description = "중개법인의 대화가 아니거나(`no_such_conversation`), 내가 쓴 글이 아니다(`no_such_message`)."),
        (status = 409, description = "보낸 지 24시간이 지났다(`unsend_too_late`)."),
    )
)]
pub(crate) async fn unsay(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(message): Path<(Uuid, i32)>,
) -> Answer<StatusCode> {
    unsend(&state, Reader::Staff(&caller), message).await
}

/// 직거래 매물을 올린 사람에게 매수자를 대신해 연락한다. 회원이 중개를 맡긴 매물만 되고, 이미 나누던 대화가 있으면 거기에 쓴다. 올린 사람에게는 중개법인과 글을 쓴 담당자가 보이고 매수자는 보이지 않으며, 매수자에게는 이 대화가 보이지 않는다.
#[utoipa::path(
    post,
    path = "/v1/staff/deal-requests/{request_id}/seller-conversation",
    operation_id = "staffStartSellerConversation",
    params(
        ("request_id" = Uuid, Path, description = "의뢰."),
        ("Idempotency-Key" = Uuid, Header, description = "화면이 글마다 만든 UUID. 같은 값으로 다시 보내면 처음 쓴 글이 온다."),
    ),
    request_body = NewConversation,
    responses(
        (status = 200, description = "보냈다.", body = StartedConversation),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 403, description = "회원이 아직 다시 동의하지 않았다(`consent_required`)."),
        (status = 404, description = "그런 의뢰가 없다."),
        (status = 409, description = "끝난 의뢰거나(`request_ended`), 정지된 회원이거나(`member_suspended`), 지금 나와 있는 직거래 매물이 아니거나(`not_offered`), 회원이 중개를 맡기지 않았거나(`not_asked`), 올린 사람이 중개법인의 연락을 받지 않거나(`direct_only`), 나누던 대화가 닫혔거나(`conversation_closed`), 같은 열쇠로 다른 글을 보냈다(`message_differs`)."),
        (status = 422, description = "글이 비었거나 5000자가 넘는다(`message_invalid`)."),
    )
)]
pub(crate) async fn start_with_seller(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(request_id): Path<Uuid>,
    headers: HeaderMap,
    Json(new): Json<NewConversation>,
) -> Answer<Json<StartedConversation>> {
    let idempotency_key = key(&headers)?;
    let text = words(&new.text)?;
    let mut reads = state.pool.acquire().await?;
    let buyer_id = deal::store::one(&mut reads, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?
        .member_id;
    drop(reads);
    // Sealing asks S3 and KMS, so it is done before the transaction.
    let sealed = sealed(&state, buyer_id, text).await?;
    let mut tx = state.pool.begin().await?;
    entrusted(&mut tx, request_id, new.listing_id).await?;
    let conversation_id = store::begin_for_buyer(&mut tx, request_id, new.listing_id).await?;
    let writer = Reader::Staff(&caller);
    let number = write(
        &mut tx,
        writer,
        conversation_id,
        &sealed,
        Attached::default(),
        idempotency_key,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(StartedConversation {
        conversation_id,
        message: as_written(
            &state,
            conversation_id,
            (Side::Seeker, writer),
            number,
            text,
            Attached::default(),
        )
        .await?,
    }))
}

/// 여기까지 읽었다.
#[utoipa::path(
    post,
    path = "/v1/staff/conversations/{conversation_id}/read",
    operation_id = "staffReadConversation",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    request_body = ReadUpTo,
    responses(
        (status = 204, description = "읽었다고 적었다."),
        (status = 404, description = "중개법인의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn read_up_to(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(conversation_id): Path<Uuid>,
    Json(ReadUpTo { number }): Json<ReadUpTo>,
) -> Answer<StatusCode> {
    mark(&state, Reader::Staff(&caller), conversation_id, number).await
}
