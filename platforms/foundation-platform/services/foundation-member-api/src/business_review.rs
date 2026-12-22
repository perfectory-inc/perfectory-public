//! Staff's decision on a business claim left to them.
//!
//! A claim was left to staff when another member already represented the business (`represented`, before a verified
//! 대표 took the business over, owner 2026-12-02), or is when its address
//! could not be compared and its trade name or the roster says broker (`address_unchecked`), or when the person is the
//! 대표 of an open roster office in its building (`named_in_building`), or when a company agent claims it with a power
//! of attorney and the 대표's seal certificate (`delegated`). Staff decide each once on the documents they check, with a
//! memo: approved, its member takes the business over as a confirmed 대표 would, whoever held it told; refused, they
//! hold no place (`member.business_claim_review`). Either way its member is told.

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

use crate::business::{business, business_membership_object, place};
use crate::inbox::list;
use crate::staff::{evidence, failed, looked, staff_subject};
use crate::{answer, audit, body, uuid_parameter, AppState, Queries};

/// The body of a staff decision on a claim left to them (`StaffBusinessDecision`). No `Debug`: the memo may name a
/// person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffBusinessDecision {
    /// Whether the claimant joins the business.
    pub approve: bool,
    /// The memo of the documents checked.
    pub evidence: String,
}

/// What a staff decision on a claim left to them came to.
#[derive(Debug)]
pub enum BusinessDecided {
    /// The claimant represents the business now: the membership as it stands.
    Approved(Value),
    /// The claim is refused; the claimant holds no place.
    Rejected,
    /// No claim of that id waits for staff.
    NoRequest,
}

impl Queries {
    /// The claims left to staff (`represented`, `address_unchecked`, `named_in_building` with its roster office,
    /// `delegated` with its documents) that
    /// staff have not decided, of members who have not
    /// left, oldest first: each with its business and the business's representatives now (its address is a person's,
    /// so staff read it on the documents).
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn business_requests(&self, pool: &PgPool) -> anyhow::Result<Vec<Value>> {
        Ok(sqlx::query_scalar(
            "SELECT jsonb_build_object('claim_id', c.claim_id, 'member_id', c.member_id, \
             'business_no', c.business_no, 'trade_name', c.trade_name, \
             'outcome', d.outcome, 'claimed_at', c.recorded_at, \
             'documents', CASE WHEN d.outcome = 'delegated' THEN jsonb_build_object( \
                                 'power_of_attorney', c.power_of_attorney, 'seal_certificate', c.seal_certificate) END, \
             'roster_office', (SELECT jsonb_build_object('registration_no', o.registration_no, 'units', \
                                 CASE WHEN c.address_unit IS NULL OR o.address_unit IS NULL THEN 'unknown' ELSE 'met' END) \
                               FROM member.real_estate_broker_office o \
                               WHERE d.outcome = 'named_in_building' AND o.retired_by_load_id IS NULL \
                                 AND o.sigungu_code = d.office_sigungu_code AND o.registration_no = d.office_registration_no), \
             'representatives', \
             coalesce((SELECT jsonb_agg(s.member_id ORDER BY s.member_id) \
                        FROM member.business_membership_current s JOIN member.business b USING (business_id) \
                        WHERE b.business_no = c.business_no AND s.active), '[]'::jsonb)) \
             FROM member.business_claim c JOIN member.business_claim_decision d USING (claim_id) \
             JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
             WHERE d.outcome IN ('represented', 'address_unchecked', 'named_in_building', 'delegated') \
               AND NOT EXISTS (SELECT FROM member.business_claim_review r WHERE r.claim_id = c.claim_id) \
             ORDER BY c.recorded_at, c.claim_id LIMIT 200",
        )
        .fetch_all(pool)
        .await?)
    }

    /// `staff` decides the claim `claim_id` left to them, once, with the memo: approved, its member takes the business
    /// over, whoever held it told; refused, they hold no place.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn staff_decide_business_claim(
        &self,
        pool: &PgPool,
        staff: &str,
        claim_id: Uuid,
        decision: &StaffBusinessDecision,
    ) -> anyhow::Result<BusinessDecided> {
        let memo = evidence(&decision.evidence)
            .ok_or_else(|| anyhow::anyhow!("a decision without its memo"))?;
        let mut tx = pool.begin().await?;
        // One decision of a claim at a time, so two staff at once decide it once. No row lock: that needs the UPDATE
        // right, and the service only appends.
        sqlx::query(
            "SELECT pg_advisory_xact_lock(hashtextextended('business_claim:' || $1::text, 0))",
        )
        .bind(claim_id)
        .execute(&mut *tx)
        .await?;
        let waiting: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT c.member_id, c.business_no FROM member.business_claim c \
             JOIN member.business_claim_decision d USING (claim_id) \
             JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
             WHERE c.claim_id = $1 AND d.outcome IN ('represented', 'address_unchecked', 'named_in_building', 'delegated') \
               AND NOT EXISTS (SELECT FROM member.business_claim_review r WHERE r.claim_id = c.claim_id)",
        )
        .bind(claim_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((member_id, business_no)) = waiting else {
            return Ok(BusinessDecided::NoRequest);
        };
        sqlx::query(
            "INSERT INTO member.business_claim_review (claim_id, approved, staff_subject, staff_evidence) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(claim_id)
        .bind(decision.approve)
        .bind(staff)
        .bind(memo)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
             VALUES ($1, $2, $3, 'business_claim', $4)",
        )
        .bind(Uuid::now_v7())
        .bind(member_id)
        .bind(if decision.approve {
            "business_claim_approved"
        } else {
            "business_claim_refused"
        })
        .bind(claim_id.to_string())
        .execute(&mut *tx)
        .await?;
        if !decision.approve {
            audit(
                &mut tx,
                "business.staff_reject",
                &format!("staff:{staff}"),
                &member_id.to_string(),
                &json!({ "claim_id": claim_id, "evidence": true }),
            )
            .await?;
            tx.commit().await?;
            return Ok(BusinessDecided::Rejected);
        }
        let business_id = business(&mut tx, &business_no).await?;
        place(&mut tx, business_id, member_id, Some((staff, memo)), true).await?;
        let statement = format!(
            "SELECT {} FROM member.business_membership_current s JOIN member.business b USING (business_id) \
             WHERE s.business_id = $1 AND s.member_id = $2",
            business_membership_object("s")
        );
        let membership = sqlx::query_scalar(&statement)
            .bind(business_id)
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(BusinessDecided::Approved(membership))
    }
}

/// `GET /v1/staff/business-requests`: the business claims waiting for staff.
pub async fn staff_requests(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    let read = async {
        let requests = state.queries.business_requests(&state.pool).await?;
        let members: Vec<&Value> = requests.iter().map(|one| &one["member_id"]).collect();
        let seen = json!({ "member_ids": members });
        let action = "staff.business_requests_read";
        looked(&state.pool, &staff, action, "business_requests", &seen).await?;
        anyhow::Ok(requests)
    };
    match read.await {
        Ok(requests) => Json(requests).into_response(),
        Err(error) => failed("business requests", &error),
    }
}

/// `POST /v1/staff/business-requests/{claim_id}/decision`: staff decide a business claim waiting for them.
pub async fn staff_decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(claim_id): Path<Uuid>,
    Json(decision): Json<StaffBusinessDecision>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    if evidence(&decision.evidence).is_none() {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match state
        .queries
        .staff_decide_business_claim(&state.pool, &staff, claim_id, &decision)
        .await
    {
        Ok(BusinessDecided::Approved(membership)) => Json(membership).into_response(),
        Ok(BusinessDecided::Rejected) => StatusCode::NO_CONTENT.into_response(),
        Ok(BusinessDecided::NoRequest) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("business decision", &error),
    }
}

/// The `OpenAPI` paths of staff's decisions on business claims.
#[must_use]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let staff_security = json!([{ "staffToken": [] }]);
    let staff_unsigned = json!({ "description": "직원 토큰이 없거나 검증되지 않았다." });
    let staff_forbidden =
        json!({ "description": "직원 토큰에 사무소 확인 역할(x-member.office_staff)이 없다." });
    let staff_unavailable =
        json!({ "description": "직원 토큰 검증이 설정되지 않았거나 서명 키를 읽지 못했다." });
    let Value::Object(paths) = json!({
        "/v1/staff/business-requests": {
            "get": {
                "operationId": "staffBusinessRequests",
                "summary": "직원 확인을 기다리는 사업자 인증 신청들(represented 다른 회원이 이미 대표, address_unchecked 주소를 못 맞췄는데 중개사무소 신호가 있음, named_in_building 같은 건물 영업중 중개사무소의 명부 대표가 본인, delegated 회사 담당자가 위임장·인감증명서를 냄 — documents 의 id 를 GET /v1/staff/members/{member_id}/business-documents 에서 연다), 오래된 것부터.",
                "security": staff_security,
                "responses": {
                    "200": list("기다리는 신청들.", "BusinessRequest"),
                    "401": staff_unsigned,
                    "403": staff_forbidden,
                    "503": staff_unavailable
                }
            }
        },
        "/v1/staff/business-requests/{claim_id}/decision": {
            "post": {
                "operationId": "staffDecideBusinessRequest",
                "summary": "직원이 서류를 확인하고 기다리는 사업자 인증 신청을 한 번 받거나 거절한다. 받으면 그 회원이 사업자를 이어받고(쥐고 있던 회원은 빠지고 알림 business_taken_over), 거절하면 아무 자리도 없다. 어느 쪽이든 신청한 회원에게 알림(business_claim_approved·business_claim_refused)이 간다. 근거 메모가 남고, 감사 기록 하나를 쓴다.",
                "security": staff_security,
                "parameters": [uuid_parameter("claim_id")],
                "requestBody": body("StaffBusinessDecision"),
                "responses": {
                    "200": answer("받았다: 그 회원의 그 사업자 소속.", "BusinessMembership"),
                    "204": { "description": "거절했다." },
                    "401": staff_unsigned,
                    "403": staff_forbidden,
                    "404": { "description": "그 신청은 직원 확인을 기다리고 있지 않다." },
                    "422": { "description": "근거가 비었거나 너무 길다." },
                    "503": staff_unavailable
                }
            }
        }
    }) else {
        unreachable!("a JSON object literal")
    };
    paths
}
