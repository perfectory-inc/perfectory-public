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
    sign_in::{an_id, Records, Turned},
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

#[async_trait]
impl Records for PgPool {
    async fn signed_in(&self, user: &str) -> anyhow::Result<()> {
        add(self, "login", user).await
    }

    async fn may_try(&self, name: &[u8], most: i32) -> anyhow::Result<bool> {
        sqlx::query("DELETE FROM member.wrong_password WHERE since < now() - interval '1 minute'")
            .execute(self)
            .await?;
        let counted = sqlx::query(
            "INSERT INTO member.wrong_password AS counted (name_sha256) VALUES ($1) \
             ON CONFLICT (name_sha256) DO UPDATE SET tries = counted.tries + 1 WHERE counted.tries < $2",
        )
        .bind(name)
        .bind(most)
        .execute(self)
        .await?;
        Ok(counted.rows_affected() == 1)
    }

    async fn not_wrong(&self, name: &[u8]) -> anyhow::Result<()> {
        sqlx::query("UPDATE member.wrong_password SET tries = tries - 1 WHERE name_sha256 = $1 AND tries > 0")
            .bind(name)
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
