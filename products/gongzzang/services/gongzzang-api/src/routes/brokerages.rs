//! `/me/brokerages` — 중개사 인증: 회원 서비스가 적은 이름을 가입 때 본인인증한 이름과 견주고, 등록번호로 중개사 명부에서 사무소
//! 대표를 찾아 소속으로 올려요. 대표가 아닌 소속(소속 공인중개사·중개보조원)은 대표가 건넨 사무소 초대 코드로
//! 들어와요(`/me/brokerage-invites/{code}`): 대표가 받는 단계 없이 바로 소속이고, 명부의 그 사무소에 실명이 있으면
//! 명부의 직위로, 없으면 중개보조원으로 시작해요. 직위는 대표가 정하고(`/me/brokerages/{id}/members`), 대표가
//! 내보낼 수 있어요. 소속이 곧 중개사예요(토큰 역할이 아니에요). 실명은 회원 서비스가 비교에만 쓰고, 여기서도
//! 남기지 않아요.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use foundation_platform_client::{
    BrokerageClaimed, BrokerageInvite, BrokerageInvited, BrokerageMembership, InvitedBrokerage,
    OfficeMember, OfficeMemberChanged,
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

/// `POST /me/brokerages` 요청 — 사무소 등록번호와 대표자 이름. 이름이 개인 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimBrokerageRequest {
    /// 중개사무소 등록번호.
    pub registration_no: String,
    /// 대표자 이름 — 본인인증한 이름 그대로예요.
    pub representative_name: String,
}

/// `POST /me/brokerages` — 대표의 중개사 인증. 대표면 소속(200)으로 답해요. 대표가 아닌 소속은
/// `brokerage-not-representative-claim` 으로 거절해요(초대 코드로 들어와요).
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
            &body.representative_name,
        )
        .await
        .map_err(|error| refused(&error))?;
    joined(claimed)
}

/// `POST /me/brokerage-invites/{code}/join` 요청 — 합류하는 회원의 이름. 개인 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinBrokerageRequest {
    /// 본인인증한 이름 그대로예요.
    pub name: String,
}

/// `POST /me/brokerage-invites/{code}/join` — 초대 코드로 사무소에 합류해요. 명부가 그 사무소 소속으로 두면
/// 소속(200), 아니면 사유로 거절해요.
#[tracing::instrument(skip(state, auth, code, body), fields(actor = %auth.member_id))]
pub async fn join_brokerage(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(code): Path<String>,
    Json(body): Json<JoinBrokerageRequest>,
) -> Result<Response, ProblemResponse> {
    let claimed = client(&state.members)?
        .join_brokerage(auth.token.as_str(), &code, &body.name)
        .await
        .map_err(|error| refused(&error))?;
    joined(claimed)
}

/// 인증·합류의 답: 소속이면 200, 아니면 웹이 보여 줄 문제.
fn joined(claimed: BrokerageClaimed) -> Result<Response, ProblemResponse> {
    let (type_id, title, status) = match claimed {
        BrokerageClaimed::Joined(membership) => return Ok(Json(membership).into_response()),
        BrokerageClaimed::Refused(outcome) => claim_refusal(&outcome),
        BrokerageClaimed::NotVerified => (
            "identity-not-verified",
            "본인인증을 마친 회원만 중개사 인증을 할 수 있어요",
            StatusCode::FORBIDDEN,
        ),
        BrokerageClaimed::NotNow(why) => not_now(&why),
        BrokerageClaimed::OfficeNotInRoster => (
            "brokerage-office-pending",
            "사무소가 아직 명부에 오르지 않았어요. 하루 이틀 뒤 다시 해 주세요",
            StatusCode::CONFLICT,
        ),
        BrokerageClaimed::Unavailable => (
            "brokerage-registry-unavailable",
            "지금은 중개사 명부를 확인할 수 없어요. 잠시 후 다시 해 주세요",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        BrokerageClaimed::NotAMember => not_a_member(),
    };
    Err(problem(type_id, title, status, None))
}

/// 지금은 답하지 않는 신청: 하루 거절 횟수를 다 썼거나, 방금 누른 신청에 답하는 중이에요.
pub(super) fn not_now(why: &str) -> (&'static str, &'static str, StatusCode) {
    if why == "still_answering" {
        return (
            "claim-still-answering",
            "방금 누른 신청을 확인하고 있어요. 잠시 뒤 결과를 봐 주세요",
            StatusCode::TOO_MANY_REQUESTS,
        );
    }
    (
        "claim-too-many",
        "공짱에서 하루에 할 수 있는 신청 횟수를 다 썼어요. 내일 다시 해 주세요",
        StatusCode::TOO_MANY_REQUESTS,
    )
}

const fn not_a_member() -> (&'static str, &'static str, StatusCode) {
    (
        "member-not-found",
        "회원 가입이 필요해요",
        StatusCode::NOT_FOUND,
    )
}

const UNKNOWN_INVITE: (&str, &str) = (
    "brokerage-invite-unknown",
    "지금 쓸 수 있는 초대 코드가 아니에요. 대표에게 새 코드를 받아 주세요",
);

/// 회원 서비스가 거절한 사유(`invalid`·`name_mismatch`·`no_match`·`office_not_open`·
/// `not_representative`·`unknown_invite`·`in_business`)의 문제 종류.
fn claim_refusal(outcome: &str) -> (&'static str, &'static str, StatusCode) {
    let (type_id, title) = match outcome {
        "name_mismatch" => (
            "identity-name-mismatch",
            "적은 이름이 본인인증한 이름과 달라요. 이름을 바꾸셨으면 본인인증을 다시 해 주세요",
        ),
        "no_match" => (
            "brokerage-not-found",
            "중개사 명부의 그 사무소에서 본인 이름을 찾지 못했어요",
        ),
        "office_not_open" => (
            "brokerage-not-open",
            "중개사 명부에 그 사무소가 영업중으로 올라 있지 않아요",
        ),
        "not_representative" => (
            "brokerage-not-representative-claim",
            "사무소 대표만 등록번호로 인증해요. 대표에게 초대 코드를 받아 합류해 주세요",
        ),
        "unknown_invite" => UNKNOWN_INVITE,
        "in_business" => (
            "brokerage-in-business",
            "회사(사업자)에 소속된 회원은 중개사무소에 들 수 없어요. 회사에서 먼저 나와 주세요",
        ),
        _ => ("brokerage-claim-invalid", "등록번호를 확인해 주세요"),
    };
    (type_id, title, StatusCode::UNPROCESSABLE_ENTITY)
}

/// `GET /me/brokerages/{brokerage_id}/invite` — 대표가 보는 사무소의 지금 초대 코드(없거나 기한이 지났으면 새로
/// 만들어요).
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn brokerage_invite(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(brokerage_id): Path<String>,
) -> Result<Json<BrokerageInvite>, ProblemResponse> {
    invite(&state, &auth, &brokerage_id, false).await
}

/// `POST /me/brokerages/{brokerage_id}/invite` — 대표가 초대 코드를 다시 만들어요. 옛 코드는 바로 못 써요.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn remake_brokerage_invite(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(brokerage_id): Path<String>,
) -> Result<Json<BrokerageInvite>, ProblemResponse> {
    invite(&state, &auth, &brokerage_id, true).await
}

async fn invite(
    state: &BrokeragesState,
    auth: &AuthenticatedUser,
    brokerage_id: &str,
    remake: bool,
) -> Result<Json<BrokerageInvite>, ProblemResponse> {
    client(&state.members)?
        .brokerage_invite(auth.token.as_str(), brokerage_id, remake)
        .await
        .map_err(|error| refused(&error))?
        .map(Json)
        .ok_or_else(not_representative)
}

/// `GET /me/brokerage-invites/{code}` — 초대 코드가 부르는 사무소. 합류 전에 확인해요.
#[tracing::instrument(skip(state, auth, code), fields(actor = %auth.member_id))]
pub async fn invited_brokerage(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(code): Path<String>,
) -> Result<Json<InvitedBrokerage>, ProblemResponse> {
    let invited = client(&state.members)?
        .invited_brokerage(auth.token.as_str(), &code)
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match invited {
        BrokerageInvited::Office(office) => return Ok(Json(office)),
        BrokerageInvited::NotAMember => not_a_member(),
        BrokerageInvited::NotNow(why) => not_now(&why),
        BrokerageInvited::Unknown => (
            UNKNOWN_INVITE.0,
            UNKNOWN_INVITE.1,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    };
    Err(problem(type_id, title, status, None))
}

fn not_representative() -> ProblemResponse {
    problem(
        "brokerage-not-representative",
        "그 사무소의 대표만 할 수 있어요",
        StatusCode::FORBIDDEN,
        None,
    )
}

/// `GET /me/brokerages/{brokerage_id}/members` 응답.
#[derive(Debug, Serialize)]
pub struct OfficeMembersResponse {
    /// 지금 소속 인원(대표 먼저). 이름은 없고 가린 이메일만 있어요.
    pub members: Vec<OfficeMember>,
}

/// `GET /me/brokerages/{brokerage_id}/members` — 대표가 보는 사무소의 지금 소속 인원.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn office_members(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(brokerage_id): Path<String>,
) -> Result<Json<OfficeMembersResponse>, ProblemResponse> {
    client(&state.members)?
        .office_members(auth.token.as_str(), &brokerage_id)
        .await
        .map_err(|error| refused(&error))?
        .map(|members| Json(OfficeMembersResponse { members }))
        .ok_or_else(not_representative)
}

/// `POST /me/brokerages/{brokerage_id}/members/{member_id}` 요청 — 대표가 정하는 직위.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeMemberRoleRequest {
    /// `broker`(소속 공인중개사) 또는 `assistant`(중개보조원).
    pub role: String,
}

/// `POST /me/brokerages/{brokerage_id}/members/{member_id}` — 대표가 소속 인원의 직위를 정해요. 명부와 달라도
/// 막지 않아요.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn set_office_member_role(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path((brokerage_id, member_id)): Path<(String, String)>,
    Json(body): Json<OfficeMemberRoleRequest>,
) -> Result<Response, ProblemResponse> {
    change_member(&state, &auth, (&brokerage_id, &member_id), Some(&body.role)).await
}

/// `POST /me/brokerages/{brokerage_id}/members/{member_id}/remove` — 대표가 소속 인원을 내보내요.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn remove_office_member(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path((brokerage_id, member_id)): Path<(String, String)>,
) -> Result<Response, ProblemResponse> {
    change_member(&state, &auth, (&brokerage_id, &member_id), None).await
}

async fn change_member(
    state: &BrokeragesState,
    auth: &AuthenticatedUser,
    (brokerage_id, member_id): (&str, &str),
    role: Option<&str>,
) -> Result<Response, ProblemResponse> {
    let changed = client(&state.members)?
        .change_office_member(auth.token.as_str(), brokerage_id, member_id, role)
        .await
        .map_err(|error| refused(&error))?;
    match changed {
        OfficeMemberChanged::Set(membership) => Ok(Json(membership).into_response()),
        OfficeMemberChanged::Removed => Ok(StatusCode::NO_CONTENT.into_response()),
        OfficeMemberChanged::NotRepresentative => Err(not_representative()),
        OfficeMemberChanged::Invalid => Err(problem(
            "brokerage-role-invalid",
            "소속 공인중개사나 중개보조원만 정할 수 있어요",
            StatusCode::UNPROCESSABLE_ENTITY,
            None,
        )),
        OfficeMemberChanged::NoMember => Err(problem(
            "brokerage-member-not-found",
            "그 사무소에 지금 그 회원이 없어요",
            StatusCode::NOT_FOUND,
            None,
        )),
    }
}
