//! A member's identity verification (본인인증).
//!
//! The service starts a verification for the signed-in caller and hands the web the agency's window and a handle; the
//! web hands back the handle with the id the window returned (`<handle>.<id>`, the requests' `identity_token`), and the
//! service redeems it with the agency, server to server, for the person's CI and name, for that caller alone. Neither is kept: the CI becomes its HMAC (`Vault::identity`) and the name is only
//! compared. The agency is NICE (`crate::nice`).

use async_trait::async_trait;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;

use crate::AppState;

/// The person a verification names. No `Debug`: both values are personal and stay in memory.
pub struct VerifiedPerson {
    /// The CI (연계정보) the agency returned.
    pub ci: String,
    /// The real name the agency returned.
    pub name: String,
}

/// Why a verification token gave no person.
#[derive(Debug)]
pub enum IdentityError {
    /// The agency refused the token: forged, used or expired.
    Refused,
    /// The agency could not be asked.
    Unavailable(String),
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused => write!(f, "the identity verification token was refused"),
            Self::Unavailable(why) => write!(
                f,
                "the identity verification agency could not be asked: {why}"
            ),
        }
    }
}

impl std::error::Error for IdentityError {}

/// A started verification: the agency's window, and the handle the result token is sent back with.
pub struct Started {
    /// The agency's window the browser opens.
    pub auth_url: String,
    /// Sealed to the caller and the window: sent back as the result token's first part.
    pub handle: String,
}

/// Starts verifications and redeems their result tokens.
#[async_trait]
pub trait IdentityVerifier: Send + Sync {
    /// The agency's window where `subject` verifies, which sends the person back to `return_url` with the window's id.
    ///
    /// # Errors
    /// `return_url` is not one of our apps' (refused), or the agency could not be asked.
    async fn start(&self, subject: &str, return_url: &str) -> Result<Started, IdentityError>;

    /// The person `token` names, when `subject` started the verification it finishes.
    ///
    /// # Errors
    /// The agency refused the token, `subject` started no verification it finishes, or the agency could not be asked.
    async fn verify(&self, subject: &str, token: &str) -> Result<VerifiedPerson, IdentityError>;
}

/// Where a started verification sends the person back (contract `IdentityVerificationStart`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityVerificationStart {
    /// The page of ours the window sends the person back to.
    pub return_url: String,
}

/// `POST /v1/members/me/identity-verifications`: the agency's window for the signed-in caller (`201 {auth_url, handle}`),
/// `422` for a return URL outside our apps, `503` with no agency configured or reachable.
pub async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<IdentityVerificationStart>,
) -> Response {
    let subject = match crate::subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let Some(identity) = state.identity.as_deref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match identity.start(&subject, &body.return_url).await {
        Ok(started) => (
            StatusCode::CREATED,
            Json(json!({ "auth_url": started.auth_url, "handle": started.handle })),
        )
            .into_response(),
        Err(IdentityError::Refused) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": "return_url_refused" })),
        )
            .into_response(),
        Err(IdentityError::Unavailable(why)) => {
            tracing::warn!(why, "the identity verification agency could not be asked");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// The `OpenAPI` path of starting a verification.
#[must_use]
pub fn openapi_paths() -> serde_json::Map<String, serde_json::Value> {
    let serde_json::Value::Object(paths) = json!({
        "/v1/members/me/identity-verifications": {
            "post": {
                "operationId": "startIdentityVerification",
                "summary": "본인인증 시작: 본인인증 기관(NICE)의 창 주소와 이 로그인에 봉인된 handle 을 준다. 창이 돌려준 web_transaction_id 를 붙인 \"<handle>.<web_transaction_id>\" 가 가입·사업자·사무소 청구의 identity_token 이다(10분 안, 한 번).",
                "security": [{ "memberToken": [] }],
                "requestBody": crate::body("IdentityVerificationStart"),
                "responses": {
                    "201": crate::answer("본인인증 창과 handle.", "IdentityVerification"),
                    "401": crate::inbox::unsigned(),
                    "422": { "description": "result return_url_refused: 돌아갈 주소가 우리 앱(browser_origins)의 것이 아니다." },
                    "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 본인인증 기관이 아직 설정되지 않았거나(계약 전 값 없음) 닿지 못했다." }
                }
            }
        }
    }) else {
        unreachable!("a JSON object literal")
    };
    paths
}
