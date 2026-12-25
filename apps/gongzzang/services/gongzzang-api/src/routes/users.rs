use axum::Json;
use product_identity_infrastructure::middleware::AuthenticatedUser;
use serde::Serialize;

/// `GET /users/me` 응답 — 회원 서비스의 회원 id 와 토큰이 실은 역할. 개인 값은 회원 서비스에 있어요.
#[derive(Serialize)]
pub struct MeResponse {
    id: String,
    roles: Vec<&'static str>,
}

/// `GET /users/me` — 로그인한 회원.
pub async fn me(auth: AuthenticatedUser) -> Json<MeResponse> {
    Json(MeResponse {
        id: auth.member_id.to_string(),
        roles: auth.claims.roles.iter().map(|role| role.as_str()).collect(),
    })
}
