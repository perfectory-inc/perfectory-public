//! `/me/brokerages` — 중개사 인증: 회원 서비스가 이름과 자격증번호·등록번호로 중개사 명부에서 본인을
//! 찾아 그 사무소의 소속으로 올려요. 소속이 곧 중개사예요(토큰 역할이 아니에요). 값은 회원 서비스가 확인에만
//! 쓰고, 여기서도 남기지 않아요.

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Extension, Json};
use foundation_platform_client::{BrokerageClaimed, BrokerageMembership};
use product_identity_infrastructure::middleware::AuthenticatedUser;
use serde::{Deserialize, Serialize};

use super::members::{client, refused, Members};
use crate::http::problem::{problem, ProblemResponse};

/// 핸들러 공유 상태.
#[derive(Clone)]
pub struct BrokeragesState {
    /// 회원 서비스 — 사무소 소속.
    pub members: Members,
}

/// `GET /me/brokerages` 응답.
#[derive(Debug, Serialize)]
pub struct MyBrokeragesResponse {
    /// 내가 속한 중개사무소. 비었으면 중개사가 아니에요.
    pub brokerages: Vec<BrokerageMembership>,
}

/// `GET /me/brokerages` — 내 중개사무소 소속.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn list_my_brokerages(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
) -> Result<Json<MyBrokeragesResponse>, ProblemResponse> {
    let brokerages = client(&state.members)?
        .brokerages(auth.token.as_str())
        .await
        .map_err(|error| refused(&error))?;
    Ok(Json(MyBrokeragesResponse { brokerages }))
}

/// `POST /me/brokerages` 요청 — 이름과 자격증번호·등록번호 중 하나. 개인 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimBrokerageRequest {
    /// 명부에 오른 이름.
    pub name: String,
    /// 공인중개사 자격증번호.
    #[serde(default)]
    pub license_no: Option<String>,
    /// 중개사무소 등록번호.
    #[serde(default)]
    pub registration_no: Option<String>,
}

/// `POST /me/brokerages` — 중개사 인증. 이미 그 소속이면 그대로 답해요.
///
/// 실패는 웹이 사유를 보여 주도록 문제 종류로 나눠요: `brokerage-claim-invalid`(질문이 틀림),
/// `brokerage-not-found`(명부에 없음), `brokerage-office-pending`(실시간 등록부에만 있음 — 하루 이틀 뒤 다시),
/// `member-not-found`(회원이 아님).
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn claim_brokerage(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Json(body): Json<ClaimBrokerageRequest>,
) -> Result<Json<BrokerageMembership>, ProblemResponse> {
    let claimed = client(&state.members)?
        .claim_brokerage(
            auth.token.as_str(),
            &body.name,
            body.license_no.as_deref(),
            body.registration_no.as_deref(),
        )
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match claimed {
        BrokerageClaimed::Joined(membership) => return Ok(Json(membership)),
        BrokerageClaimed::Invalid => (
            "brokerage-claim-invalid",
            "이름과 자격증번호·등록번호 중 하나를 확인해 주세요",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        BrokerageClaimed::NoMatch => (
            "brokerage-not-found",
            "중개사 명부에서 찾지 못했어요",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        BrokerageClaimed::OfficeNotInRoster => (
            "brokerage-office-pending",
            "사무소가 아직 명부에 오르지 않았어요. 하루 이틀 뒤 다시 해 주세요",
            StatusCode::CONFLICT,
        ),
        BrokerageClaimed::NotAMember => (
            "member-not-found",
            "회원 가입이 필요해요",
            StatusCode::NOT_FOUND,
        ),
    };
    Err(problem(type_id, title, status, None))
}
