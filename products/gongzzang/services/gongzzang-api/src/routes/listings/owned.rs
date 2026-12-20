//! A gongzzang listing the signed-in member owns: what the photo routes still act on until photos move to the
//! platform listing service.

use std::str::FromStr;

use axum::http::StatusCode;
use listing_domain::entity::Listing;
use product_identity_infrastructure::middleware::AuthenticatedUser;
use shared_kernel::id::{Id, ListingMarker as ListingIdMarker};

use crate::http::problem::{from_listing_repo_error, problem, ProblemResponse};

use super::state::ListingsState;

/// 공통 — listing id parse + find + ownership check.
pub(super) async fn load_listing_for_actor(
    state: &ListingsState,
    auth: &AuthenticatedUser,
    id: &str,
) -> Result<Listing, ProblemResponse> {
    let listing_id = Id::<ListingIdMarker>::from_str(id).map_err(|e| {
        problem(
            "validation",
            "listing id 가 유효하지 않아요",
            StatusCode::BAD_REQUEST,
            Some(e.to_string()),
        )
    })?;
    let listing = state
        .listing_repo
        .find(&listing_id)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "listing find failed");
            from_listing_repo_error(&e)
        })?
        .ok_or_else(|| {
            problem(
                "not-found",
                "매물을 찾을 수 없어요",
                StatusCode::NOT_FOUND,
                None,
            )
        })?;
    if listing.owner_id != auth.member_id {
        return Err(problem(
            "forbidden",
            "본인 매물만 조작할 수 있어요",
            StatusCode::FORBIDDEN,
            None,
        ));
    }
    Ok(listing)
}
