//! Staff's decision on a business claim left to them.
//!
//! A claim is left to staff when it is a test member's and another represents the business (`represented`; a member's
//! own takes it over), or when its address could not be compared and its trade name or the roster says broker (`address_unchecked`), or when the person is the
//! 대표 of an open roster office in its building (`named_in_building`), or when a company agent claims it with a power
//! of attorney and the 대표's seal certificate (`delegated`), or when the tax office did not confirm its trade name,
//! address or 법인등록번호 and its certificate was not read to say them (`unconfirmed`). Staff decide each once on the documents they check, with a
//! memo: approved, its member takes the business over as a confirmed 대표 would, whoever held it told; refused, they
//! hold no place (`member.business_claim_review`). Either way its member is told.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse as _, Response},
};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Path, Staff};
use sqlx::PgPool;
use uuid::Uuid;

use crate::business::{business, business_membership_object, place};
use crate::papers::unpainted;
use crate::staff::{evidence, looked};
use crate::{audit, contract, refusal::Reason, Answer, AppState, Queries};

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
    /// A paper it is decided on is not painted yet.
    Unpainted,
}

/// Whether a paper the claim `c` is decided on, one it names or its member's certificate, is not painted yet.
fn papers_unpainted() -> String {
    format!(
        "(EXISTS (SELECT FROM member.broker_document d \
                  WHERE d.document_id IN (c.power_of_attorney, c.seal_certificate) AND {}) \
          OR EXISTS (SELECT FROM member.business_certificate b WHERE b.member_id = c.member_id AND {}))",
        unpainted("document_id", "d.document_id"),
        unpainted("certificate_id", "b.certificate_id"),
    )
}

impl Queries {
    /// The claims left to staff (`represented`, `address_unchecked`, `named_in_building` with its roster office,
    /// `delegated` with its documents, `unconfirmed` until a clearer photo makes its member the 대표) that
    /// staff have not decided, of members who have not
    /// left, oldest first: each with its business and the business's representatives now (its address is a person's,
    /// so staff read it on the documents).
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn business_requests(&self, pool: &PgPool) -> anyhow::Result<Vec<Value>> {
        Ok(sqlx::query_scalar(&format!(
            "SELECT jsonb_build_object('claim_id', c.claim_id, 'member_id', c.member_id, \
             'business_no', c.business_no, 'trade_name', c.trade_name, \
             'outcome', d.outcome, 'unconfirmed', c.unconfirmed, 'claimed_at', c.recorded_at, \
             'test_member', EXISTS (SELECT FROM member.synthetic_member t WHERE t.member_id = c.member_id), \
             'documents', CASE WHEN d.outcome = 'delegated' THEN jsonb_build_object( \
                                 'power_of_attorney', c.power_of_attorney, 'seal_certificate', c.seal_certificate) END, \
             'roster_office', (SELECT jsonb_build_object('registration_no', o.registration_no, 'units', \
                                 CASE WHEN c.address_unit IS NULL OR o.address_unit IS NULL THEN 'unknown' ELSE 'met' END) \
                               FROM member.real_estate_broker_office o \
                               WHERE d.outcome = 'named_in_building' AND o.retired_by_load_id IS NULL \
                                 AND o.sigungu_code = d.office_sigungu_code AND o.registration_no = d.office_registration_no), \
             'papers_unpainted', {}, \
             'representatives', \
             coalesce((SELECT jsonb_agg(s.member_id ORDER BY s.member_id) \
                        FROM member.business_membership_current s JOIN member.business b USING (business_id) \
                        WHERE b.business_no = c.business_no AND s.active), '[]'::jsonb)) \
             FROM member.business_claim c JOIN member.business_claim_decision d USING (claim_id) \
             JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
             WHERE d.outcome IN ('represented', 'address_unchecked', 'named_in_building', 'delegated', 'unconfirmed') \
               AND NOT EXISTS (SELECT FROM member.business_claim_review r WHERE r.claim_id = c.claim_id) \
               AND NOT (d.outcome = 'unconfirmed' AND EXISTS ( \
                 SELECT FROM member.business_membership_current s JOIN member.business b USING (business_id) \
                 WHERE b.business_no = c.business_no AND s.member_id = c.member_id AND s.active)) \
             ORDER BY c.recorded_at, c.claim_id LIMIT 200",
            papers_unpainted()
        ))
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
        let waiting: Option<(Uuid, String, bool)> = sqlx::query_as(&format!(
            "SELECT c.member_id, c.business_no, {} FROM member.business_claim c \
             JOIN member.business_claim_decision d USING (claim_id) \
             JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
             WHERE c.claim_id = $1 \
               AND d.outcome IN ('represented', 'address_unchecked', 'named_in_building', 'delegated', 'unconfirmed') \
               AND NOT EXISTS (SELECT FROM member.business_claim_review r WHERE r.claim_id = c.claim_id)",
            papers_unpainted()
        ))
        .bind(claim_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((member_id, business_no, unpainted)) = waiting else {
            return Ok(BusinessDecided::NoRequest);
        };
        if unpainted {
            return Ok(BusinessDecided::Unpainted);
        }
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

/// 직원 확인을 기다리는 사업자 인증 신청들(represented 시험 회원이 신청했는데 다른 회원이 이미 대표, `address_unchecked` 주소를 못 맞췄는데 중개사무소 신호가 있음, `named_in_building` 같은 건물 영업중 중개사무소의 명부 대표가 본인, delegated 회사 담당자가 위임장·인감증명서를 냄 — documents 의 id 를 GET /v1/staff/members/{member_id}/business-documents 에서 연다, unconfirmed 국세청이 확인하지 않은 칸을 등록증에서도 읽지 못해 사진을 봐야 함), 오래된 것부터.
#[utoipa::path(
    get,
    path = "/v1/staff/business-requests",
    operation_id = "staffBusinessRequests",
    responses(
        (status = 200, description = "기다리는 신청들.", body = [contract::BusinessRequest]),
    )
)]
pub(crate) async fn staff_requests(
    State(state): State<AppState>,
    caller: Caller<Staff>,
) -> Answer<Json<Vec<Value>>> {
    let requests = state.queries.business_requests(&state.pool).await?;
    let members: Vec<&Value> = requests.iter().map(|one| &one["member_id"]).collect();
    let seen = json!({ "member_ids": members });
    let (staff, action) = (&caller.staff_id, "staff.business_requests_read");
    looked(&state.pool, staff, action, "business_requests", &seen).await?;
    Ok(Json(requests))
}

/// 직원이 서류를 확인하고 기다리는 사업자 인증 신청을 한 번 받거나 거절한다. 받으면 그 회원이 사업자를 이어받고(쥐고 있던 회원은 빠지고 알림 `business_taken_over`), 거절하면 아무 자리도 없다. 어느 쪽이든 신청한 회원에게 알림(`business_claim_approved`·`business_claim_refused`)이 간다. 근거 메모가 남고, 감사 기록 하나를 쓴다.
#[utoipa::path(
    post,
    path = "/v1/staff/business-requests/{claim_id}/decision",
    operation_id = "staffDecideBusinessRequest",
    request_body = contract::StaffBusinessDecision,
    responses(
        (status = 200, description = "받았다: 그 회원의 그 사업자 소속.", body = contract::BusinessMembership),
        (status = 204, description = "거절했다."),
        (status = 404, description = "그 신청은 직원 확인을 기다리고 있지 않다."),
        (status = 409, description = "주민등록번호를 아직 다 가리지 않은 서류가 있다(paper_unpainted)."),
        (status = 422, description = "근거가 비었거나 너무 길다."),
    )
)]
pub(crate) async fn staff_decide(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(claim_id): Path<Uuid>,
    Json(decision): Json<StaffBusinessDecision>,
) -> Answer<Response> {
    if evidence(&decision.evidence).is_none() {
        return Err(Reason::EvidenceInvalid.into());
    }
    match state
        .queries
        .staff_decide_business_claim(&state.pool, &caller.staff_id, claim_id, &decision)
        .await?
    {
        BusinessDecided::Approved(membership) => Ok(Json(membership).into_response()),
        BusinessDecided::Rejected => Ok(StatusCode::NO_CONTENT.into_response()),
        BusinessDecided::NoRequest => Err(Reason::NoSuchRequest.into()),
        BusinessDecided::Unpainted => Err(Reason::PaperUnpainted.into()),
    }
}
