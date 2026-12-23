//! Staff suspend a member, or lift it (이용약관 제12조), holding an `x-member.suspension_staff` role.
//!
//! The store decides: `member.acting_member` leaves a suspended member out, so their next request finds no member,
//! here and in every service that asks who the caller is. The sign-in directory follows: it refuses the suspended
//! user's new sign-ins and renewals. Each decision is a version naming the staff member and the reason; the audit event
//! names the version, never the reason.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::staff::{evidence, failed, is_member, staff_holding};
use crate::{answer, audit, body, uuid_parameter, AppState};

/// The body of a decision (`StaffMemberSuspension`). No `Debug`: the reason may name a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffMemberSuspension {
    /// Suspend, or lift it.
    pub suspended: bool,
    /// Why.
    pub reason: String,
}

/// Records that `staff` suspends `member_id` or lifts it; one already so keeps its version. Their sign-in's subject, or
/// `None` when they are no member now.
///
/// # Errors
/// The store cannot be read or written.
pub async fn decide(
    pool: &PgPool,
    staff: &str,
    member_id: Uuid,
    suspended: bool,
    reason: &str,
) -> sqlx::Result<Option<String>> {
    let mut tx = pool.begin().await?;
    if !is_member(&mut tx, member_id).await? {
        return Ok(None);
    }
    let subject: String =
        sqlx::query_scalar("SELECT zitadel_sub FROM member.member WHERE member_id = $1")
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
    // Two decisions at once: the second's version is taken already, and it fails.
    let version: Option<i32> = sqlx::query_scalar(
        "INSERT INTO member.member_suspension (member_id, version, suspended, staff_subject, reason) \
         SELECT $1, coalesce(max(version), 0) + 1, $2, $3, $4 FROM member.member_suspension WHERE member_id = $1 \
         HAVING coalesce((array_agg(suspended ORDER BY version DESC))[1], false) <> $2 RETURNING version",
    )
    .bind(member_id)
    .bind(suspended)
    .bind(staff)
    .bind(reason)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(version) = version {
        audit(
            &mut tx,
            if suspended {
                "member.staff_suspend"
            } else {
                "member.staff_restore"
            },
            &format!("staff:{staff}"),
            &member_id.to_string(),
            &json!({ "version": version, "reason": true }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Some(subject))
}

/// `POST /v1/staff/members/{member_id}/suspension`: suspends the member, or lifts it. Sent again after a `503`, it
/// finishes what the sign-in directory missed.
pub async fn suspend(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<Uuid>,
    Json(decision): Json<StaffMemberSuspension>,
) -> Response {
    let staff = match staff_holding(&state, &headers, |staff| &staff.suspension_roles).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    let Some(reason) = evidence(&decision.reason) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let Some(logins) = state.logins.as_deref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let subject = match decide(&state.pool, &staff, member_id, decision.suspended, reason).await {
        Ok(Some(subject)) => subject,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return failed("member suspension", &error.into()),
    };
    if let Err(error) = logins.set_active(&subject, !decision.suspended).await {
        tracing::error!(
            error = format!("{error:#}"),
            "the sign-in directory did not follow a member's suspension"
        );
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    Json(json!({ "member_id": member_id, "suspended": decision.suspended })).into_response()
}

/// The `OpenAPI` path of the staff's suspensions.
#[must_use]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let Value::Object(paths) = json!({
        "/v1/staff/members/{member_id}/suspension": {
            "post": {
                "operationId": "staffSuspendMember",
                "summary": "직원이 회원을 정지하거나 정지를 푼다. 다음 요청부터 그 회원은 회원·매물 서비스에서 회원이 아니고, 새 로그인과 로그인 갱신도 거절된다. 까닭은 판에 남고 감사 기록에는 판 번호만 싣는다. 이미 그 상태면 판을 더하지 않는다.",
                "security": [{ "staffToken": [] }],
                "parameters": [uuid_parameter("member_id")],
                "requestBody": body("StaffMemberSuspension"),
                "responses": {
                    "200": answer("지금 상태.", "MemberSuspension"),
                    "401": { "description": "직원 토큰이 없거나 검증되지 않았다." },
                    "403": { "description": "직원 토큰에 회원 정지 역할(x-member.suspension_staff)이 없다." },
                    "404": { "description": "그런 회원이 없거나 탈퇴했다." },
                    "422": { "description": "까닭이 비었거나 2000자를 넘는다." },
                    "503": { "description": "직원 토큰 검증이나 로그인 디렉터리(Zitadel)가 설정되지 않았거나 답하지 않았다. 디렉터리가 답하지 않았으면 회원 쪽은 이미 바뀌었다: 같은 요청을 다시 보내면 로그인 쪽도 끝난다." }
                }
            }
        }
    }) else {
        return serde_json::Map::new();
    };
    paths
}
