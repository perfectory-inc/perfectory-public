//! `/me/businesses` — 사업자 인증(직거래): 회원 서비스가 사업자번호·개업일·상호·사업장 주소와 본인인증 결과의
//! 실명을 국세청 진위확인에 물어 모두 맞고 계속사업자면 신청을 받아요. 주소를 장소로 놓는 몇 분 동안 '확인 중'이고,
//! 그다음 그 사업자의 대표로 올리거나, 중개사무소면 거절하거나(중개사무소 인증으로), 다른 대표가 있으면 직원
//! 확인으로 보내요. 그 사업자로 자기 매물을 직접 낼 수 있어요. 실명은 회원 서비스가 비교에만 쓰고, 여기서도
//! 남기지 않아요.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use foundation_platform_client::{
    BusinessClaim, BusinessClaimState, BusinessClaimed, BusinessMembership,
};
use product_identity_infrastructure::middleware::AuthenticatedUser;
use serde::{Deserialize, Serialize};

// 사무소 소속과 같은 회원 서비스·같은 미들웨어 묶음에 놓여요.
use super::brokerages::BrokeragesState;
use super::members::{client, refused};
use crate::http::problem::{problem, ProblemResponse};

/// `GET /me/businesses` 응답.
#[derive(Debug, Serialize)]
pub struct MyBusinessesResponse {
    /// 내가 대표로 인증된 사업자. 비었으면 직거래 매물을 낼 수 없어요.
    pub businesses: Vec<BusinessMembership>,
    /// 내 최근 사업자 인증 신청과 결과(새것부터). `checking` 이 있으면 웹이 잠시 뒤 다시 읽어요.
    pub claims: Vec<BusinessClaimState>,
}

/// `GET /me/businesses` — 내 사업자.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn list_my_businesses(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
) -> Result<Json<MyBusinessesResponse>, ProblemResponse> {
    let members = client(&state.members)?;
    let (businesses, claims) = tokio::try_join!(
        members.businesses(auth.token.as_str()),
        members.business_claims(auth.token.as_str()),
    )
    .map_err(|error| refused(&error))?;
    Ok(Json(MyBusinessesResponse { businesses, claims }))
}

/// `POST /me/businesses` 요청 — 사업자등록증의 사업자번호·개업일·상호·사업장 주소와 본인인증 결과 토큰. 토큰이 개인
/// 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimBusinessRequest {
    /// 사업자등록번호 10자리.
    pub business_no: String,
    /// 사업자등록증의 개업일(`YYYY-MM-DD`).
    pub start_date: String,
    /// 사업자등록증의 상호, 적힌 그대로.
    pub trade_name: String,
    /// 사업자등록증의 사업장 소재지, 적힌 그대로.
    pub address: String,
    /// 본인인증 결과 토큰 — 한 번만 쓸 수 있어요.
    pub identity_token: String,
}

/// `POST /me/businesses` — 사업자 인증 신청. 이미 대표면 그 사업자(200), 국세청이 맞다고 하면 신청(202, 확인 중 또는
/// 직원 확인)으로 답하고, 실패는 웹이 사유를 보여 주도록 문제 종류로 나눠요.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn claim_business(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Json(body): Json<ClaimBusinessRequest>,
) -> Result<Response, ProblemResponse> {
    let claimed = client(&state.members)?
        .claim_business(
            auth.token.as_str(),
            &BusinessClaim {
                business_no: &body.business_no,
                start_date: &body.start_date,
                trade_name: &body.trade_name,
                address: &body.address,
            },
            &body.identity_token,
        )
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match claimed {
        BusinessClaimed::Joined(membership) => return Ok(Json(membership).into_response()),
        BusinessClaimed::Claimed(claim) => {
            return Ok((StatusCode::ACCEPTED, Json(claim)).into_response())
        }
        BusinessClaimed::Refused(outcome) => claim_refusal(&outcome),
        BusinessClaimed::NotVerified => (
            "identity-not-verified",
            "본인인증을 마친 회원만 사업자 인증을 할 수 있어요",
            StatusCode::FORBIDDEN,
        ),
        BusinessClaimed::TooManyFailures => (
            "business-claim-too-many",
            "오늘은 더 시도할 수 없어요. 내일 다시 해 주세요",
            StatusCode::TOO_MANY_REQUESTS,
        ),
        BusinessClaimed::Unavailable => (
            "business-registry-unavailable",
            "지금은 본인인증이나 국세청 조회를 할 수 없어요. 잠시 후 다시 해 주세요",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        BusinessClaimed::NotAMember => (
            "member-not-found",
            "회원 가입이 필요해요",
            StatusCode::NOT_FOUND,
        ),
    };
    Err(problem(type_id, title, status, None))
}

/// 회원 서비스가 거절한 사유의 문제 종류.
fn claim_refusal(outcome: &str) -> (&'static str, &'static str, StatusCode) {
    let (type_id, title) = match outcome {
        "identity_refused" => (
            "identity-refused",
            "본인인증이 끝나지 않았거나 이미 쓴 인증이에요. 다시 인증해 주세요",
        ),
        "identity_mismatch" => (
            "identity-mismatch",
            "가입할 때 본인인증한 분과 다른 분이에요",
        ),
        "no_match" => (
            "business-not-found",
            "국세청 기록과 맞지 않아요. 사업자번호·개업일·상호·사업장 주소를 사업자등록증에 적힌 그대로 적어 주세요",
        ),
        "suspended" => ("business-suspended", "휴업 중인 사업자는 인증할 수 없어요"),
        "closed" => ("business-closed", "폐업한 사업자는 인증할 수 없어요"),
        _ => (
            "business-claim-invalid",
            "사업자번호 10자리·개업일·상호·사업장 주소를 확인해 주세요",
        ),
    };
    (type_id, title, StatusCode::UNPROCESSABLE_ENTITY)
}
