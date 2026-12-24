//! 가입과 약관 동의: 로그인했지만 아직 회원이 아닌 사람은 본인인증하고 가입의 필수 약관에 동의해 가입해요(한 사람은
//! 한 회원). 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)은 다음 로그인 때 한 번 본인인증해요. 약관은 필요한
//! 행동을 할 때 그 행동의 판만 물어요(회원 계약 x-member.consents): 가입의 필수 판이 중대하게 바뀌면 다음 로그인 때,
//! 다른 행동의 판은 그 행동을 할 때. 약관 판과 동의는 회원 서비스가 정본이에요.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use foundation_platform_client::{
    Consent, ConsentAction, ConsentTerms, Consented, IdentityRecorded, SignInState, SignedUp,
    Standing,
};
use product_identity_infrastructure::middleware::SignedIn;
use serde::{Deserialize, Serialize};

use super::members::{client, refused, Members};
use crate::http::problem::{problem, ProblemResponse};

/// 가입과 회원 유지(회원 계약 x-member.consents 의 이름).
const MEMBERSHIP: &str = "membership";

/// 핸들러 공유 상태.
#[derive(Clone)]
pub struct MembershipState {
    /// 회원 서비스.
    pub members: Members,
}

/// `GET /me/membership` 응답.
#[derive(Debug, Serialize)]
pub struct MembershipResponse {
    /// 이 로그인의 지금: 가입 전, 회원, 정지, 탈퇴. 본인인증이 없는 회원은 웹이 본인인증 화면으로 보내요.
    #[serde(flatten)]
    pub standing: Standing,
    /// 가입의 판: 회원이 아니면 가입 화면이 묻는 지금의 판 전부, 회원이면 아직 동의하지 않은 판.
    pub terms: ConsentAction,
}

/// `GET /me/membership` — 로그인한 사람이 회원인지와 답할 약관. 웹이 로그인 뒤 가입·동의 화면으로 보내요.
#[tracing::instrument(skip(state, signed_in))]
pub async fn membership(
    State(state): State<MembershipState>,
    Extension(signed_in): Extension<SignedIn>,
) -> Result<Json<MembershipResponse>, ProblemResponse> {
    // Only a dev server runs without the member service, and there every sign-in is a member (`DevMembers`).
    let Some(members) = state.members.as_deref() else {
        return Ok(Json(MembershipResponse {
            standing: Standing {
                state: SignInState::Member,
                identity_verified: true,
                suspension: None,
                may_return_until: None,
            },
            terms: ConsentAction {
                action: MEMBERSHIP.to_owned(),
                published: true,
                required: Vec::new(),
                offered: Vec::new(),
                identity_ready: true,
            },
        }));
    };
    let token = signed_in.token.as_str();
    let standing = members
        .standing(token)
        .await
        .map_err(|error| refused(&error))?;
    let terms = match standing.state {
        SignInState::Member | SignInState::Suspended => {
            members.my_action_terms(token, MEMBERSHIP).await
        }
        SignInState::None | SignInState::Left => members.action_terms(MEMBERSHIP).await,
    }
    .map_err(|error| refused(&error))?;
    Ok(Json(MembershipResponse { standing, terms }))
}

/// `POST /me/sign-up` 요청. 본인인증 토큰이 개인 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignUpRequest {
    /// 본인인증 결과 토큰(필수) — 한 번만 쓸 수 있어요.
    pub identity_token: String,
    /// 동의한 지금의 판 id: 가입의 필수 판 전부와 고른 선택 판. 회원 서비스가 가입과 같이 남겨요.
    pub consents: Vec<String>,
}

/// `POST /me/sign-up` — 가입의 필수 약관에 동의하고 가입해요. 새 회원이면 201, 이미 회원이면 200.
///
/// 한 사람은 한 회원이라, 본인인증의 회원이 이미 있으면 이 로그인 수단을 그 회원에 붙이고
/// `member-linked`(409, 다시 로그인)로 답해요. 그 회원의 정보를 지우는 중이면 `member-erasing`(409). 필수 판이 빠졌으면
/// 회원 서비스가 본인인증을 쓰기 전에 거절해 `consent-required`(403, 남은 판)로 답해요.
#[tracing::instrument(skip(state, signed_in, body))]
pub async fn sign_up(
    State(state): State<MembershipState>,
    Extension(signed_in): Extension<SignedIn>,
    Json(body): Json<SignUpRequest>,
) -> Result<Response, ProblemResponse> {
    let signed_up = client(&state.members)?
        .sign_up(
            signed_in.token.as_str(),
            (
                signed_in.claims.name.as_deref(),
                signed_in.claims.effective_email(),
            ),
            &body.identity_token,
            &body.consents,
        )
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match signed_up {
        SignedUp::Created => return Ok(StatusCode::CREATED.into_response()),
        SignedUp::AlreadyMember => return Ok(StatusCode::OK.into_response()),
        SignedUp::ConsentRequired(action) => return Err(consent_required(&action)),
        SignedUp::ConsentNotCurrent => (
            "terms-not-current",
            "지금 시행 중인 약관이 아니에요. 화면을 새로 고쳐 주세요",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        SignedUp::ConsentUnpublished => (
            "consent-unpublished",
            "약관을 준비하고 있어요. 약관이 게시되면 가입할 수 있어요",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        SignedUp::Linked => (
            "member-linked",
            "이미 가입된 계정에 이 로그인 수단을 연결했어요. 다시 로그인해 주세요",
            StatusCode::CONFLICT,
        ),
        SignedUp::Leaving => (
            "member-leaving",
            "탈퇴한 계정이에요. 화면을 새로 고치면 돌아올 수 있어요",
            StatusCode::CONFLICT,
        ),
        SignedUp::Erasing => (
            "member-erasing",
            "탈퇴한 계정의 지난 정보를 지우고 있어요. 다 지운 뒤에 새로 가입할 수 있어요",
            StatusCode::CONFLICT,
        ),
        SignedUp::IdentityRefused => (
            "identity-refused",
            "본인인증이 끝나지 않았거나 이미 쓴 인증이에요. 다시 인증해 주세요",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        SignedUp::Unavailable => (
            "identity-unavailable",
            IDENTITY_UNAVAILABLE,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    };
    Err(problem(type_id, title, status, None))
}

/// 행동에 동의하지 않은 판이 남았을 때의 거절(403 `consent-required`): 남은 판을 `terms` 에 담아요. 웹은 그 자리에서
/// 판을 보여 주고 동의를 받은 뒤 같은 요청을 다시 보내요.
pub fn consent_required(action: &ConsentAction) -> ProblemResponse {
    let mut refused = problem(
        "consent-required",
        "동의가 필요한 약관이 있어요",
        StatusCode::FORBIDDEN,
        None,
    );
    refused.body.terms = serde_json::to_value(action).ok().map(Box::new);
    refused
}

/// 본인인증 기관이 설정되지 않았거나(계약 전) 닿지 않을 때의 문구.
pub const IDENTITY_UNAVAILABLE: &str = "본인인증 준비 중이에요. 잠시 후 다시 해 주세요";

/// `POST /me/identity` 요청. 본인인증 토큰이 개인 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordIdentityRequest {
    /// 본인인증 결과 토큰 — 한 번만 쓸 수 있어요.
    pub identity_token: String,
}

/// `POST /me/identity` — 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)이 한 번 본인인증해요(204).
///
/// 한 사람은 한 회원이라, 다른 회원이 그 본인인증을 가졌으면 이 로그인 수단을 그 회원에 붙이고 이 회원은 탈퇴해요:
/// `member-linked`(409, 다시 로그인).
#[tracing::instrument(skip(state, signed_in, body))]
pub async fn record_identity(
    State(state): State<MembershipState>,
    Extension(signed_in): Extension<SignedIn>,
    Json(body): Json<RecordIdentityRequest>,
) -> Result<StatusCode, ProblemResponse> {
    let recorded = client(&state.members)?
        .record_identity(signed_in.token.as_str(), &body.identity_token)
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match recorded {
        IdentityRecorded::Verified => return Ok(StatusCode::NO_CONTENT),
        IdentityRecorded::Linked => (
            "member-linked",
            "이미 가입된 계정에 이 로그인 수단을 연결했어요. 다시 로그인해 주세요",
            StatusCode::CONFLICT,
        ),
        IdentityRecorded::OtherLeft => (
            "member-other-left",
            "같은 분의 다른 계정이 탈퇴해 있어요. 그 계정으로 로그인하면 돌아올 수 있고, 지난 정보를 모두 지운 뒤에는 이 계정으로 할 수 있어요",
            StatusCode::CONFLICT,
        ),
        IdentityRecorded::Refused(outcome) if outcome == "identity_mismatch" => (
            "identity-mismatch",
            "이 계정에 본인인증한 분과 다른 분이에요",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        IdentityRecorded::Refused(_) => (
            "identity-refused",
            "본인인증이 끝나지 않았거나 이미 쓴 인증이에요. 다시 인증해 주세요",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        IdentityRecorded::NotAMember => (
            "member-not-found",
            "회원 가입이 필요해요",
            StatusCode::NOT_FOUND,
        ),
        IdentityRecorded::Unavailable => (
            "identity-unavailable",
            IDENTITY_UNAVAILABLE,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    };
    Err(problem(type_id, title, status, None))
}

/// `GET /me/consents` 응답: 동의 관리.
#[derive(Debug, Serialize)]
pub struct ConsentsResponse {
    /// 지금의 판, 종류마다 하나.
    pub terms: Vec<ConsentTerms>,
    /// 회원이 답한 판마다 지금의 동의 또는 철회.
    pub consents: Vec<Consent>,
    /// 탈퇴로만 끝나는 종류(가입의 필수 종류): 동의 관리에서 끄지 못해요.
    pub required_kinds: Vec<String>,
}

/// `GET /me/consents` — 동의 관리: 지금의 판과 회원의 답. 선택 판은 언제든 켜고 꺼요.
#[tracing::instrument(skip(state, signed_in))]
pub async fn consents(
    State(state): State<MembershipState>,
    Extension(signed_in): Extension<SignedIn>,
) -> Result<Json<ConsentsResponse>, ProblemResponse> {
    let members = client(&state.members)?;
    let token = signed_in.token.as_str();
    let (terms, consents, membership) = tokio::try_join!(
        members.current_terms(),
        members.consents(token),
        members.action_terms(MEMBERSHIP),
    )
    .map_err(|error| refused(&error))?;
    let required_kinds = membership
        .required
        .into_iter()
        .map(|version| version.kind)
        .collect();
    Ok(Json(ConsentsResponse {
        terms,
        consents,
        required_kinds,
    }))
}

/// `POST /me/consents` 요청: 판마다 동의 또는 거부.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsentsRequest {
    /// 답들.
    pub answers: Vec<ConsentAnswer>,
}

/// 판 하나에 대한 답.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsentAnswer {
    /// 판 id.
    pub terms_id: String,
    /// 동의면 true, 거부·철회면 false.
    pub given: bool,
}

/// `POST /me/consents` — 회원이 판들에 답해요(로그인 때 물은 판, 행동이 물은 판, 동의 관리). 모두 받으면 204.
#[tracing::instrument(skip(state, signed_in, body))]
pub async fn answer(
    State(state): State<MembershipState>,
    Extension(signed_in): Extension<SignedIn>,
    Json(body): Json<ConsentsRequest>,
) -> Result<StatusCode, ProblemResponse> {
    let members = client(&state.members)?;
    for answer in &body.answers {
        match members
            .consent(signed_in.token.as_str(), &answer.terms_id, answer.given)
            .await
            .map_err(|error| refused(&error))?
        {
            Consented::Recorded => {}
            Consented::NotCurrent => {
                return Err(problem(
                    "terms-not-current",
                    "지금 시행 중인 약관이 아니에요. 화면을 새로 고쳐 주세요",
                    StatusCode::UNPROCESSABLE_ENTITY,
                    None,
                ))
            }
            Consented::Required => {
                return Err(problem(
                    "terms-required",
                    "이용약관과 개인정보 수집·이용은 탈퇴로만 철회할 수 있어요",
                    StatusCode::CONFLICT,
                    None,
                ))
            }
        }
    }
    Ok(StatusCode::NO_CONTENT)
}
