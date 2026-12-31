//! The routes of a member's conversations.

use anyhow::Context as _;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use service_shell::{Caller, Json, Member, MemberEvenSuspended, Page, PageQuery, Path, Query};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{
    all_shown, as_written, brokerage, found, read, sealed, send, shut,
    store::{self, Move},
    theirs, theirs_to_answer, unsend, visit, words, write, Attached, Conversation,
    ConversationMessage, ConversationMessages, FoundMessages, MessageSearchQuery, MessagesQuery,
    NewMessage, ReadUpTo, Reader, Side, State as Standing, BEGUN_A_DAY,
};
use crate::{
    deal::{self, http::key},
    refusal::Reason,
    staff::is_member,
    Answer, AppState,
};

/// 새 대화.
// No `Debug`: a person's words.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewConversation {
    /// 어느 매물에 관해.
    pub listing_id: Uuid,
    /// 첫 글.
    #[schema(min_length = 1, max_length = 5000)]
    pub text: String,
}

/// 어떤 대화들을 볼까.
#[derive(Clone, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct ConversationsQuery {
    /// 이 매물의 것만. 없으면 모두.
    listing_id: Option<Uuid>,
    /// 상대의 이름이나 매물의 주소, 의뢰 번호에 이 말이 든 것만. 나눈 글에서는 찾지 않는다.
    q: Option<String>,
}

/// 시작한 대화와 쓴 글.
// No `Debug`: a person's words.
#[derive(Serialize, ToSchema)]
pub struct StartedConversation {
    /// 대화.
    pub conversation_id: Uuid,
    /// 쓴 글.
    pub message: ConversationMessage,
}

/// 매물에 관해 글을 보낸다. 매물을 맡은 중개사무소나 직접 올린 사람에게 간다. 이미 나누던 대화가 있으면 거기에 쓴다. 담당자가 보냈거나 중개를 맡긴 직거래 매물이면 직접 연락했다고(`direct`) 의뢰에 적힌다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations",
    operation_id = "startConversation",
    params(("Idempotency-Key" = Uuid, Header, description = "화면이 글마다 만든 UUID. 같은 값으로 다시 보내면 처음 쓴 글이 온다.")),
    request_body = NewConversation,
    responses(
        (status = 200, description = "보냈다.", body = StartedConversation),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 403, description = "중개사무소에 소속된 회원은 대화를 시작하지 않는다(`broker_begins_none`)."),
        (status = 404, description = "지금 볼 수 있는 매물이 아니다(`no_such_listing`)."),
        (status = 409, description = "나의 매물이거나(`own_listing`), 나누던 대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄거나(`conversation_paused`), 같은 열쇠로 다른 글을 보냈다(`message_differs`)."),
        (status = 422, description = "글이 비었거나 5000자가 넘는다(`message_invalid`)."),
        (status = 429, description = "오늘 새로 시작할 수 있는 대화 200건을 다 썼다(`too_many_conversations`). 화면은 문의하기로 가는 길을 함께 보인다."),
    )
)]
pub(crate) async fn start(
    State(state): State<AppState>,
    caller: Caller<Member>,
    headers: HeaderMap,
    Json(new): Json<NewConversation>,
) -> Answer<Json<StartedConversation>> {
    let (member_id, listing_id) = (caller.member_id, new.listing_id);
    let idempotency_key = key(&headers)?;
    let text = words(&new.text)?;
    // Sealing asks S3 and KMS, so it is done before the transaction.
    let sealed = sealed(&state, member_id, text).await?;
    let mut tx = state.pool.begin().await?;
    // Their conversations of a day are counted one after another, and they may have left since the door let them in.
    crate::erasure::lock(&mut tx, member_id).await?;
    if !is_member(&mut tx, member_id).await? {
        return Err(Reason::NoSuchMember.into());
    }
    let contact = store::contact(&mut tx, member_id, listing_id).await?;
    let begun = store::begun(&mut tx, member_id, listing_id, contact.as_ref()).await?;
    let conversation_id = if let Some(conversation_id) = begun {
        conversation_id
    } else {
        let contact = contact.ok_or(Reason::NoSuchListing)?;
        if contact.own {
            return Err(Reason::OwnListing.into());
        }
        if contact.broker {
            return Err(Reason::BrokerBeginsNone.into());
        }
        if store::begun_today(&mut tx, member_id).await? >= BEGUN_A_DAY {
            return Err(Reason::TooManyConversations.into());
        }
        store::begin(&mut tx, member_id, listing_id, &contact).await?;
        store::begun(&mut tx, member_id, listing_id, Some(&contact))
            .await?
            .context("a conversation just begun is gone")?
    };
    let writer = Reader::Member(member_id);
    // Sent again it says nothing new of what they chose, which may be another by now.
    if store::written(&mut tx, conversation_id, writer, idempotency_key)
        .await?
        .is_none()
    {
        deal::store::wrote_to_owner(&mut tx, member_id, listing_id).await?;
    }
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

/// 나의 대화들, 마지막 글이 새것부터. 사무소나 사업자에 소속되었으면 그곳의 대화도 나온다.
#[utoipa::path(
    get,
    path = "/v1/me/conversations",
    operation_id = "myConversations",
    params(ConversationsQuery, PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<Conversation>))
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Query(ConversationsQuery { listing_id, q }): Query<ConversationsQuery>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<Conversation>>> {
    let after = page.after_as(place)?;
    let mut reads = state.pool.acquire().await?;
    let named = q.as_deref().map(str::trim);
    let rows = store::of_member(
        &mut reads,
        caller.member_id,
        listing_id,
        named,
        after,
        page.read(),
    )
    .await?;
    drop(reads);
    let rows = page.page(rows, at);
    let reader = Reader::Member(caller.member_id);
    Ok(Json(Page {
        items: all_shown(state.vault.as_ref(), reader, rows.items).await?,
        next_page_token: rows.next_page_token,
    }))
}

/// Where a page of conversations ended.
pub(super) fn at(row: &store::Row) -> String {
    format!("{}.{}", row.place, row.conversation_id)
}

/// The same, read back.
pub(super) fn place(token: &str) -> Option<(i64, Uuid)> {
    let (place, conversation_id) = token.split_once('.')?;
    Some((place.parse().ok()?, Uuid::try_parse(conversation_id).ok()?))
}

/// 대화 하나.
#[utoipa::path(
    get,
    path = "/v1/me/conversations/{conversation_id}",
    operation_id = "myConversation",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    responses(
        (status = 200, description = "대화.", body = Conversation),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn my_one(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Path(conversation_id): Path<Uuid>,
) -> Answer<Json<Conversation>> {
    one(&state, Reader::Member(caller.member_id), conversation_id).await
}

/// The conversation as `reader` has it.
pub(super) async fn one(
    state: &AppState,
    reader: Reader<'_>,
    conversation_id: Uuid,
) -> Answer<Json<Conversation>> {
    Ok(Json(whose(state, reader, conversation_id).await?.1))
}

/// The same with whom staff see in it.
pub(super) async fn whose(
    state: &AppState,
    reader: Reader<'_>,
    conversation_id: Uuid,
) -> Answer<(Vec<Uuid>, Conversation)> {
    let mut reads = state.pool.acquire().await?;
    let mut row = theirs(&mut reads, reader, conversation_id).await?;
    drop(reads);
    let members = std::mem::take(&mut row.members);
    let one = all_shown(state.vault.as_ref(), reader, vec![row])
        .await?
        .pop();
    Ok((members, one.context("a conversation was not shown")?))
}

/// 대화의 글들. 새 글은 `after` 로, 지난 글은 `before` 로 읽는다.
#[utoipa::path(
    get,
    path = "/v1/me/conversations/{conversation_id}/messages",
    operation_id = "myConversationMessages",
    params(("conversation_id" = Uuid, Path, description = "대화."), MessagesQuery),
    responses(
        (status = 200, description = "글들.", body = ConversationMessages),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn messages(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Path(conversation_id): Path<Uuid>,
    Query(query): Query<MessagesQuery>,
) -> Answer<Json<ConversationMessages>> {
    let reader = Reader::Member(caller.member_id);
    let (_, answer) = read(&state, reader, conversation_id, query).await?;
    Ok(Json(answer))
}

/// 이 대화에서 이 말이 든 글을 찾는다.
#[utoipa::path(
    get,
    path = "/v1/me/conversations/{conversation_id}/messages/search",
    operation_id = "searchMyConversation",
    params(("conversation_id" = Uuid, Path, description = "대화."), MessageSearchQuery),
    responses(
        (status = 200, description = "찾은 글들.", body = FoundMessages),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn search(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Path(conversation_id): Path<Uuid>,
    Query(query): Query<MessageSearchQuery>,
) -> Answer<Json<FoundMessages>> {
    let reader = Reader::Member(caller.member_id);
    let (_, answer) = found(&state, reader, conversation_id, &query.q).await?;
    Ok(Json(answer))
}

/// 글을 쓴다. 먼저 올려 둔 사진을 함께 보낼 수 있다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/messages",
    operation_id = "sendMessage",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("Idempotency-Key" = Uuid, Header, description = "화면이 글마다 만든 UUID. 같은 값으로 다시 보내면 처음 쓴 글이 온다."),
    ),
    request_body = NewMessage,
    responses(
        (status = 200, description = "보낸 글.", body = ConversationMessage),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니거나(`no_such_conversation`), 답하려는 글이 없거나 지워졌다(`no_such_message`)."),
        (status = 409, description = "대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄거나(`conversation_paused`), 같은 열쇠로 다른 글을 보냈다(`message_differs`)."),
        (status = 422, description = "사진이나 매물 없이 글이 비었거나 5000자가 넘는다(`message_invalid`). 사진이 30장을 넘거나(`too_many_photos`), 이 대화에 내가 올려 둔 사진이 아니거나 올린 지 12시간이 지났다(`photo_not_ready`). 함께 보낼 매물이 우리 매물이 아니거나 상대가 지금 볼 수 없다(`listing_not_shown`)."),
    )
)]
pub(crate) async fn say(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(conversation_id): Path<Uuid>,
    headers: HeaderMap,
    Json(new): Json<NewMessage>,
) -> Answer<Json<ConversationMessage>> {
    let writer = Reader::Member(caller.member_id);
    Ok(Json(
        send(&state, writer, conversation_id, key(&headers)?, &new).await?,
    ))
}

/// 내가 쓴 글을 지운다. 만나자고 한 글이면 그 약속은 취소된다. 보낸 지 24시간 안에만 되고, 사진까지 양쪽에서 바로 사라진다. 내용은 30일 동안 잠가 두고, 그 사이 상대가 신고하면 직원이 본다. 화면은 지우기 전에 이것을 한 줄로 알린다. 이미 지운 글이면 아무 일도 없다.
#[utoipa::path(
    delete,
    path = "/v1/me/conversations/{conversation_id}/messages/{number}",
    operation_id = "unsendMessage",
    extensions(("x-within-hours" = json!(super::UNSEND_HOURS)), ("x-kept-days" = json!(super::UNSENT_KEPT_DAYS))),
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("number" = i32, Path, description = "글의 순번."),
    ),
    responses(
        (status = 204, description = "지웠다."),
        (status = 404, description = "나의 대화가 아니거나(`no_such_conversation`), 내가 쓴 글이 아니다(`no_such_message`)."),
        (status = 409, description = "보낸 지 24시간이 지났다(`unsend_too_late`)."),
    )
)]
pub(crate) async fn unsay(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(message): Path<(Uuid, i32)>,
) -> Answer<StatusCode> {
    unsend(&state, Reader::Member(caller.member_id), message).await
}

/// 여기까지 읽었다. 이 대화의 알림도 읽은 것이 된다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/read",
    operation_id = "readConversation",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    request_body = ReadUpTo,
    responses(
        (status = 204, description = "읽었다고 적었다."),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn read_up_to(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Path(conversation_id): Path<Uuid>,
    Json(ReadUpTo { number }): Json<ReadUpTo>,
) -> Answer<StatusCode> {
    mark(
        &state,
        Reader::Member(caller.member_id),
        conversation_id,
        number,
    )
    .await
}

/// Marks `conversation_id` read up to `number` by `reader`.
pub(super) async fn mark(
    state: &AppState,
    reader: Reader<'_>,
    conversation_id: Uuid,
    number: i32,
) -> Answer<StatusCode> {
    let mut tx = state.pool.begin().await?;
    let row = theirs(&mut tx, reader, conversation_id).await?;
    store::read_up_to(&mut tx, &row, reader, number).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Does `what` to `conversation_id` for `member_id`'s side: the conversation after it.
async fn alter(
    state: &AppState,
    member_id: Uuid,
    conversation_id: Uuid,
    what: Move,
) -> Answer<Json<Conversation>> {
    let mut tx = state.pool.begin().await?;
    let reader = Reader::Member(member_id);
    // One for a buyer is blocked with every other from that brokerage, which is not on its row.
    if matches!(what, Move::Block | Move::Unblock)
        && theirs_to_answer(&mut tx, reader, conversation_id)
            .await?
            .for_a_buyer
    {
        let refused = matches!(what, Move::Block);
        brokerage::refuse_of(&mut tx, reader, conversation_id, refused).await?;
        tx.commit().await?;
        return one(state, Reader::Member(member_id), conversation_id).await;
    }
    store::hold(&mut tx, conversation_id).await?;
    let row = theirs_to_answer(&mut tx, reader, conversation_id).await?;
    if matches!(what, Move::Reopen) && row.state != Standing::Open && !row.mine_to_open {
        if let Some(shut) = shut(row.state) {
            return Err(shut.into());
        }
    }
    // Said before nothing more may be.
    if matches!(what, Move::Close | Move::Block) {
        visit::call_off(&mut tx, reader, &row, None).await?;
    }
    store::alter(&mut tx, &row, what).await?;
    tx.commit().await?;
    one(state, Reader::Member(member_id), conversation_id).await
}

/// 대화를 닫는다. 읽을 수는 있고, 다시 열 때까지 서로 글을 쓸 수 없다. 앞으로 만나기로 한 약속은 취소되고 상대가 안다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/close",
    operation_id = "closeConversation",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    responses(
        (status = 200, description = "닫힌 대화.", body = Conversation),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn close(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(conversation_id): Path<Uuid>,
) -> Answer<Json<Conversation>> {
    alter(&state, caller.member_id, conversation_id, Move::Close).await
}

/// 내가 닫았거나 오래 조용해서 닫힌 대화를 다시 연다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/reopen",
    operation_id = "reopenConversation",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    responses(
        (status = 200, description = "다시 열린 대화.", body = Conversation),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
        (status = 409, description = "상대가 닫았거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄다(`conversation_paused`)."),
    )
)]
pub(crate) async fn reopen(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(conversation_id): Path<Uuid>,
) -> Answer<Json<Conversation>> {
    alter(&state, caller.member_id, conversation_id, Move::Reopen).await
}

/// 상대를 차단한다. 풀 때까지 서로 글을 쓸 수 없다. 앞으로 만나기로 한 약속은 취소되고 상대가 안다. 매수자를 대신한 중개법인의 대화(`for_a_buyer`)면 그 중개법인의 연락을 그만 받는다: 다른 매수자를 대신한 대화도 모두 막히고, 번호도 나가지 않고, 나의 사업자의 매물에 중개를 맡길 수 없다. 매수자가 직접 보내는 글은 그대로 온다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/block",
    operation_id = "blockConversation",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    responses(
        (status = 200, description = "차단한 대화.", body = Conversation),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn block(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(conversation_id): Path<Uuid>,
) -> Answer<Json<Conversation>> {
    alter(&state, caller.member_id, conversation_id, Move::Block).await
}

/// 내가 한 차단을 푼다. 매수자를 대신한 중개법인의 대화면 그 중개법인의 연락을 모두 다시 받는다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/unblock",
    operation_id = "unblockConversation",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    responses(
        (status = 200, description = "차단을 푼 대화. 상대도 차단했으면 차단된 채다.", body = Conversation),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
    )
)]
pub(crate) async fn unblock(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(conversation_id): Path<Uuid>,
) -> Answer<Json<Conversation>> {
    alter(&state, caller.member_id, conversation_id, Move::Unblock).await
}
