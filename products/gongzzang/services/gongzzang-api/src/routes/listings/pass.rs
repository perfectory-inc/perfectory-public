//! `/listings…` — a member's call to the platform listing service, as the signed-in member: the same method at the
//! same path and query under `/v1` (the list, the map's tiles of it and one listing as the member sees them, a new draft, an edit with its
//! `If-Match`, the newest version with its photos' signed GETs, a shown listing's photos' signed GETs, a photo's upload and
//! confirm, a report of someone's listing), and the platform's answer comes back as it is. Who may do what, and what a listing
//! holds, is the platform's to say.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, request::Parts, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use product_identity_infrastructure::middleware::AuthenticatedUser;

use crate::http::problem::{problem, ProblemResponse};

use super::state::ListingsState;

/// 플랫폼 매물 서비스로 그대로 (회원 토큰, 같은 메서드, `/v1` 아래 같은 경로).
#[tracing::instrument(skip_all, fields(actor = %auth.member_id, path = %call.uri.path()))]
pub async fn pass_to_platform(
    State(state): State<ListingsState>,
    Extension(auth): Extension<AuthenticatedUser>,
    call: Parts,
    body: Bytes,
) -> Result<Response, ProblemResponse> {
    let listings = state.listing_api.as_deref().ok_or_else(|| {
        problem(
            "listing-api-unavailable",
            "매물 서비스가 연결되지 않았어요",
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        )
    })?;
    let if_match = call
        .headers
        .get(header::IF_MATCH)
        .and_then(|value| value.to_str().ok());
    let answer = listings
        .send(
            call.method.clone(),
            &format!(
                "v1{}",
                call.uri
                    .path_and_query()
                    .map_or_else(|| call.uri.path(), |path| path.as_str())
            ),
            auth.token.as_str(),
            body.to_vec(),
            if_match,
        )
        .await
        .map_err(|error| {
            tracing::warn!(error = %error, "the listing API gave no answer");
            problem(
                "listing-api-unreachable",
                "매물 서비스가 답하지 않았어요",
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
