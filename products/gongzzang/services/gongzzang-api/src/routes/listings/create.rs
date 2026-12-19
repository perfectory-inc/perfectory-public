//! `POST /listings` — a new draft on the platform listing service, as the signed-in member: the body is the listing
//! contract's fields and the platform's answer comes back as it is. Who may list, and what a listing holds, is the
//! platform's to say.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use product_identity_infrastructure::middleware::AuthenticatedUser;

use crate::http::problem::{problem, ProblemResponse};

use super::state::ListingsState;

/// `POST /listings` — 플랫폼 매물 서비스에 새 초안 (회원 토큰 그대로).
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn create_listing(
    State(state): State<ListingsState>,
    Extension(auth): Extension<AuthenticatedUser>,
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
    let answer = listings
        .create(auth.token.as_str(), body.to_vec())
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
