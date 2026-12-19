//! 플랫폼 회원 서비스 — 회원의 찜과 알림은 거기 있어요.
//!
//! 회원 본인의 일은 회원의 로그인 토큰을 그대로 넘겨 부르고, 다른 회원에게 보내는 알림은 공짱의
//! 워크로드 토큰으로 보내요. 알림에는 종류와 id 만 실어요 (이름·연락처 없음).

use std::sync::Arc;

use axum::http::StatusCode;
use foundation_platform_client::{MemberApiClient, MemberApiError, NewMemberNotification};
use product_identity_infrastructure::middleware::AuthenticatedUser;
use shared_kernel::id::{Id, ListingMarker};
use shared_kernel::member::MemberId;

use crate::http::problem::{problem, ProblemResponse};

/// 회원 서비스 클라이언트. 회원 서비스 주소 없이 띄운 개발 서버에서만 없어요.
pub type Members = Option<Arc<MemberApiClient>>;

/// 회원 서비스가 없으면 503.
pub fn client(members: &Members) -> Result<&MemberApiClient, ProblemResponse> {
    members.as_deref().ok_or_else(|| {
        problem(
            "member-api-unavailable",
            "회원 서비스가 연결되지 않았어요",
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        )
    })
}

/// 회원 서비스의 거절을 그대로, 닿지 못하면 502 로 옮겨요.
pub fn refused(error: &MemberApiError) -> ProblemResponse {
    match error {
        MemberApiError::Unauthorized => problem(
            "unauthorized",
            "로그인이 필요해요",
            StatusCode::UNAUTHORIZED,
            None,
        ),
        MemberApiError::Status(status) if status.is_client_error() => problem(
            "member-api-refused",
            "회원 서비스가 요청을 받지 않았어요",
            *status,
            None,
        ),
        MemberApiError::Status(_) | MemberApiError::Decode(_) | MemberApiError::Circuit(_) => {
            tracing::error!(error = %error, "member API call failed");
            problem(
                "member-api-unavailable",
                "회원 서비스에 닿지 못했어요",
                StatusCode::BAD_GATEWAY,
                None,
            )
        }
    }
}

/// 중개사는 회원 서비스에서 중개사무소에 속한 회원이에요(토큰 역할이 아니에요). 소속이 없으면 403.
pub async fn require_brokerage(
    members: &Members,
    auth: &AuthenticatedUser,
) -> Result<(), ProblemResponse> {
    let brokerages = client(members)?
        .brokerages(auth.token.as_str())
        .await
        .map_err(|error| refused(&error))?;
    if brokerages.is_empty() {
        return Err(problem(
            "forbidden",
            "중개사무소 소속이 필요해요",
            StatusCode::FORBIDDEN,
            None,
        ));
    }
    Ok(())
}

/// 매물 주인에게 `kind` 알림을 보내요. 알림은 덤이라 실패해도 요청은 성공해요.
pub async fn tell_listing_owner(
    members: &Members,
    owner: MemberId,
    kind: &str,
    listing_id: &Id<ListingMarker>,
    actor: Option<MemberId>,
) {
    let Some(client) = members.as_deref() else {
        return;
    };
    let notification = NewMemberNotification {
        kind,
        target_kind: "listing",
        target_id: listing_id.as_str(),
        actor_member_id: actor.map(|actor| actor.to_string()),
    };
    if let Err(error) = client.notify(&owner.to_string(), &notification).await {
        tracing::warn!(error = %error, kind, "member notification failed — proceeding");
    }
}
