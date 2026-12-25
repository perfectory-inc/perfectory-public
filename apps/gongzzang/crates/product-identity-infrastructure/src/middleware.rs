//! Axum tower middleware — `Bearer` 추출 → verify → 회원 서비스의 `member_id` (활동하는 회원이 아니면 403) → `Extension` 주입.
//! 가입 경로는 회원 id 없이 로그인만 확인하는 [`signed_in_layer`] 를 써요.

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;
use foundation_platform_client::{MemberApiClient, NoMember};
use shared_kernel::member::MemberId;

use crate::claims::Claims;
use crate::errors::AuthError;
use crate::verifier::Verifier;

/// 핸들러로 주입되는 인증된 회원 컨텍스트.
#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    /// 회원 서비스의 회원 id.
    pub member_id: MemberId,
    /// 검증 통과한 `JWT` `Claims` (역할 포함).
    pub claims: Claims,
    /// 회원 서비스에 그대로 넘기는 로그인 토큰.
    pub token: MemberToken,
}

/// 로그인만 확인한(아직 회원이 아닐 수 있는) 사람: 가입 경로가 받아요.
#[derive(Debug, Clone)]
pub struct SignedIn {
    /// 검증 통과한 `JWT` `Claims` — 가입 연락처의 이름·이메일.
    pub claims: Claims,
    /// 회원 서비스에 그대로 넘기는 로그인 토큰.
    pub token: MemberToken,
}

/// 회원의 로그인 토큰. `Debug` 에 값을 싣지 않아요.
#[derive(Clone)]
pub struct MemberToken(pub Arc<str>);

impl MemberToken {
    /// 토큰 값.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for MemberToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MemberToken(..)")
    }
}

/// 로그인한 사람의 회원 id 를 아는 곳: 회원 서비스.
#[async_trait]
pub trait MemberDirectory: Send + Sync {
    /// `token` 의 회원 id, 활동하는 회원이 아니면 그 까닭.
    async fn member_id(&self, token: &str) -> Result<Result<MemberId, NoMember>, String>;
}

#[async_trait]
impl MemberDirectory for MemberApiClient {
    async fn member_id(&self, token: &str) -> Result<Result<MemberId, NoMember>, String> {
        match Self::member_id(self, token)
            .await
            .map_err(|e| e.to_string())?
        {
            Ok(id) => id.parse().map(Ok).map_err(|e: uuid::Error| e.to_string()),
            Err(none) => Ok(Err(none)),
        }
    }
}

/// `Dev` 검증기(`DEV.<sub>` 토큰)의 짝: 회원 서비스 없이 sub 에서 늘 같은 id 를 만들어요. CI e2e 전용.
pub struct DevMembers;

#[async_trait]
impl MemberDirectory for DevMembers {
    async fn member_id(&self, token: &str) -> Result<Result<MemberId, NoMember>, String> {
        use std::hash::{Hash, Hasher};
        let mut high = std::collections::hash_map::DefaultHasher::new();
        token.hash(&mut high);
        let mut low = std::collections::hash_map::DefaultHasher::new();
        (token, 1_u8).hash(&mut low);
        let bits = (u128::from(high.finish()) << 64) | u128::from(low.finish());
        Ok(Ok(MemberId::new(uuid::Uuid::from_u128(bits))))
    }
}

/// 미들웨어 의존 — `verifier` + `members` + optional `jti_denylist`.
#[derive(Clone)]
pub struct AuthState {
    /// 토큰 검증기 (`Real` 또는 `Dev`).
    pub verifier: Arc<Verifier>,
    /// 회원 서비스.
    pub members: Arc<dyn MemberDirectory>,
    /// `JTI` denylist (`SP6-i`) — `None` 이면 검증 skip (fail-open).
    pub jti_denylist: Option<Arc<dyn crate::jti_denylist::JtiDenylist>>,
    /// audit 2026-05-08: production 모드 여부. `true` 시 denylist DB error → fail-closed
    /// (Expired). `false` (dev) 시 fail-open — gracefulm degradation 으로 dev UX 보존.
    pub fail_closed_on_denylist_error: bool,
}

/// `Bearer <jwt>` 검증 + 회원 id + `Extension<AuthenticatedUser>` 주입.
///
/// `Authorization` 헤더에서 `Bearer ` 접두 토큰을 꺼내 [`Verifier`] 로 검증한 뒤, 같은 토큰으로
/// 회원 서비스에 회원 id 를 물어요. 아직 회원이 아니면 403 `AUTH_NOT_A_MEMBER` — 가입은 약관 동의와
/// 본인인증을 거치는 `POST /me/sign-up` 이 해요. 정지된 회원은 `AUTH_SUSPENDED`, 탈퇴한 회원은 `AUTH_LEFT`. 인증된 컨텍스트는 [`AuthenticatedUser`] 로 요청 extension 에
/// 주입돼 다운스트림 핸들러에서 추출돼요.
///
/// # Errors
///
/// 모든 인증 실패는 [`AuthError`] 로 매핑되어 `IntoResponse` 됩니다.
pub async fn auth_layer(
    State(state): State<AuthState>,
    mut req: Request<Body>,
    next: Next,
) -> Result<Response, AuthError> {
    let (claims, token) = signed_in(&state, req.headers()).await?;
    let member_id = state
        .members
        .member_id(&token)
        .await
        .map_err(AuthError::UserProvisioningFailed)?
        .map_err(|none| match none {
            NoMember::NotJoined => AuthError::NotAMember,
            NoMember::Suspended => AuthError::Suspended,
            NoMember::Left => AuthError::Left,
        })?;
    req.extensions_mut().insert(AuthenticatedUser {
        member_id,
        claims,
        token: MemberToken(Arc::from(token)),
    });
    Ok(next.run(req).await)
}

/// `Bearer <jwt>` 검증만 + `Extension<SignedIn>` 주입 — 회원인지는 묻지 않아요(가입·돌아오기·동의 경로).
///
/// # Errors
///
/// 모든 인증 실패는 [`AuthError`] 로 매핑되어 `IntoResponse` 됩니다.
pub async fn signed_in_layer(
    State(state): State<AuthState>,
    mut req: Request<Body>,
    next: Next,
) -> Result<Response, AuthError> {
    let (claims, token) = signed_in(&state, req.headers()).await?;
    req.extensions_mut().insert(SignedIn {
        claims,
        token: MemberToken(Arc::from(token)),
    });
    Ok(next.run(req).await)
}

/// 요청의 `Bearer` 토큰을 검증하고 `JTI` denylist 를 봐요: 그 `Claims` 와 토큰.
// audit 2026-05-08: env-aware fail-closed 분기 추가 → cognitive complexity 20/15.
// 분해 시 *분기* 가 흩어져 흐름 추적 어려움 — 의식적 allow.
#[allow(clippy::cognitive_complexity)]
async fn signed_in(state: &AuthState, headers: &HeaderMap) -> Result<(Claims, String), AuthError> {
    let header = headers.get(AUTHORIZATION).ok_or(AuthError::MissingToken)?;
    let header_str = header.to_str().map_err(|_| AuthError::InvalidFormat)?;
    let token = header_str
        .strip_prefix("Bearer ")
        .ok_or(AuthError::InvalidFormat)?
        .trim();
    if token.is_empty() {
        return Err(AuthError::InvalidFormat);
    }

    let claims = state.verifier.verify(token).await?;

    // SP6-i: JTI denylist (logout / refresh rotation / role change 시 즉시 무효).
    //
    // 정책 (audit 2026-05-08 — environment-aware):
    // - production (`fail_closed_on_denylist_error = true`): DB error → 401 (fail-closed).
    //   logout 후 revoked token 의 5분 window 동안 재사용 risk 차단. cascade 장애 시
    //   사용자 401 — observability (Sentry) 가 즉시 alert.
    // - dev (`false`): DB 장애 시 fail-open — graceful degradation 으로 dev UX 보존.
    //   mitigation: access_token TTL 5분 + JWT signature 검증 + audit_log warn.
    if let Some(dl) = &state.jti_denylist {
        match dl.is_denied(&claims.jti).await {
            Ok(true) => return Err(AuthError::Expired),
            Ok(false) => {}
            Err(e) => {
                if state.fail_closed_on_denylist_error {
                    tracing::error!(
                        error = %e,
                        jti = %claims.jti,
                        "jti denylist check failed (fail-CLOSED, production)"
                    );
                    return Err(AuthError::Expired);
                }
                tracing::warn!(
                    error = %e,
                    jti = %claims.jti,
                    "jti denylist check failed (fail-open, dev)"
                );
            }
        }
    }

    Ok((claims, token.to_owned()))
}

#[cfg(test)]
mod tests;
