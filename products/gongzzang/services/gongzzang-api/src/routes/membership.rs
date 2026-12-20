//! 가입과 약관 동의: 로그인했지만 아직 회원이 아닌 사람은 본인인증하고 지금의 약관에 동의해 가입해요(한 사람은 한
//! 회원). 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)은 다음 로그인 때 한 번 본인인증해요. 회원은 다음
//! 로그인 때 중대한 변경의 판에 다시 답해요. 약관 판과 동의는 회원 서비스가 정본이에요.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use foundation_platform_client::{ConsentTerms, Consented, IdentityRecorded, SignedUp};
use product_identity_infrastructure::middleware::{AuthenticatedUser, SignedIn};
use serde::{Deserialize, Serialize};

use super::members::{client, refused, Members};
use crate::http::problem::{problem, ProblemResponse};

/// 필수 약관: 동의해야 가입하고, 탈퇴로만 끝나요.
const REQUIRED_KINDS: [&str; 2] = ["terms_of_service", "privacy_policy"];

/// 핸들러 공유 상태.
#[derive(Clone)]
pub struct MembershipState {
    /// 회원 서비스.
    pub members: Members,
}

/// `GET /me/membership` 응답.
#[derive(Debug, Serialize)]
pub struct MembershipResponse {
    /// 이미 회원이면 true.
    pub member: bool,
    /// 본인인증을 가진 회원이면 true. 회원인데 false 면 웹이 본인인증 화면으로 보내요.
    pub identity_verified: bool,
    /// 회원이 아니면 가입 때 답할 지금의 판 전부, 회원이면 아직 답하지 않은 판.
    pub terms: Vec<ConsentTerms>,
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
            member: true,
            identity_verified: true,
            terms: Vec::new(),
        }));
    };
    let token = signed_in.token.as_str();
    let found = members
        .member_ref(token)
        .await
        .map_err(|error| refused(&error))?;
    let member = found.is_some();
    let identity_verified = found.is_some_and(|member| member.identity_verified);
    let terms = if member {
        members.pending_terms(token).await
    } else {
        members.current_terms().await
    }
    .map_err(|error| refused(&error))?;
    Ok(Json(MembershipResponse {
        member,
        identity_verified,
        terms,
    }))
}

/// `POST /me/sign-up` 요청. 본인인증 토큰이 개인 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignUpRequest {
    /// 본인인증 결과 토큰(필수) — 한 번만 쓸 수 있어요.
    pub identity_token: String,
    /// 동의한 지금의 판 id. 필수 종류는 모두 있어야 하고, 빠진 선택 판은 거부로 남아요.
    pub consents: Vec<String>,
}

/// `POST /me/sign-up` — 지금의 약관에 동의하고 가입해요. 새 회원이면 201, 이미 회원이면 200.
///
/// 한 사람은 한 회원이라, 본인인증의 회원이 이미 있으면 이 로그인 수단을 그 회원에 붙이고
/// `member-linked`(409, 다시 로그인)로 답해요. 그 회원이 탈퇴해 지우는 중이면 `member-leaving`(409).
#[tracing::instrument(skip(state, signed_in, body))]
pub async fn sign_up(
    State(state): State<MembershipState>,
    Extension(signed_in): Extension<SignedIn>,
    Json(body): Json<SignUpRequest>,
) -> Result<Response, ProblemResponse> {
    let members = client(&state.members)?;
    let terms = members
        .current_terms()
        .await
        .map_err(|error| refused(&error))?;
    if !required_all_given(&terms, &body.consents) {
        return Err(problem(
            "terms-required",
            "이용약관과 개인정보 수집·이용에 동의해야 가입할 수 있어요",
            StatusCode::UNPROCESSABLE_ENTITY,
            None,
        ));
    }
    let token = signed_in.token.as_str();
    let signed_up = members
        .sign_up(
            token,
            signed_in.claims.name.as_deref(),
            signed_in.claims.effective_email(),
            &body.identity_token,
        )
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match signed_up {
        SignedUp::Created | SignedUp::AlreadyMember => {
            for version in &terms {
                let given = body.consents.contains(&version.terms_id);
                members
                    .consent(token, &version.terms_id, given)
                    .await
                    .map_err(|error| refused(&error))?;
            }
            let status = if signed_up == SignedUp::Created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            return Ok(status.into_response());
        }
        SignedUp::Linked => (
            "member-linked",
            "이미 가입된 계정에 이 로그인 수단을 연결했어요. 다시 로그인해 주세요",
            StatusCode::CONFLICT,
        ),
        SignedUp::Leaving => (
            "member-leaving",
            "탈퇴를 처리하고 있는 계정이에요. 처리가 끝난 다음 날부터 다시 가입할 수 있어요",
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
        IdentityRecorded::Leaving => (
            "member-leaving",
            "탈퇴를 처리하고 있는 계정이에요. 처리가 끝난 다음 날부터 다시 쓸 수 있어요",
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

/// `POST /me/consents` — 회원이 판들에 답해요(로그인 때 물은 판, 또는 동의 관리). 모두 받으면 204.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn answer(
    State(state): State<MembershipState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Json(body): Json<ConsentsRequest>,
) -> Result<StatusCode, ProblemResponse> {
    let members = client(&state.members)?;
    for answer in &body.answers {
        match members
            .consent(auth.token.as_str(), &answer.terms_id, answer.given)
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

/// Every current required version is among the ones given.
fn required_all_given(terms: &[ConsentTerms], given: &[String]) -> bool {
    terms.iter().all(|version| {
        !REQUIRED_KINDS.contains(&version.kind.as_str()) || given.contains(&version.terms_id)
    })
}

#[cfg(test)]
mod tests {
    use foundation_platform_client::ConsentTerms;

    use super::required_all_given;

    fn version(terms_id: &str, kind: &str) -> ConsentTerms {
        ConsentTerms {
            terms_id: terms_id.to_owned(),
            kind: kind.to_owned(),
            title: terms_id.to_owned(),
            effective_from: "2026-12-20".to_owned(),
            major: true,
            body: "본문".to_owned(),
            recipients: Vec::new(),
            refusal_right: String::new(),
            refusal_consequence: String::new(),
        }
    }

    #[test]
    fn sign_up_needs_every_required_version_and_no_optional_one() {
        let terms = [
            version("tos", "terms_of_service"),
            version("privacy", "privacy_policy"),
            version("marketing", "marketing"),
        ];
        let given = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        assert!(!required_all_given(&terms, &given(&["tos", "marketing"])));
        assert!(required_all_given(&terms, &given(&["tos", "privacy"])));
    }
}
