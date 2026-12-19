//! `/admin/listings/:id/{approve,reject}` 핸들러 (SP6-v).
//!
//! Admin / Operator 전용 매물 승인/반려. 도메인 transition 후 매물 주인에게 회원 서비스로
//! `listing_approved` / `listing_rejected` 알림을 보내요 (덤 — 실패해도 승인/반려는 그대로).

use std::str::FromStr;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use chrono::Utc;
use listing_domain::repository::ListingRepository;
use product_identity_infrastructure::middleware::AuthenticatedUser;
use product_identity_infrastructure::role_guard::require_one_of_roles;
use serde::{Deserialize, Serialize};
use shared_kernel::id::{Id, ListingMarker as ListingIdMarker};
use shared_kernel::member::UserRole;

use super::members::{tell_listing_owner, Members};
use crate::http::if_match::{parse_if_match_header, require_seen_version};
use crate::http::mutation_ctx::http_user_action;
use crate::http::problem::{from_listing_error, from_listing_repo_error, problem, ProblemResponse};

/// admin listings 핸들러 공유 상태.
#[derive(Clone)]
pub struct AdminListingsState {
    /// `Listing` 저장소.
    pub listing_repo: Arc<dyn ListingRepository>,
    /// 회원 서비스 — 매물 주인에게 승인/반려를 알려요.
    pub members: Members,
}

/// 상태 전이 응답 (이미 listings.rs 의 `TransitionResponse` 와 shape 동일하지만
/// route 분리 + admin scope 명확화 위해 별도 정의).
#[derive(Debug, Serialize)]
pub struct AdminTransitionResponse {
    /// 매물 ID.
    pub id: String,
    /// 전이 후 version.
    pub version: i64,
    /// 전이 후 status (`snake_case`).
    pub status: String,
}

/// `POST /admin/listings/:id/approve` — 매물 승인 (Admin / Operator 전용).
///
/// 1. RBAC: Admin 또는 Operator
/// 2. listing find, `if-match` 가 관리자가 검토한 version 과 같아야 해요 — 검토 대기 중 고친 매물은
///    본 적 없는 내용으로 승인되지 않아요 (NV-12) — + `Listing::approve(now)` (도메인 가드: `PendingReview` only)
/// 3. `listing_repo.save` (audit + outbox 같은 tx)
/// 4. 회원 서비스로 `listing_approved` 알림 (덤)
#[tracing::instrument(skip(state, auth, headers), fields(actor = %auth.member_id, listing_id = %id))]
pub async fn approve_listing(
    State(state): State<AdminListingsState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<AdminTransitionResponse>, ProblemResponse> {
    require_one_of_roles(&auth, &[UserRole::Admin, UserRole::Operator]).map_err(|_| {
        problem(
            "forbidden",
            "admin 또는 operator 권한이 필요해요",
            StatusCode::FORBIDDEN,
            None,
        )
    })?;

    let listing_id = parse_listing_id(&id)?;
    let mut listing = load_listing(&state, &listing_id).await?;
    require_seen_version(parse_if_match_header(&headers)?, listing.version)?;

    let now = Utc::now();
    listing.approve(now).map_err(|e| from_listing_error(&e))?;

    state
        .listing_repo
        .save(&listing, http_user_action(&auth, "approve_listing"))
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "listing save (approve) failed");
            from_listing_repo_error(&e)
        })?;

    // 알림은 덤 — 실패해도 승인은 그대로예요.
    tell_listing_owner(
        &state.members,
        listing.owner_id,
        "listing_approved",
        &listing.id,
        None,
    )
    .await;

    Ok(Json(AdminTransitionResponse {
        id: listing.id.as_str().to_owned(),
        version: listing.version,
        status: listing.status.as_str().to_owned(),
    }))
}

/// `POST /admin/listings/:id/reject` 요청 본문.
#[derive(Debug, Deserialize)]
pub struct RejectListingRequest {
    /// 반려 사유 (1-500자, broker 가 다음 단계에서 보게 됨).
    pub reason: String,
}

/// `POST /admin/listings/:id/reject` — 매물 반려 (Admin / Operator 전용).
///
/// reason 은 감사 기록에 남아요 (알림에는 종류와 id 만). `if-match` 는 검토한 version
/// (승인과 같은 까닭, NV-12).
#[tracing::instrument(skip(state, auth, headers, body), fields(actor = %auth.member_id, listing_id = %id))]
pub async fn reject_listing(
    State(state): State<AdminListingsState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<RejectListingRequest>,
) -> Result<Json<AdminTransitionResponse>, ProblemResponse> {
    require_one_of_roles(&auth, &[UserRole::Admin, UserRole::Operator]).map_err(|_| {
        problem(
            "forbidden",
            "admin 또는 operator 권한이 필요해요",
            StatusCode::FORBIDDEN,
            None,
        )
    })?;

    let reason = body.reason.trim();
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err(problem(
            "validation",
            "reason 은 1-500자여야 해요",
            StatusCode::BAD_REQUEST,
            Some(format!("got {} chars", reason.chars().count())),
        ));
    }

    let listing_id = parse_listing_id(&id)?;
    let mut listing = load_listing(&state, &listing_id).await?;
    require_seen_version(parse_if_match_header(&headers)?, listing.version)?;

    let now = Utc::now();
    listing.reject(now).map_err(|e| from_listing_error(&e))?;

    state
        .listing_repo
        .save(
            &listing,
            // 알림에는 id 만 실어요 — 사유는 감사 기록에 남아요.
            http_user_action(&auth, "reject_listing")
                .with_metadata(serde_json::json!({ "reason": reason })),
        )
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "listing save (reject) failed");
            from_listing_repo_error(&e)
        })?;

    tell_listing_owner(
        &state.members,
        listing.owner_id,
        "listing_rejected",
        &listing.id,
        None,
    )
    .await;

    Ok(Json(AdminTransitionResponse {
        id: listing.id.as_str().to_owned(),
        version: listing.version,
        status: listing.status.as_str().to_owned(),
    }))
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

async fn load_listing(
    state: &AdminListingsState,
    listing_id: &Id<ListingIdMarker>,
) -> Result<listing_domain::entity::Listing, ProblemResponse> {
    state
        .listing_repo
        .find(listing_id)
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
        })
}
