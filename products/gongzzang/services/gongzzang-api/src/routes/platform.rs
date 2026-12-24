//! A member's call to the platform's listing and member services, as the signed-in member: the same method at the same
//! path and query under `/v1`, with its body, its media type, its `If-Match` and its `Idempotency-Key`, and the
//! platform's answer comes back as it is. Who may do what, and what a listing, a claim or a membership holds, is the platform's to say.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{MatchedPath, State};
use axum::http::{header, request::Parts, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use foundation_platform_client::{PlatformApiCall, PlatformApiClient};
use product_identity_infrastructure::middleware::{AuthenticatedUser, MemberToken, SignedIn};

use crate::http::problem::{problem, ProblemResponse};

/// 플랫폼 API 클라이언트. 플랫폼 주소 없이 띄운 개발 서버에서만 없어요.
pub type Platform = Option<Arc<PlatformApiClient>>;

/// 플랫폼 서비스로 그대로 (회원 토큰, 같은 메서드, `/v1` 아래 같은 경로).
#[tracing::instrument(skip_all, fields(actor = %auth.member_id, route = call.extensions.get::<MatchedPath>().map(MatchedPath::as_str)))]
pub async fn pass_to_platform(
    State(platform): State<Platform>,
    Extension(auth): Extension<AuthenticatedUser>,
    call: Parts,
    body: Bytes,
) -> Result<Response, ProblemResponse> {
    pass(platform.as_deref(), &auth.token, &call, &body).await
}

/// 아직·더는 회원이 아닐 수 있는, 로그인한 사람의 요청을 플랫폼 서비스로 그대로.
#[tracing::instrument(skip_all, fields(route = call.extensions.get::<MatchedPath>().map(MatchedPath::as_str)))]
pub async fn pass_signed_in(
    State(platform): State<Platform>,
    Extension(signed_in): Extension<SignedIn>,
    call: Parts,
    body: Bytes,
) -> Result<Response, ProblemResponse> {
    pass(platform.as_deref(), &signed_in.token, &call, &body).await
}

async fn pass(
    platform: Option<&PlatformApiClient>,
    token: &MemberToken,
    call: &Parts,
    body: &[u8],
) -> Result<Response, ProblemResponse> {
    let platform = platform.ok_or_else(|| {
        problem(
            "platform-api-unavailable",
            "서비스가 연결되지 않았어요",
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        )
    })?;
    let headers: HeaderMap = [
        header::CONTENT_TYPE,
        header::IF_MATCH,
        HeaderName::from_static("idempotency-key"),
    ]
    .into_iter()
    .filter_map(|name| {
        let value = call.headers.get(&name)?.clone();
        Some((name, value))
    })
    .collect();
    let path = call
        .uri
        .path_and_query()
        .map_or_else(|| call.uri.path(), |path| path.as_str());
    let passed = PlatformApiCall {
        method: call.method.clone(),
        path: format!("v1{path}"),
        headers,
        body: body.to_vec(),
    };
    let answer = platform
        .send(passed, token.as_str())
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "platform API call failed");
            problem(
                "platform-api-unreachable",
                "서비스가 답하지 않았어요",
                StatusCode::BAD_GATEWAY,
                None,
            )
        })?;
    let mut response = (answer.status, answer.body).into_response();
    if let Some(content_type) = answer
        .content_type
        .and_then(|value| HeaderValue::from_str(&value).ok())
    {
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, content_type);
    }
    Ok(response)
}
