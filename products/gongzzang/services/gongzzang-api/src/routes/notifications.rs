//! `/me/notifications` — 회원의 알림은 회원 서비스에 있어요. 공짱은 웹이 쓰던 모양으로 옮겨 줘요.
//!
//! - `GET /me/notifications?unread_only=&limit=` — 최근 365일
//! - `GET /me/notifications/unread-count` — 배지
//! - `PATCH /me/notifications/:id/read` — 하나 읽음 (멱등)
//! - `POST /me/notifications/mark-all-read?kind=` — 종류째 읽음

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use foundation_platform_client::MemberNotification;
use product_identity_infrastructure::middleware::AuthenticatedUser;
use serde::{Deserialize, Serialize};

use super::members::{client, refused, Members};
use crate::http::problem::{problem, ProblemResponse};

/// 회원 서비스가 아는 알림 종류.
const KINDS: [&str; 29] = [
    "listing_approved",
    "listing_rejected",
    "listing_report_decided",
    "listing_taken_down",
    "listing_warned",
    "posting_restricted",
    "business_taken_over",
    "business_number_merged",
    "business_claim_approved",
    "business_claim_refused",
    "deal_request_received",
    "deal_request_new",
    "deal_listing_sent",
    "deal_answered",
    "deal_must_agree_again",
    "deal_seller_refused",
    "listing_entrusted",
    "listing_given_back",
    "deal_seller_withdrew",
    "deal_lead_new",
    "deal_proposed",
    "deal_proposal_sent",
    "listing_asked",
    "listing_lapsed",
    "listing_removed",
    "listing_restored",
    "posting_restriction_lifted",
    "deal_still_looking",
    "conversation_message",
];

/// 핸들러 공유 상태.
#[derive(Clone)]
pub struct NotificationsState {
    /// 회원 서비스.
    pub members: Members,
}

/// `GET /me/notifications` 질의.
#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// 안 읽은 것만.
    #[serde(default)]
    pub unread_only: bool,
    /// 최대 개수 (기본 50, 1~200).
    pub limit: Option<u32>,
}

/// 알림 하나. `payload` 에는 무엇에 관한 알림인지의 종류와 id, 무엇이 정해졌는지(`detail`)만 있어요.
#[derive(Debug, Serialize)]
pub struct NotificationResponse {
    pub id: String,
    pub kind: String,
    pub payload: serde_json::Value,
    pub read_at: Option<String>,
    pub created_at: String,
}

impl From<MemberNotification> for NotificationResponse {
    fn from(n: MemberNotification) -> Self {
        let mut payload = serde_json::json!({
            "target_kind": n.target_kind,
            "target_id": n.target_id,
            "detail": n.detail,
        });
        if n.target_kind == "listing" {
            payload["listing_id"] = serde_json::Value::String(n.target_id);
        }
        Self {
            id: n.notification_id,
            kind: n.kind,
            payload,
            read_at: n.read_at,
            created_at: n.created_at,
        }
    }
}

/// `GET /me/notifications` 응답.
#[derive(Debug, Serialize)]
pub struct ListResponse {
    pub notifications: Vec<NotificationResponse>,
}

/// `GET /me/notifications`.
#[tracing::instrument(skip(state, auth, q), fields(actor = %auth.member_id))]
pub async fn list_notifications(
    State(state): State<NotificationsState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Query(q): Query<ListQuery>,
) -> Result<Json<ListResponse>, ProblemResponse> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let notifications = client(&state.members)?
        .notifications(auth.token.as_str(), q.unread_only, limit)
        .await
        .map_err(|error| refused(&error))?;
    Ok(Json(ListResponse {
        notifications: notifications.into_iter().map(Into::into).collect(),
    }))
}

/// `GET /me/notifications/unread-count` 응답 (회원 서비스가 1000 에서 멈춰 세요).
#[derive(Debug, Serialize)]
pub struct UnreadCountResponse {
    pub count: i64,
}

/// `GET /me/notifications/unread-count`.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn unread_count(
    State(state): State<NotificationsState>,
    Extension(auth): Extension<AuthenticatedUser>,
) -> Result<Json<UnreadCountResponse>, ProblemResponse> {
    let count = client(&state.members)?
        .unread(auth.token.as_str())
        .await
        .map_err(|error| refused(&error))?;
    Ok(Json(UnreadCountResponse { count }))
}

/// `PATCH /me/notifications/:id/read` — 남의 알림이나 이미 읽은 알림도 같은 성공이에요.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id, notification_id = %id))]
pub async fn mark_read(
    State(state): State<NotificationsState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(id): Path<String>,
) -> Result<StatusCode, ProblemResponse> {
    if uuid::Uuid::parse_str(&id).is_err() {
        return Err(problem(
            "validation",
            "notification id 가 유효하지 않아요",
            StatusCode::BAD_REQUEST,
            None,
        ));
    }
    client(&state.members)?
        .read(auth.token.as_str(), &id)
        .await
        .map_err(|error| refused(&error))?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /me/notifications/mark-all-read` 질의.
#[derive(Debug, Deserialize)]
pub struct MarkAllQuery {
    pub kind: String,
}

/// `POST /me/notifications/mark-all-read` 응답.
#[derive(Debug, Serialize)]
pub struct MarkAllResponse {
    pub marked_count: i64,
}

/// `POST /me/notifications/mark-all-read?kind=` — 회원 서비스가 모르는 종류는 읽을 것이 없어요.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id, kind = %q.kind))]
pub async fn mark_all_read(
    State(state): State<NotificationsState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Query(q): Query<MarkAllQuery>,
) -> Result<Json<MarkAllResponse>, ProblemResponse> {
    let members = client(&state.members)?;
    let marked_count = if KINDS.contains(&q.kind.as_str()) {
        members
            .read_all(auth.token.as_str(), Some(&q.kind))
            .await
            .map_err(|error| refused(&error))?
    } else {
        0
    };
    Ok(Json(MarkAllResponse { marked_count }))
}
