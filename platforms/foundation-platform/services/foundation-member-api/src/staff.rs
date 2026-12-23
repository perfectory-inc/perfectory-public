//! Staff put a member in an office, or take them out, by documents they checked.
//!
//! For when the identity verification cannot be had or the roster lists the office late (`x-member.office_staff`). The
//! same membership versions as a claim's, `verified_by` staff, naming the staff member and the memo; one audit event
//! each naming the version and that it holds a memo, never the memo (the version is kept by its retention class).

use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use foundation_shared_kernel::staff_address;
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Path, Staff};
use sqlx::PgPool;
use uuid::Uuid;

use crate::vault::{phone_digits, Vault};
use crate::{audit, contract, refusal::Reason, Answer, AppState, Queries};

/// The body of a lookup (`StaffMemberLookup`). No `Debug`: it holds a phone number.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffMemberLookup {
    /// The phone number on the documents.
    pub phone: String,
}

/// The body of a placement (`StaffBrokeragePlacement`). No `Debug`: the memo may name a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffBrokeragePlacement {
    /// The office's 시군구 code.
    pub sigungu_code: String,
    /// The office's 등록번호.
    pub registration_no: String,
    /// The member's role in the office.
    pub role: String,
    /// The memo of the documents checked.
    pub evidence: String,
}

/// The body of a removal (`StaffBrokerageRemoval`). No `Debug`: the memo may name a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffBrokerageRemoval {
    /// The memo of why, and what was checked.
    pub evidence: String,
}

/// The body of a session's note (`StaffSession`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffSession {
    /// What the staff member did.
    pub event: SessionEvent,
}

/// What a staff member did with their console session.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionEvent {
    /// Signed in.
    SignIn,
    /// Signed out.
    SignOut,
    /// Left the session unused until it ended.
    SignOutIdle,
}

const ROLES: [&str; 3] = ["representative", "broker", "assistant"];

/// The memo, trimmed, when the contract takes it (1 to 2000 characters).
pub(crate) fn evidence(memo: &str) -> Option<&str> {
    let memo = memo.trim();
    (1..=2000).contains(&memo.chars().count()).then_some(memo)
}

/// Whether a placement is one the contract takes.
fn valid(placement: &StaffBrokeragePlacement) -> bool {
    let sigungu = placement.sigungu_code.trim();
    let registration = placement.registration_no.trim();
    sigungu.len() == 5
        && sigungu.bytes().all(|byte| byte.is_ascii_digit())
        && (1..=64).contains(&registration.chars().count())
        && ROLES.contains(&placement.role.as_str())
        && evidence(&placement.evidence).is_some()
}

/// A membership as staff see it (`StaffBrokerageMembership`), of the current version `s` and its office `b`.
const STAFF_MEMBERSHIP: &str = "jsonb_build_object('brokerage_id', s.brokerage_id, 'member_id', s.member_id, \
     'sigungu_code', b.sigungu_code, 'registration_no', b.registration_no, 'role', s.role, 'active', s.active, \
     'verified_by', s.verified_by, 'since', s.recorded_at)";

/// Whether `member_id` is a member now (not left), the canary aside.
pub(crate) async fn is_member(tx: &mut sqlx::PgConnection, member_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.member_current \
         WHERE member_id = $1 AND left_at IS NULL AND member_id <> member.canary_id())",
    )
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await
}

impl Queries {
    /// The members whose contact holds `phone` now, found by its keyed hash; the read is audited as `staff`'s.
    ///
    /// # Errors
    /// The vault cannot hash the number, or the store cannot be read or written.
    pub async fn staff_lookup(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        staff: &str,
        phone: &str,
    ) -> anyhow::Result<Vec<Value>> {
        let lookup = vault.lookup(phone).await?;
        let mut tx = pool.begin().await?;
        let members: Vec<Uuid> = sqlx::query_scalar(
            "SELECT v.member_id FROM member.member_current v \
             JOIN member.contact_current c ON c.contact_id = v.contact_id \
             WHERE v.left_at IS NULL AND v.member_id <> member.canary_id() AND c.phone_lookup = $1 \
             ORDER BY v.member_id",
        )
        .bind(&lookup)
        .fetch_all(&mut *tx)
        .await?;
        audit(
            &mut tx,
            "staff.member_lookup",
            &format!("staff:{staff}"),
            "phone",
            &json!({ "member_ids": members }),
        )
        .await?;
        tx.commit().await?;
        Ok(members
            .into_iter()
            .map(|member_id| json!({ "member_id": member_id }))
            .collect())
    }

    /// `member_id`'s offices, held or asked for, or `None` when they are no member now.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn staff_brokerages(
        &self,
        pool: &PgPool,
        member_id: Uuid,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        let mut tx = pool.begin().await?;
        if !is_member(&mut tx, member_id).await? {
            return Ok(None);
        }
        let statement = format!(
            "SELECT {STAFF_MEMBERSHIP} FROM member.brokerage_membership_current s \
             JOIN member.brokerage b ON b.brokerage_id = s.brokerage_id \
             WHERE s.member_id = $1 AND s.active ORDER BY b.sigungu_code, b.registration_no"
        );
        Ok(Some(
            sqlx::query_scalar(&statement)
                .bind(member_id)
                .fetch_all(&mut *tx)
                .await?,
        ))
    }

    /// `staff` puts `member_id` in the office `placement` names, made on its first member, with the memo; a place the
    /// member already holds in that role adds no version. `None` when they are no member now.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn staff_place(
        &self,
        pool: &PgPool,
        staff: &str,
        member_id: Uuid,
        placement: &StaffBrokeragePlacement,
    ) -> anyhow::Result<Option<Value>> {
        let memo = evidence(&placement.evidence)
            .ok_or_else(|| anyhow::anyhow!("a placement without its memo"))?;
        let (sigungu_code, registration_no) = (
            placement.sigungu_code.trim(),
            placement.registration_no.trim(),
        );
        let mut tx = pool.begin().await?;
        if !is_member(&mut tx, member_id).await? {
            return Ok(None);
        }
        sqlx::query(
            "INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, $2, $3) \
             ON CONFLICT (sigungu_code, registration_no) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(sigungu_code)
        .bind(registration_no)
        .execute(&mut *tx)
        .await?;
        let brokerage_id: Uuid = sqlx::query_scalar(
            "SELECT brokerage_id FROM member.brokerage WHERE sigungu_code = $1 AND registration_no = $2",
        )
        .bind(sigungu_code)
        .bind(registration_no)
        .fetch_one(&mut *tx)
        .await?;
        let now: Option<(i32, String, bool)> = sqlx::query_as(
            "SELECT version, role, active FROM member.brokerage_membership_current \
             WHERE brokerage_id = $1 AND member_id = $2",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .fetch_optional(&mut *tx)
        .await?;
        let holds = now
            .as_ref()
            .is_some_and(|(_, role, active)| *active && *role == placement.role);
        if !holds {
            let version = now.as_ref().map_or(1, |row| row.0 + 1);
            sqlx::query(
                "INSERT INTO member.brokerage_membership_version \
                 (brokerage_id, member_id, version, role, active, pending, verified_by, staff_subject, staff_evidence) \
                 VALUES ($1, $2, $3, $4, true, false, 'staff', $5, $6)",
            )
            .bind(brokerage_id)
            .bind(member_id)
            .bind(version)
            .bind(&placement.role)
            .bind(staff)
            .bind(memo)
            .execute(&mut *tx)
            .await?;
            audit(
                &mut tx,
                "brokerage.staff_place",
                &format!("staff:{staff}"),
                &member_id.to_string(),
                // The memo stays on the version; the event names that version and that it has one.
                &json!({ "brokerage_id": brokerage_id, "role": placement.role, "version": version, "evidence": true }),
            )
            .await?;
        }
        let statement = format!(
            "SELECT {STAFF_MEMBERSHIP} FROM member.brokerage_membership_current s \
             JOIN member.brokerage b ON b.brokerage_id = s.brokerage_id \
             WHERE s.brokerage_id = $1 AND s.member_id = $2"
        );
        let membership = sqlx::query_scalar(&statement)
            .bind(brokerage_id)
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(membership))
    }

    /// `staff` takes `member_id` out of `brokerage_id` (a request waiting there is refused), with the memo. `false`
    /// when they hold no place there and ask for none.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn staff_remove(
        &self,
        pool: &PgPool,
        staff: &str,
        member_id: Uuid,
        brokerage_id: Uuid,
        memo: &str,
    ) -> anyhow::Result<bool> {
        let memo = evidence(memo).ok_or_else(|| anyhow::anyhow!("a removal without its memo"))?;
        let mut tx = pool.begin().await?;
        let now: Option<(i32, String)> = sqlx::query_as(
            "SELECT version, role FROM member.brokerage_membership_current \
             WHERE brokerage_id = $1 AND member_id = $2 AND active",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((version, role)) = now else {
            return Ok(false);
        };
        sqlx::query(
            "INSERT INTO member.brokerage_membership_version \
             (brokerage_id, member_id, version, role, active, pending, verified_by, staff_subject, staff_evidence) \
             VALUES ($1, $2, $3, $4, false, false, 'staff', $5, $6)",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .bind(version + 1)
        .bind(&role)
        .bind(staff)
        .bind(memo)
        .execute(&mut *tx)
        .await?;
        audit(
            &mut tx,
            "brokerage.staff_remove",
            &format!("staff:{staff}"),
            &member_id.to_string(),
            &json!({ "brokerage_id": brokerage_id, "role": role, "version": version + 1, "evidence": true }),
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }
}

/// Keeps the address the staff console sent for the request's staff events.
pub async fn from_address(request: Request, next: Next) -> Response {
    let sent = request.headers().get(staff_address::HEADER).cloned();
    let sent = sent.as_ref().and_then(|value| value.to_str().ok());
    staff_address::within(sent, next.run(request)).await
}

/// Audits `staff`'s look at `object_id` (what they saw in `after`): a look that cannot be recorded is not answered.
///
/// # Errors
/// The audit event cannot be written.
pub async fn looked(
    pool: &PgPool,
    staff: &str,
    action: &str,
    object_id: &str,
    after: &Value,
) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let staff = format!("staff:{staff}");
    audit(&mut tx, action, &staff, object_id, after).await?;
    tx.commit().await?;
    Ok(())
}

/// 직원 콘솔이 직원의 로그인과 로그아웃을 감사 기록에 남긴다. 접속한 주소는 콘솔이 머리글로 보낸다.
#[utoipa::path(
    post,
    path = "/v1/staff/sessions",
    operation_id = "staffSession",
    request_body = contract::StaffSession,
    responses(
        (status = 204, description = "남겼다."),
        (status = 422, description = "event 가 아는 값이 아니다."),
    )
)]
pub(crate) async fn session(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Json(session): Json<StaffSession>,
) -> Answer<StatusCode> {
    let action = match session.event {
        SessionEvent::SignIn => "staff.sign_in",
        SessionEvent::SignOut => "staff.sign_out",
        SessionEvent::SignOutIdle => "staff.sign_out_idle",
    };
    let staff = &caller.staff_id;
    looked(&state.pool, staff, action, staff, &json!({})).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 직원이 서류의 휴대폰 번호로 회원을 찾는다. 번호는 키 해시로만 비교하고, 찾은 것은 감사한다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/lookup",
    operation_id = "staffMemberLookup",
    request_body = contract::StaffMemberLookup,
    responses(
        (status = 200, description = "그 번호를 지금 연락처로 가진 회원들.", body = [contract::MemberRef]),
        (status = 422, description = "번호에 숫자가 없다."),
    )
)]
pub(crate) async fn lookup(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Json(body): Json<StaffMemberLookup>,
) -> Answer<Json<Vec<Value>>> {
    if phone_digits(&body.phone).is_empty() {
        return Err(Reason::PhoneInvalid.into());
    }
    let vault = state.vault.as_ref();
    Ok(Json(
        state
            .queries
            .staff_lookup(&state.pool, vault, &caller.staff_id, &body.phone)
            .await?,
    ))
}

/// 회원 하나의 지금 사무소 소속.
#[utoipa::path(
    get,
    path = "/v1/staff/members/{member_id}/brokerages",
    operation_id = "staffMemberBrokerages",
    responses(
        (status = 200, description = "소속들.", body = [contract::StaffBrokerageMembership]),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
    )
)]
pub(crate) async fn brokerages(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<Uuid>,
) -> Answer<Json<Vec<Value>>> {
    let held = state
        .queries
        .staff_brokerages(&state.pool, member_id)
        .await?
        .ok_or(Reason::NoSuchMember)?;
    let seen = json!({ "seen": "brokerages" });
    let member = member_id.to_string();
    let staff = &caller.staff_id;
    looked(&state.pool, staff, "staff.member_read", &member, &seen).await?;
    Ok(Json(held))
}

/// 직원이 서류를 확인하고 회원을 사무소에 넣는다(대표 승인 없이 바로 소속, 사무소가 없으면 만든다). 근거 메모는 소속 판에 남고, 감사 기록 하나를 쓴다. 이미 그 역할로 속해 있으면 그대로 답한다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/brokerages",
    operation_id = "staffPlaceInBrokerage",
    request_body = contract::StaffBrokeragePlacement,
    responses(
        (status = 200, description = "그 회원의 그 사무소 소속.", body = contract::StaffBrokerageMembership),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
        (status = 422, description = "시군구 코드·등록번호·역할·근거 중 받지 않는 것이 있다."),
    )
)]
pub(crate) async fn place(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<Uuid>,
    Json(placement): Json<StaffBrokeragePlacement>,
) -> Answer {
    if evidence(&placement.evidence).is_none() {
        return Err(Reason::EvidenceInvalid.into());
    }
    if !valid(&placement) {
        return Err(Reason::PlacementInvalid.into());
    }
    let membership = state
        .queries
        .staff_place(&state.pool, &caller.staff_id, member_id, &placement)
        .await?;
    Ok(Json(membership.ok_or(Reason::NoSuchMember)?))
}

/// 직원이 서류를 확인하고 회원을 사무소에서 뺀다. 근거 메모는 소속 판에 남고, 감사 기록 하나를 쓴다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/brokerages/{brokerage_id}/remove",
    operation_id = "staffRemoveFromBrokerage",
    request_body = contract::StaffBrokerageRemoval,
    responses(
        (status = 204, description = "뺐다."),
        (status = 404, description = "그 회원은 이 사무소에 속해 있지도 신청하지도 않았다."),
        (status = 422, description = "근거가 비었거나 너무 길다."),
    )
)]
pub(crate) async fn remove(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path((member_id, brokerage_id)): Path<(Uuid, Uuid)>,
    Json(removal): Json<StaffBrokerageRemoval>,
) -> Answer<StatusCode> {
    let memo = evidence(&removal.evidence).ok_or(Reason::EvidenceInvalid)?;
    let removed = state
        .queries
        .staff_remove(&state.pool, &caller.staff_id, member_id, brokerage_id, memo)
        .await?;
    if removed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Reason::NoSuchMembership.into())
    }
}

#[cfg(test)]
mod tests {
    use super::{evidence, valid, StaffBrokeragePlacement};

    fn placement(sigungu: &str, role: &str, memo: &str) -> StaffBrokeragePlacement {
        StaffBrokeragePlacement {
            sigungu_code: sigungu.to_owned(),
            registration_no: "99999-2099-00001".to_owned(),
            role: role.to_owned(),
            evidence: memo.to_owned(),
        }
    }

    #[test]
    fn a_placement_needs_an_office_a_role_and_a_memo() {
        assert!(valid(&placement("99999", "broker", "등록증 사본 확인")));
        assert!(!valid(&placement("9999", "broker", "등록증 사본 확인")));
        assert!(!valid(&placement("9999x", "broker", "등록증 사본 확인")));
        assert!(!valid(&placement("99999", "owner", "등록증 사본 확인")));
        assert!(!valid(&placement("99999", "broker", "   ")));
        assert!(!valid(&placement("99999", "broker", &"가".repeat(2001))));
        assert_eq!(evidence("  메모  "), Some("메모"));
    }
}
