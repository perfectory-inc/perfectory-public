//! When a member's account signed in and out: the access record the law keeps (config/privacy-retention.contract.json
//! `access_record`). A row is only added, says the account by Zitadel's number, and ends by its age (`erasure.rs`).

use async_trait::async_trait;
use axum::{extract::State, http::StatusCode};
use serde::Deserialize;
use service_shell::Json;
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    live,
    sign_in::{an_id, Records, Turned, WRONG_A_DAY, WRONG_A_MINUTE},
    Answer, AppState,
};

/// Adds that the account `user` did `kind` (`login`, `logout`) now.
async fn add(pool: &PgPool, kind: &str, user: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO member.access_record (access_id, kind, zitadel_sub) VALUES ($1, $2, $3)",
    )
    .bind(Uuid::now_v7())
    .bind(kind)
    .bind(user)
    .execute(pool)
    .await?;
    Ok(())
}

/// Counts a try of `$1` unless it gave `$2` in its minute or `$3` in its day: whether it was counted, and whether the
/// day's are all given. Asking while it rests makes it no longer.
const TRIED: &str = "WITH tried AS (INSERT INTO member.password_try AS w (counted) VALUES ($1) \
         ON CONFLICT (counted) DO UPDATE SET \
             in_minute = CASE WHEN w.minute_from <= now() - interval '1 minute' THEN 1 ELSE w.in_minute + 1 END, \
             minute_from = CASE WHEN w.minute_from <= now() - interval '1 minute' THEN now() ELSE w.minute_from END, \
             in_day = CASE WHEN w.day_from <= now() - interval '1 day' THEN 1 ELSE w.in_day + 1 END, \
             day_from = CASE WHEN w.day_from <= now() - interval '1 day' THEN now() ELSE w.day_from END \
         WHERE (w.in_minute < $2 OR w.minute_from <= now() - interval '1 minute') \
             AND (w.in_day < $3 OR w.day_from <= now() - interval '1 day') RETURNING 1) \
     SELECT EXISTS (SELECT FROM tried), EXISTS (SELECT FROM member.password_try \
         WHERE counted = $1 AND in_day >= $3 AND day_from > now() - interval '1 day')";

/// Deletes the counts of wrong passwords whose day is over, a browser's own once no one came in by it for a year, as long
/// as the login page's cookie lives (the erasure run, every day).
pub const PAST: &str =
    "DELETE FROM member.password_try WHERE day_from <= now() - interval '1 day' \
     AND coalesce(came_in_at, '-infinity') <= now() - interval '1 year'";

/// Whether someone came in by the browser counted as `counted`.
pub async fn has_come_in(pool: &PgPool, counted: &[u8]) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.password_try WHERE counted = $1 AND came_in_at IS NOT NULL)",
    )
    .bind(counted)
    .fetch_one(pool)
    .await
}

/// Keeps that someone came in now by the browser counted as `counted`, which has a count of its own from then on.
pub async fn came_in(pool: &PgPool, counted: &[u8]) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.password_try (counted, in_minute, in_day, came_in_at) VALUES ($1, 0, 0, now()) \
         ON CONFLICT (counted) DO UPDATE SET came_in_at = now()",
    )
    .bind(counted)
    .execute(pool)
    .await?;
    Ok(())
}

#[async_trait]
impl Records for PgPool {
    async fn signed_in(&self, user: &str) -> anyhow::Result<()> {
        add(self, "login", user).await
    }

    async fn password_set_at(&self, user: &str) -> anyhow::Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, Option<String>>(
            "SELECT password_set_at::text FROM member.member WHERE zitadel_sub = $1",
        )
        .bind(user)
        .fetch_optional(self)
        .await?
        .flatten())
    }

    async fn tried(&self, counted: &[u8]) -> anyhow::Result<Result<(), Turned>> {
        let (may, today): (bool, bool) = sqlx::query_as(TRIED)
            .bind(counted)
            .bind(WRONG_A_MINUTE)
            .bind(WRONG_A_DAY)
            .fetch_one(self)
            .await?;
        Ok(match (may, today) {
            (true, _) => Ok(()),
            (false, true) => Err(Turned::RestingToday),
            (false, false) => Err(Turned::Resting),
        })
    }

    async fn not_wrong(&self, counted: &[u8]) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE member.password_try SET in_minute = greatest(in_minute - 1, 0), \
             in_day = greatest(in_day - 1, 0) WHERE counted = $1",
        )
        .bind(counted)
        .execute(self)
        .await?;
        Ok(())
    }
}

/// 로그아웃한 사람.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignedOut {
    /// 로그아웃한 로그인(Zitadel 사용자 번호, 토큰의 `sub`).
    #[schema(min_length = 1)]
    sub: String,
}

/// 로그아웃을 접속 기록에 남기고, 그 회원이 열어 둔 신호를 모두 끊는다. 아직 로그인해 있는 기기는 바로 다시 잇는다. 세션을 쥔
/// 공짱 웹 서버가 세션을 끝낸 뒤 부른다(로그아웃, 탈퇴). 로그인은 끝날 때 저절로 남는다.
#[utoipa::path(
    post,
    path = "/v1/sign-out",
    operation_id = "recordSignOut",
    request_body = SignedOut,
    responses(
        (status = 204, description = "남겼다."),
        (status = 403, description = "code refused: 로그인 번호가 아니다."),
    )
)]
pub async fn signed_out(
    State(state): State<AppState>,
    Json(body): Json<SignedOut>,
) -> Answer<StatusCode> {
    if !an_id(&body.sub) {
        return Err(Turned::Refused.into());
    }
    add(&state.pool, "logout", &body.sub).await?;
    live::pass::end(&state.pool, &body.sub).await?;
    Ok(StatusCode::NO_CONTENT)
}
