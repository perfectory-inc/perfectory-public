//! That a side is writing now, told to the screens of the other side and kept nowhere.

use axum::{extract::State, http::StatusCode};
use foundation_shared_kernel::ConversationId;
use serde_json::json;
use service_shell::{Caller, Member, Path, Staff};

use super::{shut, theirs_to_answer, Reader, Side};
use crate::{live::TYPING, refusal::Reason, Answer, AppState};

/// Rings the other side's screens, as whoever may write in `conversation_id`.
async fn tell(
    state: &AppState,
    writer: Reader<'_>,
    conversation_id: ConversationId,
) -> Answer<StatusCode> {
    let mut store = state.pool.acquire().await?;
    let row = theirs_to_answer(&mut store, writer, conversation_id).await?;
    if matches!(writer, Reader::Staff(_)) && row.undisclosed {
        return Err(Reason::ConsentRequired.into());
    }
    if let Some(shut) = shut(row.state) {
        return Err(shut.into());
    }
    // Without the side that writes, who is rung for the conversation is the other alone.
    let own_side_empty = match row.side {
        Side::Seeker => json!({ "seeker_member_id": null, "seeker_organization_id": null }),
        Side::Holder => json!({ "holder_member_id": null, "holder_organization_id": null }),
    };
    sqlx::query(
        "SELECT pg_notify($1, member.rung(jsonb_populate_record(c, $2))) \
         FROM member.conversation c WHERE conversation_id = $3",
    )
    .bind(TYPING)
    .bind(own_side_empty)
    .bind(conversation_id)
    .execute(&mut *store)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 글을 치고 있다고 상대에게 알린다. 치는 동안 화면이 3초에 한 번까지 부른다. 상대의 열린 화면에 신호 `typing` 이 한 번 가고, 어디에도 남지 않는다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/typing",
    operation_id = "sayTyping",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    responses(
        (status = 204, description = "알렸다."),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
        (status = 409, description = "대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄다(`conversation_paused`)."),
    )
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(conversation_id): Path<ConversationId>,
) -> Answer<StatusCode> {
    tell(&state, Reader::Member(caller.member_id), conversation_id).await
}

/// 담당자가 글을 치고 있다고 회원에게 알린다. 회원의 것과 같고, 누가 치는지는 알리지 않는다.
#[utoipa::path(
    post,
    path = "/v1/staff/conversations/{conversation_id}/typing",
    operation_id = "staffSayTyping",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    responses(
        (status = 204, description = "알렸다."),
        (status = 403, description = "회원이 아직 다시 동의하지 않았다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니다(`no_such_conversation`)."),
        (status = 409, description = "대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄다(`conversation_paused`)."),
    )
)]
pub(crate) async fn staffs(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(conversation_id): Path<ConversationId>,
) -> Answer<StatusCode> {
    tell(&state, Reader::Staff(&caller), conversation_id).await
}
