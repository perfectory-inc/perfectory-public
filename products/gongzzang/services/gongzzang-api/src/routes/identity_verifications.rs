//! `/me/identity-verifications` — 본인인증 시작: 회원 서비스가 본인인증 기관(NICE)의 창 주소와 이 로그인에 봉인된
//! handle 을 줘요. 웹은 창이 돌려준 거래 번호를 handle 에 이어 사업자·중개사 인증의 결과 토큰으로 보내요.

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Extension, Json};
use foundation_platform_client::{IdentityVerification, IdentityVerificationStarted};
use product_identity_infrastructure::middleware::AuthenticatedUser;
use serde::Deserialize;

// 사무소·사업자 인증과 같은 회원 서비스·같은 미들웨어 묶음에 놓여요.
use super::brokerages::BrokeragesState;
use super::members::{client, refused};
use crate::http::problem::{problem, ProblemResponse};

/// `POST /me/identity-verifications` 요청 — 창이 끝나고 돌아올 웹 주소.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartIdentityVerificationRequest {
    /// 우리 웹의 https 주소여야 해요(회원 서비스가 확인해요).
    pub return_url: String,
}

/// `POST /me/identity-verifications` — 본인인증 창(201)을, 돌아올 주소가 우리 웹이 아니면 422, 기관이 아직
/// 설정되지 않았거나(계약 전) 닿지 않으면 503 으로 답해요.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn start_identity_verification(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Json(body): Json<StartIdentityVerificationRequest>,
) -> Result<(StatusCode, Json<IdentityVerification>), ProblemResponse> {
    let started = client(&state.members)?
        .start_identity_verification(auth.token.as_str(), &body.return_url)
        .await
        .map_err(|error| refused(&error))?;
    match started {
        IdentityVerificationStarted::Started(window) => Ok((StatusCode::CREATED, Json(window))),
        IdentityVerificationStarted::ReturnUrlRefused => Err(problem(
            "identity-return-refused",
            "본인인증에서 돌아올 주소가 공짱이 아니에요",
            StatusCode::UNPROCESSABLE_ENTITY,
            None,
        )),
        IdentityVerificationStarted::Unavailable => Err(problem(
            "identity-unavailable",
            super::membership::IDENTITY_UNAVAILABLE,
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        )),
    }
}
