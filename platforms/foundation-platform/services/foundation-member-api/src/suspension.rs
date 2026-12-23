//! Staff suspend a member, or lift it (이용약관 제12조), holding an `x-member.suspension_staff` role.
//!
//! The store decides: `member.acting_member` leaves a suspended member out, so their next request finds no member,
//! here and in every service that asks who the caller is. The sign-in directory follows: it refuses the suspended
//! user's new sign-ins and renewals. Each decision is a version naming the staff member and the reason; the audit event
//! names the version, never the reason.

use axum::extract::State;
use serde::Deserialize;
use serde_json::json;
use service_shell::{Caller, Json, Path, Problem, Staff};
use sqlx::PgPool;
use uuid::Uuid;

use crate::staff::{evidence, is_member};
use crate::{audit, contract, refusal::Reason, Answer, AppState};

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

/// 직원이 회원을 정지하거나 정지를 푼다. 다음 요청부터 그 회원은 회원·매물 서비스에서 회원이 아니고, 새 로그인과 로그인 갱신도 거절된다. 까닭은 판에 남고 감사 기록에는 판 번호만 싣는다. 이미 그 상태면 판을 더하지 않는다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/suspension",
    operation_id = "staffSuspendMember",
    request_body = contract::StaffMemberSuspension,
    responses(
        (status = 200, description = "지금 상태.", body = contract::MemberSuspension),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
        (status = 422, description = "까닭이 비었거나 2000자를 넘는다."),
    )
)]
pub(crate) async fn suspend(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<Uuid>,
    Json(StaffMemberSuspension { suspended, reason }): Json<StaffMemberSuspension>,
) -> Answer {
    let reason = evidence(&reason).ok_or(Reason::EvidenceInvalid)?;
    let logins = state.directory()?;
    let subject = decide(&state.pool, &caller.staff_id, member_id, suspended, reason)
        .await?
        .ok_or(Reason::NoSuchMember)?;
    // The store has decided already: sent again, the request finishes what the directory missed.
    logins
        .set_active(&subject, !suspended)
        .await
        .map_err(|error| {
            Problem::unavailable(
                error.context("the sign-in directory did not follow a member's suspension"),
            )
        })?;
    Ok(Json(
        json!({ "member_id": member_id, "suspended": suspended }),
    ))
}
