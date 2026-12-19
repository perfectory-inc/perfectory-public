//! `JTI` 무효화 목록 (logout / refresh rotation / role change 시 token 즉시 무효).
//!
//! 웹이 쓰고(`denied_token`, 같은 DB) 이 API 가 읽어요. 만료된 행은 없는 것으로 봐요.

use async_trait::async_trait;
use sqlx::PgPool;

/// `JWT` `JTI` denylist 트레잇.
#[async_trait]
pub trait JtiDenylist: Send + Sync {
    /// 해당 jti 가 무효인지 (denylist hit).
    ///
    /// # Errors
    ///
    /// DB 연결/질의 실패 시 [`JtiError::Store`].
    async fn is_denied(&self, jti: &str) -> Result<bool, JtiError>;

    /// jti 를 ttl 초 동안 무효화.
    ///
    /// # Errors
    ///
    /// DB 연결/질의 실패 시 [`JtiError::Store`].
    async fn deny(&self, jti: &str, ttl_sec: u64) -> Result<(), JtiError>;
}

/// `JTI` denylist 작업 중 발생할 수 있는 오류.
#[derive(Debug, thiserror::Error)]
pub enum JtiError {
    /// DB 연결 실패 또는 질의 오류.
    #[error("denylist store: {0}")]
    Store(String),
}

impl From<sqlx::Error> for JtiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Store(e.to_string())
    }
}

/// `Postgres` 의 `denied_token` 표 위의 `JTI` denylist.
pub struct PgJtiDenylist {
    pool: PgPool,
}

impl PgJtiDenylist {
    /// `PgPool` 로 새 인스턴스 생성.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl JtiDenylist for PgJtiDenylist {
    async fn is_denied(&self, jti: &str) -> Result<bool, JtiError> {
        let denied = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM denied_token WHERE jti = $1 AND expires_at > now())",
        )
        .bind(jti)
        .fetch_one(&self.pool)
        .await?;
        Ok(denied)
    }

    async fn deny(&self, jti: &str, ttl_sec: u64) -> Result<(), JtiError> {
        let ttl = i64::try_from(ttl_sec).unwrap_or(i64::MAX);
        sqlx::query(
            "INSERT INTO denied_token (jti, expires_at) VALUES ($1, now() + make_interval(secs => $2::double precision))
             ON CONFLICT (jti) DO UPDATE SET expires_at = GREATEST(denied_token.expires_at, EXCLUDED.expires_at)",
        )
        .bind(jti)
        .bind(ttl)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
