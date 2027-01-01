//! A member's news opened with a pass, so that their browser hears it from here and not through the web, which alone holds
//! their token.
//!
//! The web asks for a pass as the member and hands it to the screen, which opens the stream with it. It opens one, within
//! [`GOOD_FOR`]; the store keeps its hash alone.

use async_trait::async_trait;
use aws_lc_rs::digest::{digest, SHA256};
use axum::{
    extract::{Query, State},
    http::header::CACHE_CONTROL,
    response::IntoResponse,
};
use chrono::TimeDelta;
use foundation_shared_kernel::{MemberId, OrganizationId};
use serde::Serialize;
use service_shell::{
    access::{signed_out, ActingMember, PassHolder},
    Caller, Json, MemberEvenSuspended, Passes, WithPass,
};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{heard, Back, ConversationNews, Ear, Who, SIGNED_OUT};
use crate::{Answer, AppState};

/// How long a pass opens anything.
const GOOD_FOR: TimeDelta = TimeDelta::seconds(60);

/// What the store keeps `pass` by.
fn kept(pass: &str) -> Vec<u8> {
    digest(&SHA256, pass.as_bytes()).as_ref().to_vec()
}

/// The passes of the store.
#[derive(Clone, Debug)]
pub struct StoredPasses(pub PgPool);

#[async_trait]
impl Passes for StoredPasses {
    async fn holder(&self, pass: &str) -> anyhow::Result<Option<PassHolder>> {
        // The token of another door is no pass: the store is not asked.
        if Uuid::try_parse(pass).is_err() {
            return Ok(None);
        }
        let pass = kept(pass);
        let held: Option<(MemberId, String)> = sqlx::query_as(
            "SELECT m.member_id, m.zitadel_sub FROM member.stream_pass p JOIN member.member m USING (member_id) \
             WHERE p.pass_sha256 = $1 AND p.expires_at > now() AND m.version IS NOT NULL AND m.left_at IS NULL",
        )
        .bind(&pass)
        .fetch_optional(&self.0)
        .await?;
        Ok(held.map(|(member_id, subject)| PassHolder {
            member: ActingMember { member_id, subject },
            pass,
        }))
    }
}

/// Takes back the passes of who signs in as `subject` and ends the streams they have open, on every server.
pub(crate) async fn end(pool: &PgPool, subject: &str) -> sqlx::Result<()> {
    sqlx::query(
        "WITH them AS (SELECT member_id FROM member.member WHERE zitadel_sub = $1), \
         taken AS (DELETE FROM member.stream_pass p USING them WHERE p.member_id = them.member_id) \
         SELECT pg_notify($2, member_id::text) FROM them",
    )
    .bind(subject)
    .bind(SIGNED_OUT)
    .execute(pool)
    .await?;
    Ok(())
}

/// 신호를 한 번 여는 입장표.
// No `Debug`: it opens the member's news.
#[derive(Serialize, ToSchema)]
pub(crate) struct StreamPass {
    /// `GET /v1/stream` 의 `Authorization: Bearer` 에 담는 값. 1분 안에 한 번 쓴다.
    pass: String,
}

/// 나의 신호를 한 번 여는 입장표를 받는다. 화면은 이것으로 `GET /v1/stream` 을 바로 연다. 1분이 지나거나 로그아웃하면 못 쓴다.
#[utoipa::path(
    post,
    path = "/v1/me/stream-passes",
    operation_id = "giveStreamPass",
    responses((status = 200, description = "입장표.", body = StreamPass))
)]
pub(crate) async fn give(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
) -> Answer<impl IntoResponse> {
    let pass = Uuid::new_v4().simple().to_string();
    sqlx::query(
        "WITH over AS (DELETE FROM member.stream_pass WHERE expires_at <= now()) \
         INSERT INTO member.stream_pass (pass_sha256, member_id, expires_at) \
         VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(kept(&pass))
    .bind(caller.member_id)
    .bind(GOOD_FOR.as_seconds_f64())
    .execute(&state.pool)
    .await?;
    Ok(([(CACHE_CONTROL, "no-store")], Json(StreamPass { pass })))
}

/// 입장표를 가진 회원의 대화가 바뀔 때마다 오는 신호(`text/event-stream`).
///
/// `conversation`: 새 글, 읽음, 닫기, 차단처럼 한 대화가 바뀌었다. 자료는 `ConversationNews` 이고, 지금의 그 대화와 새 글이
/// 실려 있어 화면은 다시 읽지 않는다. 실려 있지 않으면 다시 읽는다. `typing`: 상대가 그 대화에
/// 글을 치고 있다. 자료는 `{"conversation_id"}` 이고 치는 동안 3초에 한 번까지 오며, 놓친 것은 다시 오지 않는다. 6초 동안 더 오지 않으면 화면이 지운다. `again`: 놓친 신호가 있을 수
/// 있으니 목록과 연 대화를 다시 읽는다. `still`: 여기까지 놓친 것이 없다. 이을 때마다 `still` 이나 `again` 하나, 또는
/// 놓친 대화마다 `conversation` 하나가 먼저 오고, 그 뒤로 `still` 이 15초마다 온다. 5분마다 `over` 가 오고 서버가 끊는다. 화면은 바로 다시 잇는다. `over` 없이 끊기면 여러
/// 화면이 함께 끊긴 것일 수 있으니 저마다 다른 때에 잇는다.
#[utoipa::path(
    get,
    path = "/v1/stream",
    operation_id = "openStream",
    params(Back),
    responses(
        (status = 200, description = "신호들. `conversation` 의 자료.", body = ConversationNews, content_type = "text/event-stream"),
        (status = 429, description = "이어진 화면이 너무 많거나 한 사람이 20개를 열었다(`too_many_screens`). 화면은 5초마다 읽는다."),
    )
)]
pub(crate) async fn open(
    State(state): State<AppState>,
    caller: Caller<WithPass>,
    Query(back): Query<Back>,
) -> Answer<impl IntoResponse> {
    let member = caller.member.clone();
    // Listened to before the pass is used up: a sign-out takes the pass back, or is heard.
    let listening = state.live.listen(Who::Member(member.member_id))?;
    let organizations: Option<Vec<OrganizationId>> = sqlx::query_scalar(
        "WITH used AS (DELETE FROM member.stream_pass WHERE pass_sha256 = $1 RETURNING member_id) \
         SELECT ARRAY(SELECT m.organization_id FROM member.membership_current m WHERE m.member_id = used.member_id) FROM used",
    )
    .bind(&caller.pass)
    .fetch_optional(&state.pool)
    .await?;
    let ear = Ear::Member(member, organizations.ok_or_else(signed_out)?);
    // Nothing between may gather the news to pack it.
    let as_it_comes = [(CACHE_CONTROL, "no-cache, no-transform")];
    Ok((as_it_comes, heard(state, ear, listening, back.heard_to())))
}
