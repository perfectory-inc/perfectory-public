//! `/internal/sign-in/...` — 회원이 우리 로그인 화면(웹 `/login?authRequest=`)에서 들어오는 단계: 웹 서버가
//! shared secret 을 붙여 부르고, 이 API 가 회원 서비스의 `v1/sign-in/...` 에 그대로 옮겨요. Zitadel 의 로그인
//! 클라이언트 열쇠는 회원 서비스에만 있고, 회원 앱의 회원 조직 요청인지·회원인지도 회원 서비스가 봐요.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

use super::auth_event::from_the_web;
use super::members::{client, refused, Members};
use super::membership::MEMBERSHIP;

/// 핸들러 상태: 회원 서비스와 웹의 shared secret.
#[derive(Clone)]
pub struct SignInState {
    /// 회원 서비스 클라이언트(없으면 503).
    pub members: Members,
    /// `X-Internal-Auth` 검증용 shared secret.
    pub internal_auth_secret: Arc<str>,
    /// 회원 서비스의 로그인 경로에 보내는 우리 비밀(없으면 503).
    pub caller: Option<Arc<str>>,
}

async fn forward(
    step: &str,
    state: &SignInState,
    headers: &HeaderMap,
    body: &serde_json::Value,
) -> Response {
    if !from_the_web(headers, &state.internal_auth_secret) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let members = match client(&state.members) {
        Ok(members) => members,
        Err(problem) => return problem.into_response(),
    };
    let Some(caller) = state.caller.as_deref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match members.sign_in(caller, step, body).await {
        Ok(answer) => (answer.status, Json(answer.body)).into_response(),
        Err(error) => refused(&error).into_response(),
    }
}

/// `POST /internal/sign-in/options` — 이 로그인 요청에 보일 소셜 로그인.
pub async fn options(
    State(state): State<SignInState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    forward("options", &state, &headers, &body).await
}

/// `POST /internal/sign-in/password` — 이메일(아이디)·비밀번호 로그인.
pub async fn password(
    State(state): State<SignInState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    forward("password", &state, &headers, &body).await
}

/// `POST /internal/sign-in/idp` — 소셜 로그인 시작.
pub async fn idp(
    State(state): State<SignInState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    forward("idp", &state, &headers, &body).await
}

/// `POST /internal/sign-in/idp/finish` — 소셜 로그인에서 돌아와 끝내기.
pub async fn idp_finish(
    State(state): State<SignInState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    forward("idp/finish", &state, &headers, &body).await
}

/// `POST /internal/sign-in/terms` — 로그인하지 않은 사람에게 보일 가입의 지금 판과, 본인인증을 지금 받을 수 있는지.
pub async fn terms(State(state): State<SignInState>, headers: HeaderMap) -> Response {
    if !from_the_web(&headers, &state.internal_auth_secret) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let members = match client(&state.members) {
        Ok(members) => members,
        Err(problem) => return problem.into_response(),
    };
    match members.action_terms(MEMBERSHIP).await {
        Ok(terms) => Json(terms).into_response(),
        Err(error) => refused(&error).into_response(),
    }
}

/// `POST /internal/sign-in/identity` — 로그인하지 않은 사람의 본인인증 시작.
pub async fn identity(
    State(state): State<SignInState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    forward("identity", &state, &headers, &body).await
}

/// `POST /internal/sign-in/identity/finish` — 본인인증한 사람의 계정을 찾거나, 동의한 판으로 가입.
pub async fn identity_finish(
    State(state): State<SignInState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    forward("identity/finish", &state, &headers, &body).await
}

/// `POST /internal/sign-in/password/new` — 본인인증한 사람이 로그인할 이메일과 비밀번호.
pub async fn password_new(
    State(state): State<SignInState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    forward("password/new", &state, &headers, &body).await
}
