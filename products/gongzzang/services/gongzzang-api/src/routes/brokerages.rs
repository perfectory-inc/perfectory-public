//! `/me/brokerages` — 중개사 인증: 회원 서비스가 본인인증 결과의 실명과 등록번호로 중개사 명부에서 사무소
//! 대표를 찾아 소속으로 올려요. 대표가 아닌 소속(소속공인중개사·보조원)은 신청만 남고 그 사무소 대표가 승인해야
//! 들어가요. 소속이 곧 중개사예요(토큰 역할이 아니에요). 실명은 회원 서비스가 비교에만 쓰고, 여기서도 남기지 않아요.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use foundation_platform_client::{
    BrokerageClaimed, BrokerageDecided, BrokerageMembership, BrokerageRequest,
};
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

/// `POST /me/brokerages` 요청 — 사무소 등록번호와 본인인증 결과 토큰. 토큰이 개인 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimBrokerageRequest {
    /// 중개사무소 등록번호.
    pub registration_no: String,
    /// 본인인증 결과 토큰 — 한 번만 쓸 수 있어요.
    pub identity_token: String,
}

/// `POST /me/brokerages` — 중개사 인증. 대표면 소속(200), 그 밖의 소속은 대표 승인 대기(202, 신청)로 답해요.
///
/// 실패는 웹이 사유를 보여 주도록 문제 종류로 나눠요.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn claim_brokerage(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Json(body): Json<ClaimBrokerageRequest>,
) -> Result<Response, ProblemResponse> {
    let claimed = client(&state.members)?
        .claim_brokerage(
            auth.token.as_str(),
            &body.registration_no,
            &body.identity_token,
        )
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match claimed {
        BrokerageClaimed::Joined(membership) => return Ok(Json(membership).into_response()),
        BrokerageClaimed::Requested(request) => {
            return Ok((StatusCode::ACCEPTED, Json(request)).into_response())
        }
        BrokerageClaimed::Refused(outcome) => claim_refusal(&outcome),
        BrokerageClaimed::NotVerified => (
            "identity-not-verified",
            "본인인증을 마친 회원만 중개사 인증을 할 수 있어요",
            StatusCode::FORBIDDEN,
        ),
        BrokerageClaimed::TooManyFailures => (
            "brokerage-claim-too-many",
            "오늘은 더 시도할 수 없어요. 내일 다시 해 주세요",
            StatusCode::TOO_MANY_REQUESTS,
        ),
        BrokerageClaimed::OfficeNotInRoster => (
            "brokerage-office-pending",
            "사무소가 아직 명부에 오르지 않았어요. 하루 이틀 뒤 다시 해 주세요",
            StatusCode::CONFLICT,
        ),
        BrokerageClaimed::Unavailable => (
            "identity-unavailable",
            "지금은 본인인증을 확인할 수 없어요. 잠시 후 다시 해 주세요",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        BrokerageClaimed::NotAMember => (
            "member-not-found",
            "회원 가입이 필요해요",
            StatusCode::NOT_FOUND,
        ),
    };
    Err(problem(type_id, title, status, None))
}

/// 회원 서비스가 거절한 사유(`invalid`·`identity_refused`·`identity_mismatch`·`no_match`·`office_not_open`·
/// `assistant`)의 문제 종류.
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
            "brokerage-not-found",
            "중개사 명부에서 그 등록번호와 본인 이름을 찾지 못했어요",
        ),
        "office_not_open" => (
            "brokerage-not-open",
            "중개사 명부에 그 사무소가 영업중으로 올라 있지 않아요",
        ),
        "assistant" => (
            "brokerage-assistant",
            "중개보조원은 매물을 광고할 수 없어 사무소 인증을 받을 수 없어요",
        ),
        _ => ("brokerage-claim-invalid", "등록번호를 확인해 주세요"),
    };
    (type_id, title, StatusCode::UNPROCESSABLE_ENTITY)
}

/// `GET /me/brokerages/{brokerage_id}/requests` 응답.
#[derive(Debug, Serialize)]
pub struct BrokerageRequestsResponse {
    /// 대표 승인을 기다리는 신청, 오래된 것부터.
    pub requests: Vec<BrokerageRequest>,
}

/// `GET /me/brokerages/{brokerage_id}/requests` — 내가 대표인 사무소에 들어오려는 신청.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn list_brokerage_requests(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(brokerage_id): Path<String>,
) -> Result<Json<BrokerageRequestsResponse>, ProblemResponse> {
    client(&state.members)?
        .brokerage_requests(auth.token.as_str(), &brokerage_id)
        .await
        .map_err(|error| refused(&error))?
        .map(|requests| Json(BrokerageRequestsResponse { requests }))
        .ok_or_else(not_representative)
}

/// `POST /me/brokerages/{brokerage_id}/requests/{member_id}` 요청.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecideBrokerageRequest {
    /// 승인이면 `true`, 거절이면 `false`.
    pub approve: bool,
}

/// `POST /me/brokerages/{brokerage_id}/requests/{member_id}` — 대표가 신청을 승인하거나 거절해요.
/// 승인이면 그 회원의 소속(200), 거절이면 204.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn decide_brokerage_request(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path((brokerage_id, member_id)): Path<(String, String)>,
    Json(body): Json<DecideBrokerageRequest>,
) -> Result<Response, ProblemResponse> {
    let decided = client(&state.members)?
        .decide_brokerage_request(auth.token.as_str(), &brokerage_id, &member_id, body.approve)
        .await
        .map_err(|error| refused(&error))?;
    match decided {
        BrokerageDecided::Approved(membership) => Ok(Json(membership).into_response()),
        BrokerageDecided::Refused => Ok(StatusCode::NO_CONTENT.into_response()),
        BrokerageDecided::NotRepresentative => Err(not_representative()),
        BrokerageDecided::NoRequest => Err(problem(
            "brokerage-request-not-found",
            "기다리는 신청이 없어요",
            StatusCode::NOT_FOUND,
            None,
        )),
    }
}

fn not_representative() -> ProblemResponse {
    problem(
        "brokerage-not-representative",
        "그 사무소의 대표만 할 수 있어요",
        StatusCode::FORBIDDEN,
        None,
    )
}
