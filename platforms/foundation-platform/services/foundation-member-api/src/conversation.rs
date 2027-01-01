//! What a member writes to whoever holds a listing, and to the agent of their request for help buying, and what is written back.
//!
//! A conversation is about one listing or one request, and has a side who looks for a place and a side who has it. A
//! business's and an office's is everyone's who is in it. The agents of the brokerage that takes requests read and write
//! theirs as staff ([`staff`]), and may begin one with who lists a listing themselves, for a buyer who left it to them.

pub mod alias;
pub mod brokerage;
pub mod http;
pub mod photo;
pub mod report;
pub mod saved;
pub mod staff;
pub mod store;
pub mod typing;
pub mod visit;

use std::collections::BTreeMap;

use anyhow::Context as _;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, TimeDelta, Utc};
use foundation_shared_kernel::{
    ConversationId, ConversationPhotoId, DealRequestId, IdempotencyKey, ListingId, MemberId,
    MessageId,
};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};
use service_shell::{access::StaffMember, commit};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{contract, deal, inbox, refusal::Reason, vault::Vault, Answer, AppState};

/// How many conversations a member may begin in a day: far past what a person looking for a place does.
pub const BEGUN_A_DAY: i64 = 200;
/// The most characters of a message.
const MOST_WORDS: usize = 5000;
/// How long after it was sent its writer may take a message back.
const UNSEND_HOURS: i32 = 24;
/// How long one taken back is kept, for the other side may still report it.
pub const UNSENT_KEPT_DAYS: i32 = 30;
/// The most messages of an answer.
const MOST_MESSAGES: i64 = 50;
/// How many of the newest messages go with the news that a conversation changed: more than are said before one is heard.
const NEWEST: i64 = 3;
/// How many messages a search opens at a time: it holds no more of a long conversation than these.
const SEARCHED_AT_ONCE: i64 = 1000;
/// How many members' messages are opened at once.
const OPENED_AT_ONCE: usize = 10;
/// The most characters of the message another answers that are said with it.
const QUOTED: usize = 100;
/// The vault's column of a message's words.
const WORDS: &str = "conversation_words";

/// 대화에서 찾을 말.
// No `Debug`: a person's words.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MessageSearchQuery {
    /// 찾을 말. 큰 글자와 작은 글자는 가리지 않고, 비었으면 아무것도 나오지 않는다.
    pub q: String,
}

/// 대화에서 찾은 글들. 앞뒤의 글은 `myConversationMessages` 의 `before` 와 `after` 로 읽는다.
// No `Debug`: persons' words.
#[derive(Serialize, ToSchema)]
pub struct FoundMessages {
    /// 찾은 글들 가운데 새것 50개까지, 순번 차례로. 지운 글은 나오지 않는다.
    pub messages: Vec<ConversationMessage>,
    /// 더 오래된 것이 있다.
    pub more: bool,
}

/// 대화의 상태.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = ConversationState)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// 열림. 글을 쓸 수 있다.
    Open,
    /// 닫힘. 한쪽이 닫았거나, 매물의 대화가 90일 동안 조용했다.
    Closed,
    /// 한쪽이 상대를 차단했다.
    Blocked,
    /// 멈춤. 한쪽이 지금 답할 수 없다: 정지되었거나 탈퇴한 회원, 영업 중이 아닌 곳, 끝났거나 다시 동의를 기다리는 의뢰, 매수자가 더는 중개를 맡기지 않은 매물.
    Paused,
}

/// Which side of a conversation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Who looks for a place.
    Seeker,
    /// Who has it, or finds it.
    Holder,
}

/// 상대가 누구인가.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ConversationWith {
    /// 중개사무소.
    Brokerage,
    /// 사업자.
    Business,
    /// 회원 한 사람.
    Member,
}

/// Who reads or writes.
#[derive(Clone, Copy, Debug)]
pub enum Reader<'a> {
    /// A member, of whichever side they are.
    Member(MemberId),
    /// An agent of the brokerage that takes requests.
    Staff(&'a StaffMember),
}

/// 대화 하나.
// No `Debug`: the last words are a person's.
#[derive(Serialize, ToSchema)]
pub struct Conversation {
    /// 대화.
    #[schema(value_type = uuid::Uuid)]
    pub conversation_id: ConversationId,
    /// 어느 매물에 관한 대화인가. 의뢰의 대화면 null.
    #[schema(required = true)]
    pub listing: Option<ConversationListing>,
    /// 어느 의뢰에 관한 대화인가. 매물의 대화면 null이고, 매수자를 대신한 대화면 직원에게만 나온다.
    #[schema(required = true)]
    pub request: Option<ConversationRequest>,
    /// 중개법인이 이 매물을 찾는 매수자를 대신해 올린 사람에게 연락한 대화다. 화면은 첫 글 위에 왜 온 연락인지 적는다.
    pub for_a_buyer: bool,
    /// 상대.
    pub other: ConversationOther,
    /// 정해진 약속 가운데 곧 올 것, 오늘 지난 것까지. 화면은 대화 맨 위에 보인다. 없으면 null.
    #[schema(required = true)]
    pub visit: Option<visit::ComingVisit>,
    /// 마지막 글. 아직 없으면 null.
    #[schema(required = true)]
    pub last_message: Option<LastMessage>,
    /// 상대가 쓴 글 가운데 읽지 않은 수.
    pub unread: i64,
    /// 상태.
    pub state: State,
    /// 닫히거나 차단된 대화를 내가 다시 열 수 있다. 상대가 닫거나 차단했거나, 읽기만 하는 사람이면 false.
    pub mine_to_open: bool,
    /// 나는 이 대화를 읽기만 한다: 사무소의 중개보조원이다. 글쓰기, 닫기, 다시 열기, 차단은 모두 `brokers_only` 로 거절되고, 읽어도 사무소가 읽은 것이 되지 않는다.
    pub read_only: bool,
}

/// 대화하는 매물.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct ConversationListing {
    /// 매물.
    #[schema(value_type = uuid::Uuid)]
    pub listing_id: ListingId,
    /// 분류(매물 계약의 `category`).
    #[schema(required = true)]
    pub category: Option<String>,
    /// 맨 앞 필지의 주소. 매물을 찾는 회원이 지금 그 매물을 열어 볼 수 없으면 없다.
    #[schema(required = true)]
    pub address: Option<String>,
    /// 첫 사진의 객체 키. 전체 공개된 매물에만 있다.
    #[schema(required = true)]
    pub photo: Option<String>,
    /// 지금 나와 있는 매물이다.
    pub published: bool,
}

/// 대화하는 의뢰.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct ConversationRequest {
    /// 의뢰.
    #[schema(value_type = uuid::Uuid)]
    pub request_id: DealRequestId,
    /// 사람이 부르는 의뢰 번호.
    pub number: i64,
    /// 무엇에 쓸 곳인가.
    pub purpose: deal::Purpose,
    /// 조건.
    pub conditions: deal::Conditions,
}

/// 대화의 상대.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ConversationOther {
    /// 누구인가.
    pub kind: ConversationWith,
    /// 중개사무소면 상호, 아니면 별명. 지워진 회원이면 null.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 대화가 시작된 뒤 담당하는 사람이 바뀐 때. 담당하던 사람이 떠나면 그때부터 대표가 이어받고, 매물을 다른 사람에게 넘기면 그 사람이 받는다. 화면은 이때의 자리에 담당하는 분이 바뀌었다고 적는다. 바뀌지 않았으면 null.
    #[schema(required = true)]
    pub changed_at: Option<DateTime<Utc>>,
    /// 바뀐 뒤 지금 담당하는 사람. 상대가 중개사무소일 때만 있다. 바뀌지 않았거나, 상대가 사업자나 회원이거나, 이름을 모르면 null.
    #[schema(required = true)]
    pub changed_to: Option<ConversationAuthor>,
}

/// 마지막 글.
// No `Debug`: a person's words.
#[derive(Serialize, ToSchema)]
pub struct LastMessage {
    /// 글. 사진만 보냈으면 비어 있다. 직원에게는 회원이 다시 동의해야 하거나 동의를 거둔 의뢰의 것이면 null.
    #[schema(required = true)]
    pub text: Option<String>,
    /// 함께 보낸 사진의 수. `text` 가 null 이면 0.
    pub photos: i64,
    /// 보낸 사람이 지웠다. 화면은 "지운 글이에요"라고 적는다. `text` 는 비고 `photos` 는 0이다.
    pub unsent: bool,
    /// 약속에 관한 글이면 한 일. 아니면 null.
    #[schema(required = true)]
    pub visit: Option<visit::MessageVisit>,
    /// 매물을 보냈다. 화면은 글이 비었으면 "매물을 보냈어요"라고 적는다.
    pub listing: bool,
    /// 우리 쪽이 썼다.
    pub mine: bool,
    /// 쓴 때.
    pub sent_at: DateTime<Utc>,
}

/// 글 하나.
// No `Debug`: a person's words.
#[derive(Serialize, ToSchema)]
pub struct ConversationMessage {
    /// 대화 안의 순번. 1부터이고, 지워진 회원의 글이나 지운 지 오래된 글이 있던 번호는 빈다.
    pub number: i32,
    /// 우리 쪽이 썼다.
    pub mine: bool,
    /// 바로 내가 썼다. 같은 쪽의 동료가 쓴 글이면 false 다. 지우기는 내가 쓴 글에만 된다.
    pub by_me: bool,
    /// 바로 내가 쓴 글이면 보낼 때의 `Idempotency-Key`. 화면은 이것으로 아직 답을 기다리는 제 글과 맞춘다. 아니면 null.
    #[schema(required = true)]
    #[schema(value_type = Option<uuid::Uuid>)]
    pub idempotency_key: Option<IdempotencyKey>,
    /// 중개사무소의 글이면 쓴 사람. 이름을 모르면 null 이고, 화면은 사무소 이름만 적는다.
    #[schema(required = true)]
    pub author: Option<ConversationAuthor>,
    /// 글. 사진만 보냈으면 비어 있다.
    pub text: String,
    /// 함께 보낸 사진, 보낸 차례대로.
    pub photos: Vec<photo::ConversationPhoto>,
    /// 보낸 사람이 지웠다. 화면은 "지운 글이에요"라고 적는다. `text` 와 `photos` 는 비어 있다. 지운 지 30일이 지나면 그 순번이 빈다.
    pub unsent: bool,
    /// 내가 지울 수 있는 글이면 언제까지 지울 수 있나. 그때가 지났으면 지울 수 없다. 남이 쓴 글, 이미 지운 글, 약속에 답한 글이면 null.
    #[schema(required = true)]
    pub unsend_until: Option<DateTime<Utc>>,
    /// 약속에 관한 글이면 한 일. 아니면 null. 약속의 지금 상태는 `ConversationMessages` 의 `visits` 에 있다.
    #[schema(required = true)]
    pub visit: Option<visit::MessageVisit>,
    /// 함께 보낸 매물, 지금 그대로. 없으면 null.
    #[schema(required = true)]
    pub listing: Option<ConversationListing>,
    /// 어느 글에 한 답장인가. 답장이 아니거나 그 글이 없어졌으면 null.
    #[schema(required = true)]
    pub reply_to: Option<RepliedMessage>,
    /// 쓴 때.
    pub sent_at: DateTime<Utc>,
}

/// 답장이 가리키는 글.
// No `Debug`: a person's words.
#[derive(Serialize, ToSchema)]
pub struct RepliedMessage {
    /// 순번.
    pub number: i32,
    /// 우리 쪽이 썼다.
    pub mine: bool,
    /// 앞의 100자까지. 사진이나 매물만 보냈거나 지운 글이면 비어 있다.
    pub text: String,
    /// 함께 보낸 사진의 수.
    pub photos: i64,
    /// 매물을 보낸 글이다.
    pub listing: bool,
    /// 보낸 사람이 지웠다. 화면은 "지운 글이에요"라고 적는다.
    pub unsent: bool,
}

/// 중개사무소에서 글을 쓰거나 담당하는 사람.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct ConversationAuthor {
    /// 이름.
    pub name: String,
    /// 중개사 명부의 구분(공인중개사, 중개보조원 …). 명부에서 확인하지 못했으면 null 이고, 화면은 "중개사 명부 확인 전"이라고 적는다.
    #[schema(required = true)]
    pub division: Option<String>,
}

/// 한 대화의 글들, 순번 차례로.
// No `Debug`: persons' words.
#[derive(Serialize, ToSchema)]
pub struct ConversationMessages {
    /// 글들. 앞의 것부터.
    pub messages: Vec<ConversationMessage>,
    /// 묻는 쪽(`after` 면 뒤, 아니면 앞)에 글이 더 있다.
    pub more: bool,
    /// 이 대화에서 지금까지 지운 글의 순번 모두, 이 답에 없는 글의 것도. 화면은 이미 받아 둔 글도 이것을 보고 지운다.
    pub unsent: Vec<i32>,
    /// 이 대화의 약속 모두의 지금 상태, 제안한 차례대로. 화면은 이미 받아 둔 글의 것도 이것을 보고 고친다.
    pub visits: Vec<visit::ConversationVisit>,
    /// 상대가 이 순번까지 읽었다.
    pub other_read: i32,
    /// 상태.
    pub state: State,
    /// `Conversation` 의 `mine_to_open` 과 같다.
    pub mine_to_open: bool,
    /// `Conversation` 의 `read_only` 와 같다.
    pub read_only: bool,
}

/// 바뀐 대화를 지금 읽은 것. 열린 화면은 이것으로 가진 값을 고치고, 다시 읽지 않는다.
// No `Debug`: persons' words.
#[derive(Serialize, ToSchema)]
pub struct ConversationNow {
    /// 대화, 목록의 한 줄 그대로.
    pub conversation: Conversation,
    /// 가장 새 글 몇 개. 화면이 가진 마지막 글과 맨 앞 글 사이의 순번이 비면 화면이 그 사이를 읽는다.
    pub messages: ConversationMessages,
    /// 배지의 세 수. 정지된 회원이면 null.
    #[schema(required = true, value_type = Option<contract::UnreadNotifications>)]
    pub unread: Option<serde_json::Value>,
}

/// 어느 글들을 볼까. 둘 다 없으면 가장 새 글들.
#[derive(Clone, Copy, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct MessagesQuery {
    /// 이 순번보다 뒤의 글, 바로 뒤부터.
    #[param(minimum = 0)]
    after: Option<i32>,
    /// 이 순번보다 앞의 글, 바로 앞부터. `after` 와 함께 쓰지 않는다.
    #[param(minimum = 1)]
    before: Option<i32>,
    /// 많아야 몇 개. 없으면 50, 50 까지.
    #[param(minimum = 1, maximum = 50)]
    limit: Option<i64>,
}

/// 새 글.
// No `Debug`: a person's words.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewMessage {
    /// 글. 사진이나 매물을 함께 보내면 비어 있어도 된다.
    #[schema(max_length = 5000)]
    pub text: String,
    /// 함께 보낼 사진, 보일 차례대로. 이 대화에 내가 올렸고 아직 보내지 않은 것만 된다.
    #[serde(default)]
    #[schema(max_items = 30)]
    #[schema(value_type = Vec<uuid::Uuid>)]
    pub photo_ids: Vec<ConversationPhotoId>,
    /// 함께 보낼 매물. 매물의 대화에서 매물을 맡은 쪽이 자기 매물만 보내고, 상대가 지금 볼 수 있는 것만 된다.
    #[serde(default)]
    #[schema(value_type = Option<uuid::Uuid>)]
    pub listing_id: Option<ListingId>,
    /// 이 순번의 글에 답한다.
    #[serde(default)]
    pub reply_to: Option<i32>,
}

/// What a message is sent with beside its words.
#[derive(Clone, Copy, Default)]
struct Attached<'a> {
    photo_ids: &'a [ConversationPhotoId],
    /// When it proposes to meet: its words are where.
    visit_at: Option<DateTime<Utc>>,
    listing_id: Option<ListingId>,
    /// The number of the message it answers.
    reply_to: Option<i32>,
}

/// 여기까지 읽었다.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadUpTo {
    /// 읽은 마지막 글의 순번.
    #[schema(minimum = 0)]
    pub number: i32,
}

/// `text` as it is kept: trimmed, something and not too much.
fn words(text: &str) -> Result<&str, Reason> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MOST_WORDS {
        return Err(Reason::MessageInvalid);
    }
    Ok(text)
}

/// `text` sent with what is `attached`, as it is kept: with photos or a listing it may say nothing.
fn words_with<'a>(text: &'a str, attached: Attached<'_>) -> Result<&'a str, Reason> {
    if attached.photo_ids.len() > photo::MOST_PHOTOS {
        return Err(Reason::TooManyPhotos);
    }
    let shows = !attached.photo_ids.is_empty() || attached.listing_id.is_some();
    if shows && text.trim().is_empty() {
        return Ok("");
    }
    words(text)
}

/// Why nothing can be written in a conversation that stands so.
const fn shut(state: State) -> Option<Reason> {
    match state {
        State::Open => None,
        State::Closed => Some(Reason::ConversationClosed),
        State::Blocked => Some(Reason::ConversationBlocked),
        State::Paused => Some(Reason::ConversationPaused),
    }
}

/// The words of messages by the message, given whose key each is sealed with, its id and its words: a member's key is asked
/// once for all of theirs.
async fn opened(
    vault: &dyn Vault,
    sealed: Vec<(MemberId, MessageId, Vec<u8>)>,
) -> anyhow::Result<BTreeMap<MessageId, String>> {
    let mut theirs: BTreeMap<MemberId, Vec<(Uuid, Vec<u8>)>> = BTreeMap::new();
    for (key_member_id, message_id, words) in sealed {
        theirs
            .entry(key_member_id)
            .or_default()
            .push((message_id.as_uuid(), words));
    }
    let opening: Vec<_> = theirs
        .into_iter()
        .map(|(key_member_id, sealed)| async move {
            let words = vault.open_all(key_member_id, WORDS, &sealed).await?;
            anyhow::Ok(
                sealed
                    .into_iter()
                    .map(|(id, _)| MessageId::new(id))
                    .zip(words),
            )
        })
        .collect();
    let opened: Vec<_> = stream::iter(opening)
        .buffered(OPENED_AT_ONCE)
        .try_collect()
        .await?;
    Ok(opened.into_iter().flatten().collect())
}

/// `rows` as their reader sees them.
// shortcut: a list asks S3 and KMS once for each member who wrote last; keep the words opened a moment when it is measured slow.
async fn all_shown(
    vault: &dyn Vault,
    reader: Reader<'_>,
    rows: Vec<store::Row>,
) -> anyhow::Result<Vec<Conversation>> {
    let shut = |row: &store::Row| matches!(reader, Reader::Staff(_)) && row.undisclosed;
    let told = rows
        .iter()
        .filter(|row| !shut(row))
        .flat_map(|row| {
            [
                (row.last_key, row.last_id, row.last_words.clone()),
                (row.visit_key, row.visit_id, row.visit_words.clone()),
            ]
        })
        .filter_map(|(key, id, words)| Some((key?, id?, words?)))
        .collect();
    let mut words = opened(vault, told).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let shut = shut(&row);
            Conversation {
                conversation_id: row.conversation_id,
                listing: row.listing.map(|listing| listing.0),
                request: row.request.map(|request| request.0),
                for_a_buyer: row.for_a_buyer,
                other: ConversationOther {
                    kind: row.other_kind,
                    name: row.other_name,
                    changed_at: row.other_changed_at,
                    changed_to: row.other_changed_to.map(|person| person.0),
                },
                visit: row
                    .visit_number
                    .zip(row.visit_at)
                    .map(|(number, starts_at)| visit::ComingVisit {
                        number,
                        starts_at,
                        place: row.visit_id.and_then(|id| words.get(&id).cloned()),
                    }),
                last_message: row.last_id.zip(row.last_at).map(|(message_id, sent_at)| {
                    // One taken back, or that says what was done to a visit, has no words.
                    let text = if row.last_words.is_none() {
                        Some(String::new())
                    } else {
                        words.remove(&message_id)
                    };
                    LastMessage {
                        photos: text.as_ref().map_or(0, |_| row.last_photos),
                        text,
                        unsent: row.last_unsent,
                        visit: row.last_visit.filter(|_| !shut).map(|did| did.0),
                        listing: row.last_listing && !shut,
                        mine: row.last_side == Some(row.side),
                        sent_at,
                    }
                }),
                unread: row.unread,
                state: row.state,
                mine_to_open: row.mine_to_open,
                read_only: row.read_only,
            }
        })
        .collect())
}

/// `rows` as the side `side` sees them, `reader` who reads.
async fn all_told(
    vault: &dyn Vault,
    (side, reader): (Side, Reader<'_>),
    rows: Vec<store::MessageRow>,
) -> anyhow::Result<Vec<ConversationMessage>> {
    let me = store::name(reader);
    let sealed = rows
        .iter()
        .flat_map(|row| {
            let of = row.replied.as_ref().map(|replied| &replied.0);
            [
                (Some(row.key_member_id), Some(row.message_id), &row.words),
                (
                    of.map(|of| of.key_member_id),
                    of.map(|of| of.message_id),
                    &row.replied_words,
                ),
            ]
        })
        .filter_map(|(key, id, words)| Some((key?, id?, words.clone()?)))
        .collect();
    let words = opened(vault, sealed).await?;
    rows.into_iter()
        .map(|row| {
            Ok(ConversationMessage {
                number: row.number,
                mine: row.side == side,
                by_me: row.writer == me,
                idempotency_key: (row.writer == me).then_some(row.idempotency_key),
                author: row.author.map(|author| author.0),
                // One with no words is shut to who reads, or says what was done to a visit.
                text: if row.words.is_none() {
                    String::new()
                } else {
                    words
                        .get(&row.message_id)
                        .cloned()
                        .context("a message did not open")?
                },
                photos: row.photos.0,
                unsent: row.unsent,
                unsend_until: (row.writer == me && row.unsendable)
                    .then(|| row.recorded_at + TimeDelta::hours(UNSEND_HOURS.into())),
                visit: row.visit.map(|did| did.0),
                listing: row.listing.map(|listing| {
                    let mut listing = listing.0;
                    if side == Side::Seeker && !row.listing_open {
                        listing.address = None;
                    }
                    listing
                }),
                reply_to: row.replied.map(|replied| RepliedMessage {
                    number: replied.number,
                    mine: replied.side == side,
                    text: words
                        .get(&replied.message_id)
                        .map(|text| text.chars().take(QUOTED).collect())
                        .unwrap_or_default(),
                    photos: replied.photos,
                    listing: replied.listing,
                    unsent: replied.unsent,
                }),
                sent_at: row.recorded_at,
            })
        })
        .collect()
}

/// The conversation `conversation_id` as `reader` has it; one they are on no side of is none.
async fn theirs(
    reads: &mut sqlx::PgConnection,
    reader: Reader<'_>,
    conversation_id: ConversationId,
) -> Answer<store::Row> {
    Ok(store::one(reads, reader, conversation_id)
        .await?
        .ok_or(Reason::NoSuchConversation)?)
}

/// The same, for `reader` to write in or change: an assistant of its office may not.
async fn theirs_to_answer(
    reads: &mut sqlx::PgConnection,
    reader: Reader<'_>,
    conversation_id: ConversationId,
) -> Answer<store::Row> {
    let row = theirs(reads, reader, conversation_id).await?;
    if row.read_only {
        return Err(Reason::BrokersOnly.into());
    }
    Ok(row)
}

/// The same, for `reader` to read the words of: staff may not while who asked them has yet to agree again.
async fn theirs_to_read(
    reads: &mut sqlx::PgConnection,
    reader: Reader<'_>,
    conversation_id: ConversationId,
) -> Answer<store::Row> {
    let row = theirs(reads, reader, conversation_id).await?;
    if matches!(reader, Reader::Staff(_)) && row.undisclosed {
        return Err(Reason::ConsentRequired.into());
    }
    Ok(row)
}

/// The newest messages of `conversation_id` whose words hold `words`, whatever the case.
async fn found(
    state: &AppState,
    reader: Reader<'_>,
    conversation_id: ConversationId,
    words: &str,
) -> Answer<FoundMessages> {
    let words = words.trim().to_lowercase();
    let most = usize::try_from(MOST_MESSAGES).context("a page")?;
    let vault = state.vault.as_ref();
    let mut reads = state.pool.acquire().await?;
    let row = theirs_to_read(&mut reads, reader, conversation_id).await?;
    drop(reads);
    let (mut numbers, mut before) = (Vec::new(), None);
    // The words are sealed, so each is opened to look in it: the newest first, until there are enough.
    while !words.is_empty() && numbers.len() <= most {
        let mut reads = state.pool.acquire().await?;
        let mut page =
            store::words_before(&mut reads, conversation_id, before, SEARCHED_AT_ONCE).await?;
        drop(reads);
        let Some(oldest) = page.last() else { break };
        before = Some(oldest.number);
        let sealed = page
            .iter_mut()
            .map(|said| {
                (
                    said.key_member_id,
                    said.message_id,
                    std::mem::take(&mut said.words),
                )
            })
            .collect();
        let told = opened(vault, sealed).await?;
        numbers.extend(page.iter().filter_map(|said| {
            let holds = told.get(&said.message_id)?.to_lowercase().contains(&words);
            holds.then_some(said.number)
        }));
    }
    let more = numbers.len() > most;
    numbers.truncate(most);
    let mut reads = state.pool.acquire().await?;
    let rows = store::messages_of(&mut reads, conversation_id, &numbers).await?;
    drop(reads);
    let messages = all_told(vault, (row.side, reader), rows).await?;
    Ok(FoundMessages { messages, more })
}

/// The messages of `conversation_id` that `query` asks.
async fn read(
    state: &AppState,
    reader: Reader<'_>,
    conversation_id: ConversationId,
    query: MessagesQuery,
) -> Answer<(store::Row, ConversationMessages)> {
    let most = query.limit.unwrap_or(MOST_MESSAGES).clamp(1, MOST_MESSAGES);
    let mut reads = state.pool.acquire().await?;
    let row = theirs_to_read(&mut reads, reader, conversation_id).await?;
    // One more than asked tells whether there are more.
    let mut rows = match query.after {
        Some(after) => store::messages_after(&mut reads, conversation_id, after, most + 1).await?,
        None => store::messages_before(&mut reads, conversation_id, query.before, most + 1).await?,
    };
    let unsent = store::unsent(&mut reads, conversation_id).await?;
    let visits = visit::all(&mut reads, conversation_id).await?;
    // Opening asks S3 and KMS: no connection waits with it.
    drop(reads);
    let asked = usize::try_from(most).context("a page")?;
    let more = rows.len() > asked;
    rows.truncate(asked);
    if query.after.is_none() {
        rows.reverse();
    }
    let answer = ConversationMessages {
        messages: all_told(state.vault.as_ref(), (row.side, reader), rows).await?,
        more,
        unsent,
        visits,
        other_read: row.other_read,
        state: row.state,
        mine_to_open: row.mine_to_open,
        read_only: row.read_only,
    };
    Ok((row, answer))
}

/// Whether the member `member_id` may read `conversation_id` now.
pub(crate) async fn may_read(
    state: &AppState,
    member_id: MemberId,
    conversation_id: ConversationId,
) -> sqlx::Result<bool> {
    let mut reads = state.pool.acquire().await?;
    let row = store::one(&mut reads, Reader::Member(member_id), conversation_id).await?;
    Ok(row.is_some())
}

/// What the member `member_id`, who may act or not, reads of `conversation_id` now: each part as its own read answers it.
pub(crate) async fn now(
    state: &AppState,
    (member_id, acts): (MemberId, bool),
    conversation_id: ConversationId,
) -> Answer<ConversationNow> {
    let reader = Reader::Member(member_id);
    let newest = MessagesQuery {
        after: None,
        before: None,
        limit: Some(NEWEST),
    };
    let (row, messages) = read(state, reader, conversation_id, newest).await?;
    let conversation = all_shown(state.vault.as_ref(), reader, vec![row])
        .await?
        .pop()
        .context("a conversation was not shown")?;
    let unread = if acts {
        Some(inbox::badges(state, member_id).await?)
    } else {
        None
    };
    Ok(ConversationNow {
        conversation,
        messages,
        unread,
    })
}

/// `text` written by `writer`, sealed with `key_member_id`'s key, for a message to be.
async fn sealed(
    state: &AppState,
    key_member_id: MemberId,
    text: &str,
) -> anyhow::Result<store::Sealed> {
    let message_id = MessageId::now_v7();
    Ok(store::Sealed {
        message_id,
        words: state
            .vault
            .seal(key_member_id, WORDS, message_id.as_uuid(), text)
            .await?,
    })
}

/// The id a screen gives a message (`Idempotency-Key`), which it knows it by when it reads it back.
fn key(headers: &HeaderMap) -> Result<IdempotencyKey, Reason> {
    headers
        .get("idempotency-key")
        .and_then(|key| key.to_str().ok()?.parse().ok())
        .ok_or(Reason::BadIdempotencyKey)
}

/// Adds the message to `conversation_id` in `tx` with what is `attached` and tells the other side: its number.
async fn write(
    tx: &mut sqlx::PgConnection,
    writer: Reader<'_>,
    conversation_id: ConversationId,
    sealed: &store::Sealed,
    attached: Attached<'_>,
    idempotency_key: IdempotencyKey,
) -> Answer<i32> {
    // Before the conversation is held: who agrees again holds the request first, then its conversation.
    if let Reader::Member(member_id) = writer {
        deal::validity::answered_by_writing(tx, member_id, conversation_id).await?;
    }
    // Whoever closes, blocks or writes holds the row, so one comes after another.
    store::hold(tx, conversation_id).await?;
    let row = theirs_to_answer(tx, writer, conversation_id).await?;
    if let Some(shut) = shut(row.state) {
        return Err(shut.into());
    }
    if let Some(listing_id) = attached.listing_id {
        if !store::may_show(tx, &row, listing_id).await? {
            return Err(Reason::ListingNotShown.into());
        }
    }
    if let Some(number) = attached.reply_to {
        if !store::may_answer(tx, conversation_id, number).await? {
            return Err(Reason::NoSuchMessage.into());
        }
    }
    let message_id = sealed.message_id;
    let said = store::Said {
        message_id,
        words: Some(&sealed.words),
        step: None,
        listing_id: attached.listing_id,
        reply_to: attached.reply_to,
        idempotency_key,
    };
    let number = store::add(tx, &row, writer, &said).await?;
    photo::sent(tx, conversation_id, writer, message_id, attached.photo_ids).await?;
    if let Some(starts_at) = attached.visit_at {
        visit::proposed(tx, conversation_id, message_id, starts_at).await?;
    }
    store::tell_other_side(tx, &row).await?;
    Ok(number)
}

/// The message `number` of `conversation_id`, as the one who wrote it reads it.
async fn as_written(
    state: &AppState,
    conversation_id: ConversationId,
    seen: (Side, Reader<'_>),
    number: i32,
) -> Answer<ConversationMessage> {
    let mut reads = state.pool.acquire().await?;
    let row = store::message(&mut reads, conversation_id, number)
        .await?
        .context("a message just written is gone")?;
    drop(reads);
    let told = all_told(state.vault.as_ref(), seen, vec![row]).await?.pop();
    Ok(told.context("a message was not told")?)
}

/// Writes `new` in `conversation_id`.
async fn send(
    state: &AppState,
    writer: Reader<'_>,
    conversation_id: ConversationId,
    idempotency_key: IdempotencyKey,
    new: &NewMessage,
) -> Answer<ConversationMessage> {
    let attached = Attached {
        photo_ids: &new.photo_ids,
        visit_at: None,
        listing_id: new.listing_id,
        reply_to: new.reply_to,
    };
    let text = words_with(&new.text, attached)?;
    sent(
        state,
        writer,
        conversation_id,
        idempotency_key,
        text,
        attached,
    )
    .await
}

/// Writes `text` in `conversation_id` with what is `attached`.
async fn sent(
    state: &AppState,
    writer: Reader<'_>,
    conversation_id: ConversationId,
    idempotency_key: IdempotencyKey,
    text: &str,
    attached: Attached<'_>,
) -> Answer<ConversationMessage> {
    let mut reads = state.pool.acquire().await?;
    let row = theirs_to_answer(&mut reads, writer, conversation_id).await?;
    drop(reads);
    if matches!(writer, Reader::Staff(_)) && row.undisclosed {
        return Err(Reason::ConsentRequired.into());
    }
    let key_member_id = match writer {
        Reader::Member(member_id) => member_id,
        Reader::Staff(_) => row.seeker_member_id,
    };
    // Sealing asks S3 and KMS, so it is done before the transaction.
    let sealed = sealed(state, key_member_id, text).await?;
    let mut tx = state.pool.begin().await?;
    let number = write(
        &mut tx,
        writer,
        conversation_id,
        &sealed,
        attached,
        idempotency_key,
    )
    .await?;
    commit(tx).await?;
    as_written(state, conversation_id, (row.side, writer), number).await
}

/// Takes back the message `number` of `conversation_id`, which `writer` wrote within a day: neither side reads it again,
/// and the visit it proposes is called off.
async fn unsend(
    state: &AppState,
    writer: Reader<'_>,
    (conversation_id, number): (ConversationId, i32),
) -> Answer<StatusCode> {
    let mut tx = state.pool.begin().await?;
    store::hold(&mut tx, conversation_id).await?;
    let row = theirs(&mut tx, writer, conversation_id).await?;
    match store::unsend(&mut tx, writer, conversation_id, number).await? {
        None => return Err(Reason::NoSuchMessage.into()),
        Some(false) => return Err(Reason::UnsendTooLate.into()),
        Some(true) => visit::call_off(&mut tx, writer, &row, Some(number)).await?,
    }
    commit(tx).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use foundation_shared_kernel::{ConversationPhotoId, ListingId};
    use serde_json::{json, Value};
    use utoipa::PartialSchema;
    use uuid::Uuid;

    use super::{
        http::NewConversation, photo::MOST_PHOTOS, report, visit, words, words_with, Attached,
        NewMessage, MOST_WORDS,
    };

    /// The screens hold what is written to the numbers the document tells, and the macro takes only literals there.
    #[test]
    fn the_document_tells_the_limits_that_are_kept() -> Result<(), serde_json::Error> {
        fn told<T: PartialSchema>(at: &str) -> Result<Value, serde_json::Error> {
            let schema = serde_json::to_value(T::schema())?;
            Ok(schema.pointer(at).cloned().unwrap_or_default())
        }
        for (told, kept) in [
            (
                told::<NewMessage>("/properties/text/maxLength")?,
                MOST_WORDS,
            ),
            (
                told::<NewConversation>("/properties/text/maxLength")?,
                MOST_WORDS,
            ),
            (
                told::<NewMessage>("/properties/photo_ids/maxItems")?,
                MOST_PHOTOS,
            ),
            (
                told::<visit::NewVisit>("/properties/place/maxLength")?,
                visit::MOST_PLACE,
            ),
            (
                told::<report::NewConversationReport>("/properties/memo/maxLength")?,
                report::MOST_OF_MEMO,
            ),
        ] {
            assert_eq!(told, json!(kept));
        }
        Ok(())
    }

    #[test]
    fn a_message_says_something_and_not_too_much() {
        assert_eq!(words("  합성 글\n").ok(), Some("합성 글"));
        assert!(words(" \n ").is_err());
        assert!(words(&"가".repeat(MOST_WORDS)).is_ok());
        assert!(words(&"가".repeat(MOST_WORDS + 1)).is_err());
    }

    #[test]
    fn photos_or_a_listing_may_go_without_a_word_and_photos_are_not_too_many() {
        let photos = [ConversationPhotoId::new(Uuid::nil()); MOST_PHOTOS + 1];
        let with = |photo_ids| Attached {
            photo_ids,
            ..Attached::default()
        };
        assert_eq!(words_with(" \n", with(&photos[..1])).ok(), Some(""));
        assert_eq!(
            words_with(" 합성 ", with(&photos[..MOST_PHOTOS])).ok(),
            Some("합성")
        );
        let listing = Attached {
            listing_id: Some(ListingId::new(Uuid::nil())),
            ..Attached::default()
        };
        assert_eq!(words_with("", listing).ok(), Some(""));
        assert!(words_with("", Attached::default()).is_err());
        assert!(words_with("합성", with(&photos)).is_err());
    }
}
