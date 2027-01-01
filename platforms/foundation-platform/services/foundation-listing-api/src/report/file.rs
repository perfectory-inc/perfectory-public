//! A member's report of a listing they see.

use axum::{extract::State as Shared, http::StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{commit, Caller, Json, Member, Path};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    audit::{audit_object, Actor},
    listing::{store, view},
    refusal::Reason,
    Answer, AppState,
};

/// 신고에 적는 것.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewReport {
    /// 까닭의 코드(매물 계약의 `x-listing.report.reasons`).
    reason: String,
    /// 덧붙이는 말. 직원만 본다.
    #[schema(max_length = 1000)]
    memo: Option<String>,
}

/// 받은 신고.
#[derive(Clone, Copy, Debug, Serialize, ToSchema)]
pub(crate) struct FiledReport {
    /// 신고.
    report_id: Uuid,
}

/// 보고 있는 매물을 신고한다. 낸 신고를 직원이 확인하는 동안에는 같은 매물을 다시 신고할 수 없다.
#[utoipa::path(
    post,
    path = "/v1/listings/{listing_id}/reports",
    operation_id = "reportListing",
    params(("listing_id" = Uuid, Path, description = "매물.")),
    request_body = NewReport,
    responses((status = 201, description = "받았다.", body = FiledReport))
)]
pub(crate) async fn file(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    Json(new): Json<NewReport>,
) -> Answer<(StatusCode, Json<FiledReport>)> {
    let member = caller.member_id.as_uuid();
    let rules = &state.contract.report;
    if !rules.has_reason(&new.reason) {
        return Err(Reason::BadReport("신고하는 까닭을 골라 주세요.").into());
    }
    let memo = new
        .memo
        .as_deref()
        .map(str::trim)
        .filter(|memo| !memo.is_empty());
    if memo.is_some_and(|memo| memo.chars().count() > rules.memo_max_chars) {
        return Err(Reason::BadReport("덧붙이는 말이 너무 깁니다.").into());
    }
    let seen = view::public(&state.pool, listing_id, Some(member)).await?;
    let mut tx = state.pool.begin().await?;
    let listing = store::load(&mut tx, listing_id)
        .await?
        .ok_or(Reason::NoSuchListing)?;
    if listing.owner == Some(member) {
        return Err(Reason::OwnListing.into());
    }
    // One member's reports are judged one at a time: the open one and the day's count see every other.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('listing_report:' || $1::text, 0))")
        .bind(member)
        .execute(&mut *tx)
        .await?;
    let (waits, today): (bool, i64) = sqlx::query_as(
        "SELECT EXISTS (SELECT FROM listing.listing_report r WHERE r.reporter_member_id = $1 AND r.listing_id = $2 \
             AND NOT EXISTS (SELECT FROM listing.listing_report_decision d WHERE d.report_id = r.report_id)), \
         (SELECT count(*) FROM listing.listing_report \
           WHERE reporter_member_id = $1 AND reported_at > now() - interval '24 hours')",
    )
    .bind(member)
    .bind(listing_id)
    .fetch_one(&mut *tx)
    .await?;
    if waits {
        return Err(Reason::ReportWaits.into());
    }
    if today >= rules.per_member_per_day {
        return Err(Reason::TooManyReports.into());
    }
    let report_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO listing.listing_report (report_id, listing_id, listing_version, reporter_member_id, \
             owner_member_id, organization_id, reason, memo) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(report_id)
    .bind(listing_id)
    .bind(seen.version)
    .bind(member)
    .bind(listing.owner)
    .bind(listing.organization_id())
    .bind(&new.reason)
    .bind(memo)
    .execute(&mut *tx)
    .await?;
    // The memo is the report's alone: the audit log holds ids and the reason's code.
    audit_object(
        &mut tx,
        "listing_report",
        "listing_report.file",
        Actor::Member(&caller.subject),
        &report_id.to_string(),
        None,
        &json!({ "report_id": report_id, "listing_id": listing_id, "listing_version": seen.version, "reason": new.reason }),
    )
    .await?;
    commit(tx).await?;
    Ok((StatusCode::CREATED, Json(FiledReport { report_id })))
}
