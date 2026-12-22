//! Staff put a member in an office, or take them out, by documents they checked.
//!
//! For when the identity verification cannot be had or the roster lists the office late (`x-member.office_staff`). The
//! same membership versions as a claim's, `verified_by` staff, naming the staff member and the memo; one audit event
//! each naming the version and that it holds a memo, never the memo (the version is kept by its retention class). A
//! staff token reaches these routes alone (the staff verifier, the staff project's audience), holding an
//! `x-member.office_staff` role.

use std::collections::BTreeSet;

use axum::{
    extract::{Path, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use foundation_shared_kernel::staff_address;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::inbox::list;
use crate::vault::{phone_digits, Vault};
use crate::{answer, audit, bearer, body, refused, uuid_parameter, AppState, Queries, Staff};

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

/// The staff member's subject, when their token holds an office role.
pub(crate) async fn staff_subject(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<String, StatusCode> {
    staff_holding(state, headers, |staff| &staff.office_roles).await
}

/// The staff member's subject, when the request's token is a staff token holding one of `roles`; otherwise the refusal:
/// `503` with no staff verifier configured, `401` for no token or one that does not verify, `403` without the role.
pub(crate) async fn staff_holding(
    state: &AppState,
    headers: &HeaderMap,
    roles: fn(&Staff) -> &BTreeSet<String>,
) -> Result<String, StatusCode> {
    let access = state
        .staff
        .as_deref()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let token = bearer(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let verified = access
        .verifier
        .verify_member(token)
        .await
        .map_err(refused)?;
    if verified.roles.is_disjoint(roles(access)) {
        Err(StatusCode::FORBIDDEN)
    } else {
        Ok(verified.subject)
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

/// `POST /v1/staff/sessions`: the console notes that the token's staff member signed in or out. Any staff member.
pub async fn session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(session): Json<StaffSession>,
) -> Response {
    let Some(access) = state.staff.as_deref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some(token) = bearer(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    // A member can ask for a token of this audience too; what makes one staff is a role of its project.
    let staff = match access.verifier.verify_member(token).await {
        Ok(verified) if verified.roles.is_empty() => return StatusCode::FORBIDDEN.into_response(),
        Ok(verified) => verified.subject,
        Err(error) => return refused(error).into_response(),
    };
    let action = match session.event {
        SessionEvent::SignIn => "staff.sign_in",
        SessionEvent::SignOut => "staff.sign_out",
        SessionEvent::SignOutIdle => "staff.sign_out_idle",
    };
    match looked(&state.pool, &staff, action, &staff, &json!({})).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed("a session's note", &error),
    }
}

/// The answer to a staff write or read that failed.
pub(crate) fn failed(what: &str, error: &anyhow::Error) -> Response {
    tracing::error!(what, error = format!("{error:#}"), "a staff request failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

/// `POST /v1/staff/members/lookup`: the members a phone number on the documents names.
pub async fn lookup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<StaffMemberLookup>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    if phone_digits(&body.phone).is_empty() {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match state
        .queries
        .staff_lookup(&state.pool, state.vault.as_ref(), &staff, &body.phone)
        .await
    {
        Ok(members) => Json(members).into_response(),
        Err(error) => failed("member lookup", &error),
    }
}

/// `GET /v1/staff/members/{member_id}/brokerages`: a member's offices, held or asked for.
pub async fn brokerages(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<Uuid>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    let read = async {
        let read = state
            .queries
            .staff_brokerages(&state.pool, member_id)
            .await?;
        if read.is_some() {
            let member = member_id.to_string();
            let seen = json!({ "seen": "brokerages" });
            looked(&state.pool, &staff, "staff.member_read", &member, &seen).await?;
        }
        anyhow::Ok(read)
    };
    match read.await {
        Ok(Some(memberships)) => Json(memberships).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("member offices", &error),
    }
}

/// `POST /v1/staff/members/{member_id}/brokerages`: staff put the member in an office.
pub async fn place(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<Uuid>,
    Json(placement): Json<StaffBrokeragePlacement>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    if !valid(&placement) {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match state
        .queries
        .staff_place(&state.pool, &staff, member_id, &placement)
        .await
    {
        Ok(Some(membership)) => Json(membership).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("office placement", &error),
    }
}

/// `POST /v1/staff/members/{member_id}/brokerages/{brokerage_id}/remove`: staff take the member out of the office.
pub async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((member_id, brokerage_id)): Path<(Uuid, Uuid)>,
    Json(removal): Json<StaffBrokerageRemoval>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    if evidence(&removal.evidence).is_none() {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match state
        .queries
        .staff_remove(
            &state.pool,
            &staff,
            member_id,
            brokerage_id,
            &removal.evidence,
        )
        .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("office removal", &error),
    }
}

/// The `OpenAPI` paths of the staff's office decisions.
#[must_use]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let security = json!([{ "staffToken": [] }]);
    let unsigned = json!({ "description": "직원 토큰이 없거나 검증되지 않았다." });
    let forbidden =
        json!({ "description": "직원 토큰에 사무소 확인 역할(x-member.office_staff)이 없다." });
    let unavailable =
        json!({ "description": "직원 토큰 검증이 설정되지 않았거나 서명 키를 읽지 못했다." });
    let Value::Object(paths) = json!({
        "/v1/staff/sessions": {
            "post": {
                "operationId": "staffSession",
                "summary": "직원 콘솔이 직원의 로그인과 로그아웃을 감사 기록에 남긴다. 접속한 주소는 콘솔이 머리글로 보낸다.",
                "security": security,
                "requestBody": body("StaffSession"),
                "responses": {
                    "204": { "description": "남겼다." },
                    "401": unsigned,
                    "403": { "description": "직원의 토큰이 아니다(역할이 하나도 없다)." },
                    "422": { "description": "event 가 아는 값이 아니다." },
                    "503": unavailable
                }
            }
        },
        "/v1/staff/members/lookup": {
            "post": {
                "operationId": "staffMemberLookup",
                "summary": "직원이 서류의 휴대폰 번호로 회원을 찾는다. 번호는 키 해시로만 비교하고, 찾은 것은 감사한다.",
                "security": security,
                "requestBody": body("StaffMemberLookup"),
                "responses": {
                    "200": list("그 번호를 지금 연락처로 가진 회원들.", "MemberRef"),
                    "401": unsigned,
                    "403": forbidden,
                    "422": { "description": "번호에 숫자가 없다." },
                    "503": unavailable
                }
            }
        },
        "/v1/staff/members/{member_id}/brokerages": {
            "get": {
                "operationId": "staffMemberBrokerages",
                "summary": "회원 하나의 지금 사무소 소속.",
                "security": security,
                "parameters": [uuid_parameter("member_id")],
                "responses": {
                    "200": list("소속들.", "StaffBrokerageMembership"),
                    "401": unsigned,
                    "403": forbidden,
                    "404": { "description": "그런 회원이 없거나 탈퇴했다." },
                    "503": unavailable
                }
            },
            "post": {
                "operationId": "staffPlaceInBrokerage",
                "summary": "직원이 서류를 확인하고 회원을 사무소에 넣는다(대표 승인 없이 바로 소속, 사무소가 없으면 만든다). 근거 메모는 소속 판에 남고, 감사 기록 하나를 쓴다. 이미 그 역할로 속해 있으면 그대로 답한다.",
                "security": security,
                "parameters": [uuid_parameter("member_id")],
                "requestBody": body("StaffBrokeragePlacement"),
                "responses": {
                    "200": answer("그 회원의 그 사무소 소속.", "StaffBrokerageMembership"),
                    "401": unsigned,
                    "403": forbidden,
                    "404": { "description": "그런 회원이 없거나 탈퇴했다." },
                    "422": { "description": "시군구 코드·등록번호·역할·근거 중 받지 않는 것이 있다." },
                    "503": unavailable
                }
            }
        },
        "/v1/staff/members/{member_id}/brokerages/{brokerage_id}/remove": {
            "post": {
                "operationId": "staffRemoveFromBrokerage",
                "summary": "직원이 서류를 확인하고 회원을 사무소에서 뺀다. 근거 메모는 소속 판에 남고, 감사 기록 하나를 쓴다.",
                "security": security,
                "parameters": [uuid_parameter("member_id"), uuid_parameter("brokerage_id")],
                "requestBody": body("StaffBrokerageRemoval"),
                "responses": {
                    "204": { "description": "뺐다." },
                    "401": unsigned,
                    "403": forbidden,
                    "404": { "description": "그 회원은 이 사무소에 속해 있지도 신청하지도 않았다." },
                    "422": { "description": "근거가 비었거나 너무 길다." },
                    "503": unavailable
                }
            }
        }
    }) else {
        unreachable!("a JSON object literal")
    };
    paths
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
