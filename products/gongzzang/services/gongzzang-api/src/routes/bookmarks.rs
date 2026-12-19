//! `/listings/:id/bookmark` 와 `/me/bookmarks` — 매물 찜은 회원 서비스의 관심(`listing`)이에요.
//!
//! 멱등 — POST 는 이미 찜했으면 그대로, DELETE 는 없어도 성공. 재시도 안전.

use std::str::FromStr;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use listing_domain::repository::ListingRepository;
use product_identity_infrastructure::middleware::AuthenticatedUser;
use serde::Serialize;
use shared_kernel::id::{Id, ListingMarker as ListingIdMarker};

use super::members::{client, refused, tell_listing_owner, Members};
use crate::http::problem::{problem, ProblemResponse};

/// 회원 서비스의 관심 종류 중 매물.
const LISTING: &str = "listing";

/// 핸들러 공유 상태.
#[derive(Clone)]
pub struct BookmarksState {
    /// 회원 서비스 — 찜과 알림.
    pub members: Members,
    /// 새 찜을 매물 주인에게 알리려고 주인을 찾아요.
    pub listing_repo: Arc<dyn ListingRepository>,
}

/// `POST /listings/:id/bookmark` 응답.
#[derive(Debug, Serialize)]
pub struct ToggleBookmarkResponse {
    /// 매물 ID.
    pub listing_id: String,
    /// 찜한 시각 (RFC 3339).
    pub created_at: String,
}

/// `POST /listings/:id/bookmark` — 찜 (멱등).
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id, listing_id = %id))]
pub async fn toggle_bookmark(
    State(state): State<BookmarksState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<ToggleBookmarkResponse>), ProblemResponse> {
    let listing_id = parse_listing_id(&id)?;
    let (new, interest) = client(&state.members)?
        .take_interest(auth.token.as_str(), LISTING, listing_id.as_str())
        .await
        .map_err(|error| refused(&error))?;

    // 새 찜일 때만 알려요 — 같은 요청을 되풀이해 남의 알림함을 채우지 못하게 (회원 서비스도 한 번만 받아요).
    if new {
        match state.listing_repo.find(&listing_id).await {
            Ok(Some(listing)) if listing.owner_id != auth.member_id => {
                tell_listing_owner(
                    &state.members,
                    listing.owner_id,
                    "listing_bookmarked",
                    &listing_id,
                    Some(auth.member_id),
                )
                .await;
            }
            Ok(_) => {} // 본인 매물 또는 없는 매물
            Err(error) => {
                tracing::warn!(error = %error, "listing find for notification failed — proceeding");
            }
        }
    }

    Ok((
        StatusCode::CREATED,
        Json(ToggleBookmarkResponse {
            listing_id: interest.target_id,
            created_at: interest.since,
        }),
    ))
}

/// `DELETE /listings/:id/bookmark` — 찜 해제 (멱등).
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id, listing_id = %id))]
pub async fn delete_bookmark(
    State(state): State<BookmarksState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(id): Path<String>,
) -> Result<StatusCode, ProblemResponse> {
    let listing_id = parse_listing_id(&id)?;
    client(&state.members)?
        .drop_interest(auth.token.as_str(), LISTING, listing_id.as_str())
        .await
        .map_err(|error| refused(&error))?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /me/bookmarks` 응답.
#[derive(Debug, Serialize)]
pub struct MyBookmarksResponse {
    /// 찜한 매물.
    pub listings: Vec<BookmarkListingItem>,
}

/// 찜한 매물 하나.
#[derive(Debug, Serialize)]
pub struct BookmarkListingItem {
    /// 매물 ID.
    pub listing_id: String,
    /// 찜한 시각 (RFC 3339).
    pub created_at: String,
}

/// `GET /me/bookmarks` — 내가 찜한 매물.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn list_my_bookmarks(
    State(state): State<BookmarksState>,
    Extension(auth): Extension<AuthenticatedUser>,
) -> Result<Json<MyBookmarksResponse>, ProblemResponse> {
    let interests = client(&state.members)?
        .interests(auth.token.as_str(), Some(LISTING))
        .await
        .map_err(|error| refused(&error))?;
    let listings = interests
        .into_iter()
        .map(|interest| BookmarkListingItem {
            listing_id: interest.target_id,
            created_at: interest.since,
        })
        .collect();
    Ok(Json(MyBookmarksResponse { listings }))
}

fn parse_listing_id(id: &str) -> Result<Id<ListingIdMarker>, ProblemResponse> {
    Id::<ListingIdMarker>::from_str(id).map_err(|e| {
        problem(
            "validation",
            "listing id 가 유효하지 않아요",
            StatusCode::BAD_REQUEST,
            Some(e.to_string()),
        )
    })
}
