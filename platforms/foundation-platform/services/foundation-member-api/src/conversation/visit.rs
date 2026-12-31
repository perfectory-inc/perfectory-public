//! When the two sides of a conversation meet: one proposes a time and a place, the other agrees, and either calls it off.
//!
//! Each of the three is a message, so what waits to be read, who is told and what a leaving erases are as of any. A new
//! proposal takes the place of one not answered, and one agreed to that of the one agreed before. Closing a conversation
//! or blocking the other side calls off what is to come. Both are reminded a day and an hour before.

use axum::{extract::State, http::HeaderMap};
use chrono::{DateTime, SubsecRound as _, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use service_shell::{Caller, Json, Member, Path, Staff};
use sqlx::{FromRow, PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    http::one, sent, shut, store, theirs_to_answer, words, Attached, Conversation,
    ConversationMessage, Reader, Side,
};
use crate::{
    deal::{self, http::key},
    refusal::Reason,
    Answer, AppState,
};

/// The most characters of where to meet.
pub(super) const MOST_PLACE: usize = 200;
/// How many years ahead a time may be, each of 365 days.
const FARTHEST_YEARS: i64 = 1;
/// How often the service looks for whom to remind.
const LOOKS_EVERY: std::time::Duration = std::time::Duration::from_secs(300);
/// What both sides are told before they meet: the kind of notification, the column that says they were, and how long before.
/// One agreed to later than that is not told of.
const REMINDERS: [(&str, &str, &str); 2] = [
    ("visit_in_a_day", "told_day_at", "24 hours"),
    ("visit_in_an_hour", "told_hour_at", "1 hour"),
];

/// 약속에 관한 글이 한 일.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum VisitStep {
    /// 만나자고 했다. 글(`text`)은 만날 곳이다.
    Proposed,
    /// 좋다고 했다. 글은 비어 있다.
    Agreed,
    /// 취소하거나 거절했다. 글은 비어 있다.
    Cancelled,
}

/// 약속의 지금 상태.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum VisitState {
    /// 상대의 답을 기다린다. 시간이 지났으면 답할 수 없다.
    Proposed,
    /// 정해졌다.
    Agreed,
    /// 한쪽이 취소하거나 거절했다. 대화를 닫거나 차단해도, 제안한 글을 지워도 취소된다.
    Cancelled,
    /// 다른 제안이나 다른 약속이 대신한다.
    Changed,
}

/// 글이 약속에 관해 한 일.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
pub struct MessageVisit {
    /// 약속: 제안한 글의 순번. 제안한 글이면 자기 순번이다.
    pub number: i32,
    /// 한 일.
    pub step: VisitStep,
    /// 만나는 때.
    pub starts_at: DateTime<Utc>,
}

/// 약속 하나.
#[derive(Clone, Copy, Debug, Serialize, ToSchema, FromRow)]
pub struct ConversationVisit {
    /// 제안한 글의 순번.
    pub number: i32,
    /// 지금 상태.
    pub state: VisitState,
    /// 만나는 때.
    pub starts_at: DateTime<Utc>,
}

/// 정해진 약속.
// No `Debug`: the place is a person's words.
#[derive(Serialize, ToSchema)]
pub struct ComingVisit {
    /// 제안한 글의 순번.
    pub number: i32,
    /// 만나는 때.
    pub starts_at: DateTime<Utc>,
    /// 만날 곳. 직원에게는 회원이 다시 동의해야 하거나 동의를 거둔 의뢰의 것이면 null.
    #[schema(required = true)]
    pub place: Option<String>,
}

/// 새 약속.
// No `Debug`: a person's words.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewVisit {
    /// 만나는 때. 지금보다 뒤이고 1년 안이다. 1초 아래는 버린다.
    pub starts_at: DateTime<Utc>,
    /// 만날 곳. 화면은 매물의 주소를 먼저 적어 둔다.
    #[schema(min_length = 1, max_length = 200)]
    pub place: String,
}

/// What the message `m` did about a visit, as a [`MessageVisit`], in SQL.
pub(super) fn of_message(m: &str) -> String {
    format!(
        "(SELECT jsonb_build_object('number', q.number, 'step', coalesce({m}.visit_step, 'proposed'), 'starts_at', v.starts_at) \
           FROM member.conversation_visit v JOIN member.conversation_message q ON q.message_id = v.visit_id \
          WHERE v.visit_id = coalesce({m}.visit_id, {m}.message_id) AND {m}.unsent_at IS NULL)"
    )
}

/// The visits of `conversation_id` as they stand, in the order proposed.
///
/// # Errors
/// The store cannot be read.
pub(super) async fn all(
    reads: &mut PgConnection,
    conversation_id: Uuid,
) -> sqlx::Result<Vec<ConversationVisit>> {
    sqlx::query_as(
        "SELECT m.number, v.state, v.starts_at FROM member.conversation_visit v \
         JOIN member.conversation_message m ON m.message_id = v.visit_id WHERE v.conversation_id = $1 ORDER BY m.number",
    )
    .bind(conversation_id)
    .fetch_all(reads)
    .await
}

/// Adds the visit that `message_id`, just written in `conversation_id`, held, proposes: it takes the place of one no one
/// answered.
///
/// # Errors
/// The store cannot be written.
pub(super) async fn proposed(
    tx: &mut PgConnection,
    conversation_id: Uuid,
    message_id: Uuid,
    starts_at: DateTime<Utc>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.conversation_visit SET state = 'changed' WHERE conversation_id = $1 AND state = 'proposed'",
    )
    .bind(conversation_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO member.conversation_visit (visit_id, conversation_id, starts_at) VALUES ($1, $2, $3)",
    )
    .bind(message_id)
    .bind(conversation_id)
    .bind(starts_at)
    .execute(tx)
    .await?;
    Ok(())
}

/// Does `step` to the visit `visit_id` of the conversation `row`, held: `writer`'s message says so and the other side is
/// told.
async fn take(
    tx: &mut PgConnection,
    row: &store::Row,
    writer: Reader<'_>,
    visit_id: Uuid,
    step: VisitStep,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.conversation_visit SET state = $2, agreed_at = CASE $2 WHEN 'agreed' THEN now() ELSE agreed_at END \
         WHERE visit_id = $1",
    )
    .bind(visit_id)
    .bind(step)
    .execute(&mut *tx)
    .await?;
    let said = store::Said {
        message_id: Uuid::now_v7(),
        words: None,
        step: Some((visit_id, step)),
        listing_id: None,
        reply_to: None,
        idempotency_key: Uuid::now_v7(),
    };
    store::add(tx, row, writer, &said).await?;
    store::tell_other_side(tx, row).await
}

/// Calls off for `writer` what is to come in the conversation `row`, held: the visit the message `number` proposed, or all.
///
/// # Errors
/// The store cannot be written.
pub(super) async fn call_off(
    tx: &mut PgConnection,
    writer: Reader<'_>,
    row: &store::Row,
    number: Option<i32>,
) -> sqlx::Result<()> {
    let coming: Vec<Uuid> = sqlx::query_scalar(
        "SELECT v.visit_id FROM member.conversation_visit v JOIN member.conversation_message m ON m.message_id = v.visit_id \
         WHERE v.conversation_id = $1 AND v.state IN ('proposed', 'agreed') AND v.starts_at > now() \
           AND ($2::integer IS NULL OR m.number = $2) ORDER BY m.number",
    )
    .bind(row.conversation_id)
    .bind(number)
    .fetch_all(&mut *tx)
    .await?;
    for visit_id in coming {
        take(tx, row, writer, visit_id, VisitStep::Cancelled).await?;
    }
    Ok(())
}

/// Proposes `new` in `conversation_id`.
async fn propose(
    state: &AppState,
    writer: Reader<'_>,
    conversation_id: Uuid,
    idempotency_key: Uuid,
    new: &NewVisit,
) -> Answer<Json<ConversationMessage>> {
    let place = words(&new.place).map_err(|_| Reason::VisitInvalid)?;
    if place.chars().count() > MOST_PLACE {
        return Err(Reason::VisitInvalid.into());
    }
    let starts_at = new.starts_at.trunc_subsecs(0);
    let ahead = starts_at - Utc::now();
    if ahead <= TimeDelta::zero() || ahead > TimeDelta::days(365 * FARTHEST_YEARS) {
        return Err(Reason::VisitInvalid.into());
    }
    let attached = Attached {
        visit_at: Some(starts_at),
        ..Attached::default()
    };
    let message = sent(
        state,
        writer,
        conversation_id,
        idempotency_key,
        place,
        attached,
    );
    Ok(Json(message.await?))
}

/// Agrees to the visit proposed by the message `number` of `conversation_id`, or calls it off: the conversation after it.
async fn answer(
    state: &AppState,
    writer: Reader<'_>,
    (conversation_id, number): (Uuid, i32),
    step: VisitStep,
) -> Answer<Json<Conversation>> {
    let mut tx = state.pool.begin().await?;
    // Before the conversation is held, as of a message.
    if let Reader::Member(member_id) = writer {
        deal::validity::answered_by_writing(&mut tx, member_id, conversation_id).await?;
    }
    store::hold(&mut tx, conversation_id).await?;
    let row = theirs_to_answer(&mut tx, writer, conversation_id).await?;
    if matches!(writer, Reader::Staff(_)) && row.undisclosed {
        return Err(Reason::ConsentRequired.into());
    }
    let (visit_id, side, now, coming): (Uuid, Side, VisitState, bool) = sqlx::query_as(
        "SELECT v.visit_id, m.side, v.state, v.starts_at > now() FROM member.conversation_visit v \
         JOIN member.conversation_message m ON m.message_id = v.visit_id WHERE v.conversation_id = $1 AND m.number = $2",
    )
    .bind(conversation_id)
    .bind(number)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Reason::NoSuchVisit)?;
    let done = matches!(
        (step, now),
        (VisitStep::Agreed, VisitState::Agreed) | (VisitStep::Cancelled, VisitState::Cancelled)
    );
    if !done {
        if !coming || matches!(now, VisitState::Cancelled | VisitState::Changed) {
            return Err(Reason::VisitOver.into());
        }
        if step == VisitStep::Agreed {
            if side == row.side {
                return Err(Reason::OwnVisit.into());
            }
            if let Some(shut) = shut(row.state) {
                return Err(shut.into());
            }
            sqlx::query(
                "UPDATE member.conversation_visit SET state = 'changed' \
                 WHERE conversation_id = $1 AND state = 'agreed' AND starts_at > now()",
            )
            .bind(conversation_id)
            .execute(&mut *tx)
            .await?;
        }
        take(&mut tx, &row, writer, visit_id, step).await?;
    }
    tx.commit().await?;
    one(state, writer, conversation_id).await
}

/// 만나자고 한다. 만날 때와 곳이 글로 남고, 상대가 좋다고 하면 정해진다. 앞의 제안에 아직 답이 없으면 이것이 대신하고, 이미 정해진 약속은 상대가 새 제안에 좋다고 할 때까지 그대로다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/visits",
    operation_id = "proposeVisit",
    extensions(("x-within-years" = json!(FARTHEST_YEARS))),
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("Idempotency-Key" = Uuid, Header, description = "화면이 제안마다 만든 UUID. 같은 값으로 다시 보내면 처음 쓴 글이 온다."),
    ),
    request_body = NewVisit,
    responses(
        (status = 200, description = "제안한 글. `text` 는 만날 곳이다.", body = ConversationMessage),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
        (status = 409, description = "대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄거나(`conversation_paused`), 같은 열쇠로 다른 글을 보냈다(`message_differs`)."),
        (status = 422, description = "지난 때거나 1년보다 뒤거나, 만날 곳이 비었거나 200자가 넘는다(`visit_invalid`)."),
    )
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(conversation_id): Path<Uuid>,
    headers: HeaderMap,
    Json(new): Json<NewVisit>,
) -> Answer<Json<ConversationMessage>> {
    let writer = Reader::Member(caller.member_id);
    propose(&state, writer, conversation_id, key(&headers)?, &new).await
}

/// 상대가 만나자고 한 것에 좋다고 한다. 앞서 정해진 약속이 있으면 이것이 대신한다. 이미 정해졌으면 아무 일도 없다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/visits/{number}/agree",
    operation_id = "agreeVisit",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("number" = i32, Path, description = "제안한 글의 순번."),
    ),
    responses(
        (status = 200, description = "약속이 정해진 대화.", body = Conversation),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니거나(`no_such_conversation`), 그런 제안이 없다(`no_such_visit`)."),
        (status = 409, description = "취소되었거나 다른 제안으로 바뀌었거나 시간이 지났다(`visit_over`). 대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄다(`conversation_paused`)."),
        (status = 422, description = "우리 쪽이 한 제안이다(`own_visit`)."),
    )
)]
pub(crate) async fn agree(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(visit): Path<(Uuid, i32)>,
) -> Answer<Json<Conversation>> {
    let writer = Reader::Member(caller.member_id);
    answer(&state, writer, visit, VisitStep::Agreed).await
}

/// 약속이나 제안을 취소한다. 상대의 제안이면 거절이 된다. 이미 취소되었으면 아무 일도 없다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/visits/{number}/cancel",
    operation_id = "cancelVisit",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("number" = i32, Path, description = "제안한 글의 순번."),
    ),
    responses(
        (status = 200, description = "약속을 취소한 대화.", body = Conversation),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니거나(`no_such_conversation`), 그런 제안이 없다(`no_such_visit`)."),
        (status = 409, description = "다른 제안으로 바뀌었거나 시간이 지났다(`visit_over`)."),
    )
)]
pub(crate) async fn cancel(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(visit): Path<(Uuid, i32)>,
) -> Answer<Json<Conversation>> {
    let writer = Reader::Member(caller.member_id);
    answer(&state, writer, visit, VisitStep::Cancelled).await
}

/// 담당자가 만나자고 한다. 회원의 것과 같다.
#[utoipa::path(
    post,
    path = "/v1/staff/conversations/{conversation_id}/visits",
    operation_id = "staffProposeVisit",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("Idempotency-Key" = Uuid, Header, description = "화면이 제안마다 만든 UUID. 같은 값으로 다시 보내면 처음 쓴 글이 온다."),
    ),
    request_body = NewVisit,
    responses(
        (status = 200, description = "제안한 글. `text` 는 만날 곳이다.", body = ConversationMessage),
        (status = 400, description = "`Idempotency-Key` 에 UUID 가 없다(`bad_idempotency_key`)."),
        (status = 403, description = "회원이 아직 다시 동의하지 않았거나 동의를 거두었다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니다(`no_such_conversation`)."),
        (status = 409, description = "대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄거나(`conversation_paused`), 같은 열쇠로 다른 글을 보냈다(`message_differs`)."),
        (status = 422, description = "지난 때거나 1년보다 뒤거나, 만날 곳이 비었거나 200자가 넘는다(`visit_invalid`)."),
    )
)]
pub(crate) async fn staffs(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(conversation_id): Path<Uuid>,
    headers: HeaderMap,
    Json(new): Json<NewVisit>,
) -> Answer<Json<ConversationMessage>> {
    let writer = Reader::Staff(&caller);
    propose(&state, writer, conversation_id, key(&headers)?, &new).await
}

/// 담당자가 상대의 제안에 좋다고 한다. 회원의 것과 같다.
#[utoipa::path(
    post,
    path = "/v1/staff/conversations/{conversation_id}/visits/{number}/agree",
    operation_id = "staffAgreeVisit",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("number" = i32, Path, description = "제안한 글의 순번."),
    ),
    responses(
        (status = 200, description = "약속이 정해진 대화.", body = Conversation),
        (status = 403, description = "회원이 아직 다시 동의하지 않았거나 동의를 거두었다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니거나(`no_such_conversation`), 그런 제안이 없다(`no_such_visit`)."),
        (status = 409, description = "취소되었거나 다른 제안으로 바뀌었거나 시간이 지났다(`visit_over`). 대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄다(`conversation_paused`)."),
        (status = 422, description = "우리 쪽이 한 제안이다(`own_visit`)."),
    )
)]
pub(crate) async fn staff_agree(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(visit): Path<(Uuid, i32)>,
) -> Answer<Json<Conversation>> {
    answer(&state, Reader::Staff(&caller), visit, VisitStep::Agreed).await
}

/// 담당자가 약속이나 제안을 취소한다. 회원의 것과 같다.
#[utoipa::path(
    post,
    path = "/v1/staff/conversations/{conversation_id}/visits/{number}/cancel",
    operation_id = "staffCancelVisit",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("number" = i32, Path, description = "제안한 글의 순번."),
    ),
    responses(
        (status = 200, description = "약속을 취소한 대화.", body = Conversation),
        (status = 403, description = "회원이 아직 다시 동의하지 않았거나 동의를 거두었다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니거나(`no_such_conversation`), 그런 제안이 없다(`no_such_visit`)."),
        (status = 409, description = "다른 제안으로 바뀌었거나 시간이 지났다(`visit_over`)."),
    )
)]
pub(crate) async fn staff_cancel(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(visit): Path<(Uuid, i32)>,
) -> Answer<Json<Conversation>> {
    answer(&state, Reader::Staff(&caller), visit, VisitStep::Cancelled).await
}

/// Reminds both sides of each visit that is a day or an hour away, once each, while something may be written in its
/// conversation: how many were told.
///
/// # Errors
/// The store cannot be written.
pub async fn remind(pool: &PgPool) -> sqlx::Result<u64> {
    let mut told = 0;
    for (kind, column, before) in REMINDERS {
        let across = store::across("s.side");
        told += sqlx::query(&format!(
            "WITH due AS (UPDATE member.conversation_visit v SET {column} = now() FROM member.conversation_state t \
                 WHERE t.conversation_id = v.conversation_id AND t.state = 'open' AND v.state = 'agreed' AND v.{column} IS NULL \
                   AND v.starts_at > now() + interval '{before}' / 2 AND v.starts_at <= now() + interval '{before}' \
                   AND v.agreed_at <= v.starts_at - interval '{before}' RETURNING v.conversation_id) \
             INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
             SELECT gen_random_uuid(), whom.member_id, $1, 'conversation', c.conversation_id::text \
             FROM due JOIN member.conversation c USING (conversation_id) \
             CROSS JOIN (VALUES ('seeker'), ('holder')) AS s (side) {across}"
        ))
        .bind(kind)
        .execute(pool)
        .await?
        .rows_affected();
    }
    Ok(told)
}

/// Reminds ([`remind`]) every [`LOOKS_EVERY`] while the service runs; a look that fails is tried again at the next.
pub async fn follow(pool: PgPool) {
    let mut every = tokio::time::interval(LOOKS_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        match remind(&pool).await {
            Ok(0) => {}
            Ok(told) => tracing::info!(told, "members reminded of a visit"),
            Err(error) => tracing::warn!(%error, "the visits to come were not read"),
        }
    }
}
