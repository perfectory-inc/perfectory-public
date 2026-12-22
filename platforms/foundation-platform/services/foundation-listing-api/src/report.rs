//! A member's report of a published listing and a reviewer's one decision on it (`x-listing.report`).
//!
//! A report and a decision are appended, each with its outbox event and one audit event of source `listing`, in one
//! transaction; a report is open until it has its decision. A `take_down` closes the listing in the decision's
//! transaction unless it is closed already (the reviewer's close, audited as `listing.close`), and a `restrict` refuses the
//! owner's, and the listing's office's, new listings and submits until its end ([`restricted`]).

// A refusal is the request's answer itself, made once per request: boxing it buys nothing.
#![allow(clippy::result_large_err)]

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    append_in,
    audit::{audit_object, looked, Actor},
    held, published,
    write::{
        caller, note_refused, review_cursor, reviewer, status, writes, ReviewPage, NOTE_MAX_CHARS,
        REVIEW_LIMIT,
    },
    AppState, Held,
};

/// The outbox event of a report.
pub const FILED: &str = "listing_report.filed.v1";
/// The outbox event of a decision.
pub const DECIDED: &str = foundation_outbox::LISTING_REPORT_DECIDED;

/// What a decision does beyond being recorded.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Nothing.
    None,
    /// Closes the listing unless it is closed already.
    Close,
    /// Tells the owner.
    NotifyOwner,
    /// Refuses the owner's and the office's new listings and submits for a while.
    RestrictPosting,
}

/// A reason a report may give.
#[derive(Debug, Deserialize)]
pub struct ReportReason {
    /// Its code.
    pub code: String,
}

/// A decision a reviewer may make.
#[derive(Debug, Deserialize)]
pub struct Decision {
    /// Its name.
    pub decision: String,
    /// What it does.
    pub effect: Effect,
    /// The days a restriction may last, for a restricting decision.
    #[serde(default)]
    pub days: Vec<i64>,
}

/// `x-listing.report`.
#[derive(Debug, Deserialize)]
pub struct Reporting {
    /// The reasons.
    pub reasons: Vec<ReportReason>,
    /// The longest memo.
    pub memo_max_chars: usize,
    /// How many reports one member files in 24 hours.
    pub per_member_per_day: i64,
    /// The decisions.
    pub decisions: Vec<Decision>,
}

impl Reporting {
    fn decision(&self, name: &str) -> Option<&Decision> {
        self.decisions.iter().find(|d| d.decision == name)
    }
}

/// A report's body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Filed {
    reason: String,
    memo: Option<String>,
}

/// The end of the restriction holding `member`, `office` or `business`, when one holds them now: a business's other
/// 대표 lists nothing through it either.
///
/// # Errors
/// The store refuses the read.
pub async fn restricted(
    pool: &PgPool,
    member: Option<Uuid>,
    office: Option<Uuid>,
    business: Option<Uuid>,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "SELECT max(until) FROM listing.posting_restriction \
         WHERE until > now() AND (owner_member_id = $1 OR brokerage_id = $2 OR business_id = $3)",
    )
    .bind(member)
    .bind(office)
    .bind(business)
    .fetch_one(pool)
    .await?)
}

/// Whether a report's decision took `listing_id` down, be it closed before the decision or by it.
///
/// # Errors
/// The store refuses the read.
pub async fn taken_down(
    pool: &PgPool,
    report: &Reporting,
    listing_id: Uuid,
) -> anyhow::Result<bool> {
    let closing: Vec<&str> = report
        .decisions
        .iter()
        .filter(|decision| decision.effect == Effect::Close)
        .map(|decision| decision.decision.as_str())
        .collect();
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id) \
         WHERE r.listing_id = $1 AND d.decision = ANY($2))",
    )
    .bind(listing_id)
    .bind(closing)
    .fetch_one(pool)
    .await?)
}

/// Appends an outbox event of `kind` in `tx`.
async fn emit(tx: &mut PgConnection, kind: &str, payload: &Value) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO listing.outbox_event (event_id, type, payload) VALUES ($1, $2, $3)")
        .bind(Uuid::now_v7())
        .bind(kind)
        .bind(payload)
        .execute(&mut *tx)
        .await
        .map(|_| ())
}

/// `POST /v1/listings/{listing_id}/reports`: the caller reports a published listing.
///
/// `201 {"report_id"}`; `403` for one who is no member or owns the listing, `404` when the listing is not published,
/// `422` for a reason the contract has not or a memo too long, `409` when the caller's report of it still waits for its
/// decision, `429` past the reports a member files in a day.
#[allow(clippy::too_many_lines)] // one request's checks in the order its refusals are answered
pub async fn file(
    State(state): State<AppState>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let writes = match writes(&state) {
        Ok(writes) => writes,
        Err(refusal) => return refusal,
    };
    let caller = match caller(writes, &headers).await {
        Ok(caller) => caller,
        Err(refusal) => return refusal,
    };
    let Some(member) = caller.member else {
        return status(StatusCode::FORBIDDEN, "only a member reports a listing");
    };
    let shown = match published(&state.pool, listing_id).await {
        Ok(shown) => shown,
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a listing read failed");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let Some(shown) = shown else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let held = match held(&state.pool, listing_id).await {
        Ok(Some(held)) => held,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a listing read failed");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    if held.owner == Some(member) {
        return status(
            StatusCode::FORBIDDEN,
            "an owner does not report their own listing",
        );
    }
    let Ok(filed) = serde_json::from_slice::<Filed>(&body) else {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the body is { \"reason\": \"<code>\", \"memo\": \"…\" }",
        );
    };
    let report = &writes.lifecycle.report;
    if !report
        .reasons
        .iter()
        .any(|reason| reason.code == filed.reason)
    {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the reason is none of the contract's",
        );
    }
    let memo = filed
        .memo
        .map(|memo| memo.trim().to_owned())
        .filter(|memo| !memo.is_empty());
    if memo
        .as_ref()
        .is_some_and(|memo| memo.chars().count() > report.memo_max_chars)
    {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            &format!("a memo is at most {} characters", report.memo_max_chars),
        );
    }
    let report_id = Uuid::now_v7();
    let version = shown["version"].as_i64().unwrap_or_default();
    let filed_at = async {
        let mut tx = state.pool.begin().await?;
        // One member's reports are judged one at a time: the open one and the day's count see every other.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('listing_report:' || $1::text, 0))")
            .bind(member)
            .execute(&mut *tx)
            .await?;
        let (open, today): (bool, i64) = sqlx::query_as(
            "SELECT EXISTS (SELECT FROM listing.listing_report r WHERE r.reporter_member_id = $1 AND r.listing_id = $2 \
                 AND NOT EXISTS (SELECT FROM listing.listing_report_decision d WHERE d.report_id = r.report_id)), \
             (SELECT count(*) FROM listing.listing_report \
                 WHERE reporter_member_id = $1 AND reported_at > now() - interval '24 hours')",
        )
        .bind(member)
        .bind(listing_id)
        .fetch_one(&mut *tx)
        .await?;
        if open {
            return Ok::<_, anyhow::Error>(Err(StatusCode::CONFLICT));
        }
        if today >= report.per_member_per_day {
            return Ok(Err(StatusCode::TOO_MANY_REQUESTS));
        }
        sqlx::query(
            "INSERT INTO listing.listing_report (report_id, listing_id, listing_version, reporter_member_id, \
             owner_member_id, brokerage_id, business_id, reason, memo) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(report_id)
        .bind(listing_id)
        .bind(i32::try_from(version)?)
        .bind(member)
        .bind(held.owner)
        .bind(held.brokerage)
        .bind(held.business)
        .bind(&filed.reason)
        .bind(memo.as_deref())
        .execute(&mut *tx)
        .await?;
        let event = json!({ "report_id": report_id, "listing_id": listing_id, "listing_version": version,
                            "reason": filed.reason });
        emit(&mut tx, FILED, &event).await?;
        // The audit holds ids and the reason's code: the memo is the report store's alone.
        audit_object(
            &mut tx,
            "listing_report",
            "listing_report.file",
            Actor::Member(&caller.subject),
            &report_id.to_string(),
            None,
            &event,
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(Ok(()))
    }
    .await;
    match filed_at {
        Ok(Ok(())) => {
            (StatusCode::CREATED, Json(json!({ "report_id": report_id }))).into_response()
        }
        Ok(Err(StatusCode::CONFLICT)) => status(
            StatusCode::CONFLICT,
            "your report of this listing is still waiting for its decision",
        ),
        Ok(Err(code)) => status(
            code,
            &format!(
                "a member files at most {} reports a day",
                report.per_member_per_day
            ),
        ),
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a report could not be filed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// A report in the shape the review reads, with its decision when it has one (`r` the report, `d` its decision).
const REPORT: &str = "jsonb_build_object('report_id', r.report_id, 'listing_id', r.listing_id, \
     'listing_version', r.listing_version, 'reporter_member_id', r.reporter_member_id, \
     'owner_member_id', r.owner_member_id, 'brokerage_id', r.brokerage_id, 'business_id', r.business_id, 'reason', r.reason, 'memo', r.memo, \
     'reported_at', r.reported_at, \
     'reports_of_listing', (SELECT count(*) FROM listing.listing_report o WHERE o.listing_id = r.listing_id), \
     'decision', CASE WHEN d.report_id IS NULL THEN NULL ELSE jsonb_build_object('decision', d.decision, \
         'note', d.note, 'restrict_until', d.restrict_until, 'decided_by', d.decided_by, 'decided_at', d.decided_at) END)";

/// `GET /v1/review/reports`: the reports waiting for a decision, the oldest first, in pages as the listing review.
pub async fn review_queue(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(page): Query<ReviewPage>,
) -> Response {
    let staff = match reviewer(&state, &headers).await {
        Ok(staff) => staff,
        Err(refusal) => return refusal,
    };
    let limit = page.limit.unwrap_or(REVIEW_LIMIT.1);
    if !(1..=REVIEW_LIMIT.0).contains(&limit) {
        return status(StatusCode::BAD_REQUEST, "limit is 1 to 200");
    }
    let after = match page.cursor.as_deref().map(review_cursor) {
        None => None,
        Some(Some(after)) => Some(after),
        Some(None) => return status(StatusCode::BAD_REQUEST, "cursor is one a page gave"),
    };
    let query = format!(
        "SELECT {REPORT}, waited, r.report_id FROM (SELECT *, \
         floor(extract(epoch FROM reported_at) * 1000000)::bigint AS waited FROM listing.listing_report) AS r \
         LEFT JOIN listing.listing_report_decision AS d USING (report_id) \
         WHERE d.report_id IS NULL AND ($1::bigint IS NULL OR (waited, r.report_id) > ($1, $2)) \
         ORDER BY waited, r.report_id LIMIT $3"
    );
    let rows: Result<Vec<(Value, i64, Uuid)>, _> = sqlx::query_as(&query)
        .bind(after.map(|(waited, _)| waited))
        .bind(after.map(|(_, id)| id))
        .bind(limit + 1)
        .fetch_all(&state.pool)
        .await;
    match rows {
        Ok(mut rows) => {
            let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            let next_cursor = more
                .then(|| rows.last().map(|(_, waited, id)| format!("{waited}.{id}")))
                .flatten();
            let ids: Vec<Uuid> = rows.iter().map(|(_, _, id)| *id).collect();
            let reports: Vec<Value> = rows.into_iter().map(|(report, _, _)| report).collect();
            let answer = Json(json!({ "reports": reports, "next_cursor": next_cursor }));
            looked(&state, &staff, "listing_report.review_read", &ids, answer).await
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "the report queue read failed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// `GET /v1/review/reports/{report_id}`: a report with its decision, the listing's newest version, the listing's other
/// reports and the restrictions its owner has had.
pub async fn review_one(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(report_id): Path<Uuid>,
) -> Response {
    let staff = match reviewer(&state, &headers).await {
        Ok(staff) => staff,
        Err(refusal) => return refusal,
    };
    let read = async {
        let query = format!(
            "SELECT {REPORT} FROM listing.listing_report r \
             LEFT JOIN listing.listing_report_decision d USING (report_id) WHERE r.report_id = $1"
        );
        let Some(report): Option<Value> = sqlx::query_scalar(&query)
            .bind(report_id)
            .fetch_optional(&state.pool)
            .await?
        else {
            return Ok::<_, anyhow::Error>(None);
        };
        let listing_id: Uuid = serde_json::from_value(report["listing_id"].clone())?;
        let owner: Option<Uuid> = serde_json::from_value(report["owner_member_id"].clone())?;
        let others = format!(
            "SELECT coalesce(jsonb_agg({REPORT} ORDER BY r.reported_at), '[]') FROM listing.listing_report r \
             LEFT JOIN listing.listing_report_decision d USING (report_id) \
             WHERE r.listing_id = $1 AND r.report_id <> $2"
        );
        let others: Value = sqlx::query_scalar(&others)
            .bind(listing_id)
            .bind(report_id)
            .fetch_one(&state.pool)
            .await?;
        let restrictions: Value = sqlx::query_scalar(
            "SELECT coalesce(jsonb_agg(jsonb_build_object('report_id', report_id, 'until', until) ORDER BY until), '[]') \
             FROM listing.posting_restriction WHERE owner_member_id = $1",
        )
        .bind(owner)
        .fetch_one(&state.pool)
        .await?;
        let listing = held(&state.pool, listing_id).await?.map(|held| held.document);
        Ok(Some(json!({ "report": report, "listing": listing, "other_reports": others,
                        "owner_restrictions": restrictions })))
    }
    .await;
    match read {
        Ok(Some(document)) => {
            let action = "listing_report.review_read";
            looked(&state, &staff, action, &[report_id], Json(document)).await
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%report_id, error = format!("{error:#}"), "a report read failed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// A decision's body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decided {
    decision: String,
    note: Option<String>,
    days: Option<i64>,
}

/// A report under decision: its listing, reporter, owner and office, and whether it has its decision.
type Reported = (
    Uuid,
    Uuid,
    Option<Uuid>,
    Option<Uuid>,
    Option<Uuid>,
    String,
    bool,
);

/// `POST /v1/review/reports/{report_id}:decide`: a reviewer's one decision on a report.
///
/// `200` with the report as the review reads it; `404` for no such report, `409` when it has its decision, `422` for a
/// decision the contract has not, a restriction's days it does not offer, no note (every decision but dismiss gives
/// one) or one too long.
#[allow(clippy::too_many_lines)] // one request's checks, then its one transaction
pub async fn decide(
    State(state): State<AppState>,
    Path(target): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(report_id) = target
        .strip_suffix(":decide")
        .and_then(|id| Uuid::parse_str(id).ok())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let subject = match reviewer(&state, &headers).await {
        Ok(subject) => subject,
        Err(refusal) => return refusal,
    };
    let Ok(writes) = writes(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Ok(decided) = serde_json::from_slice::<Decided>(&body) else {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the body is { \"decision\": \"…\", \"note\": \"…\", \"days\": n }",
        );
    };
    let Some(decision) = writes.lifecycle.report.decision(&decided.decision) else {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the decision is none of the contract's",
        );
    };
    let note = decided
        .note
        .map(|note| note.trim().to_owned())
        .filter(|note| !note.is_empty());
    if decision.effect != Effect::None && note.is_none() {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "this decision gives its note",
        );
    }
    if let Some(refusal) = note_refused(note.as_deref()) {
        return refusal;
    }
    let days = match (decision.effect, decided.days) {
        (Effect::RestrictPosting, Some(days)) if decision.days.contains(&days) => Some(days),
        (Effect::RestrictPosting, _) => {
            return status(
                StatusCode::UNPROCESSABLE_ENTITY,
                &format!("a restriction lasts one of {:?} days", decision.days),
            )
        }
        _ => None,
    };
    let outcome = async {
        let mut tx = state.pool.begin().await?;
        // One decision of a report at a time. No row lock: that needs the UPDATE right, and the service only appends.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('report_decision:' || $1::text, 0))")
            .bind(report_id)
            .execute(&mut *tx)
            .await?;
        let report: Option<Reported> = sqlx::query_as(
            "SELECT r.listing_id, r.reporter_member_id, r.owner_member_id, r.brokerage_id, r.business_id, r.reason, \
                 EXISTS (SELECT FROM listing.listing_report_decision d WHERE d.report_id = r.report_id) \
             FROM listing.listing_report r WHERE r.report_id = $1",
        )
        .bind(report_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((listing_id, reporter, owner, office, business, reason, decided_before)) = report
        else {
            return Ok::<_, anyhow::Error>(Err(StatusCode::NOT_FOUND));
        };
        if decided_before {
            return Ok(Err(StatusCode::CONFLICT));
        }
        let until: Option<DateTime<Utc>> =
            days.map(|days| Utc::now() + chrono::Duration::days(days));
        sqlx::query(
            "INSERT INTO listing.listing_report_decision (report_id, decision, note, restrict_until, decided_by) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(report_id)
        .bind(&decision.decision)
        .bind(note.as_deref())
        .bind(until)
        .bind(&subject)
        .execute(&mut *tx)
        .await?;
        let closed = if decision.effect == Effect::Close {
            take_down(&mut tx, &state, listing_id, &subject, report_id).await?
        } else {
            false
        };
        let event = json!({ "report_id": report_id, "listing_id": listing_id, "decision": decision.decision,
                            "reporter_member_id": reporter, "owner_member_id": owner, "brokerage_id": office,
                            "business_id": business, "reason": reason,
                            "restrict_until": until, "listing_closed": closed });
        emit(&mut tx, DECIDED, &event).await?;
        audit_object(
            &mut tx,
            "listing_report",
            "listing_report.decide",
            Actor::Staff(&subject),
            &report_id.to_string(),
            Some(&json!({ "decision": null })),
            &json!({ "decision": decision.decision, "restrict_until": until, "listing_closed": closed }),
            note.as_deref(),
        )
        .await?;
        tx.commit().await?;
        Ok(Ok(closed.then_some(listing_id)))
    }
    .await;
    match outcome {
        Ok(Ok(closed)) => {
            if let Some(listing_id) = closed {
                crate::photo::marked_after(&state, listing_id, "closed").await;
            }
            review_one(State(state), headers, Path(report_id)).await
        }
        Ok(Err(StatusCode::CONFLICT)) => {
            status(StatusCode::CONFLICT, "the report has its decision")
        }
        Ok(Err(code)) => code.into_response(),
        Err(error) => {
            tracing::error!(%report_id, error = format!("{error:#}"), "a decision could not be written");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// Closes `listing_id` in `tx`: the reviewer's close, with its version, outbox event and `listing.close` audit event
/// naming the report; `false` when it was closed already.
async fn take_down(
    tx: &mut PgConnection,
    state: &AppState,
    listing_id: Uuid,
    subject: &str,
    report_id: Uuid,
) -> anyhow::Result<bool> {
    let Some(writes) = state.writes.as_deref() else {
        anyhow::bail!("this service takes no writes");
    };
    let Some(Held {
        document: current,
        owner,
        brokerage,
        business,
        ..
    }) = held(&state.pool, listing_id).await?
    else {
        return Ok(false);
    };
    let from = current["status"].as_str().unwrap_or_default().to_owned();
    let Some(transition) =
        writes
            .lifecycle
            .find("close", Some(&from), crate::write::method_of(brokerage))
    else {
        return Ok(false);
    };
    let Value::Object(mut document) = current else {
        anyhow::bail!("listing {listing_id} is no object");
    };
    let version = document["version"].as_i64().unwrap_or_default();
    document.insert("version".to_owned(), json!(version + 1));
    document.insert("status".to_owned(), json!(transition.to));
    document.insert("updated_at".to_owned(), json!(Utc::now()));
    let document = Value::Object(document);
    if !append_in(
        tx,
        &writes.contract,
        &document,
        owner,
        brokerage,
        business,
        None,
        false,
        &crate::Writer {
            member: None,
            part: "staff",
            action: &transition.action,
        },
    )
    .await?
    {
        anyhow::bail!("another write changed listing {listing_id} first");
    }
    audit_object(
        tx,
        "listing",
        "listing.close",
        Actor::Staff(subject),
        &listing_id.to_string(),
        Some(&json!({ "version": version, "status": from })),
        &json!({ "version": version + 1, "status": transition.to, "brokerage_id": brokerage, "written_by": null, "written_as": "staff" }),
        Some(&format!("report {report_id}")),
    )
    .await?;
    Ok(true)
}

/// The report operations of `paths`: a member's report, and the reviewer's queue, report and decision.
#[allow(clippy::too_many_lines)] // one JSON document per operation
pub fn operations(paths: &mut Value, report: &Reporting) {
    let codes: Vec<&str> = report.reasons.iter().map(|r| r.code.as_str()).collect();
    let decisions: Vec<&str> = report
        .decisions
        .iter()
        .map(|d| d.decision.as_str())
        .collect();
    let days: Vec<i64> = report
        .decisions
        .iter()
        .flat_map(|d| d.days.clone())
        .collect();
    let uuid = json!({ "type": "string", "format": "uuid" });
    let report_schema = json!({
        "type": "object",
        "required": ["report_id", "listing_id", "listing_version", "reporter_member_id", "reason", "reported_at",
                     "reports_of_listing", "decision"],
        "properties": {
            "report_id": uuid, "listing_id": uuid,
            "listing_version": { "type": "integer", "description": "신고한 사람이 본 판." },
            "reporter_member_id": uuid,
            "owner_member_id": { "type": ["string", "null"], "format": "uuid" },
            "brokerage_id": { "type": ["string", "null"], "format": "uuid" },
            "business_id": { "type": ["string", "null"], "format": "uuid", "description": "직거래 매물을 낸 사업자." },
            "reason": { "enum": codes },
            "memo": { "type": ["string", "null"] },
            "reported_at": { "type": "string", "format": "date-time" },
            "reports_of_listing": { "type": "integer", "description": "이 매물의 신고 수 (이것 포함)." },
            "decision": { "oneOf": [{ "type": "null" }, { "type": "object",
                "required": ["decision", "decided_by", "decided_at"],
                "properties": {
                    "decision": { "enum": decisions },
                    "note": { "type": ["string", "null"] },
                    "restrict_until": { "type": ["string", "null"], "format": "date-time" },
                    "decided_by": { "type": "string" },
                    "decided_at": { "type": "string", "format": "date-time" }
                } }] }
        }
    });
    let review = |extra: Value| {
        let mut answers = json!({
            "401": { "description": "로그인 토큰이 없거나 맞지 않다." },
            "403": { "description": "검토자(역할 claim 의 Operator·Admin)가 아니다." },
            "503": { "description": "토큰 발급자·저장소가 답하지 않았다." }
        });
        if let (Value::Object(answers), Value::Object(extra)) = (&mut answers, extra) {
            answers.extend(extra);
        }
        answers
    };
    let report_param =
        json!({ "name": "report_id", "in": "path", "required": true, "schema": uuid });
    let detail = json!({
        "type": "object", "required": ["report", "listing", "other_reports", "owner_restrictions"],
        "properties": {
            "report": report_schema,
            "listing": { "oneOf": [{ "type": "null" }, { "$ref": "#/components/schemas/Listing" }],
                         "description": "매물의 가장 새 판 (보관이 끝나 지워졌으면 null)." },
            "other_reports": { "type": "array", "items": report_schema, "description": "같은 매물의 다른 신고, 오래된 것부터." },
            "owner_restrictions": { "type": "array", "description": "소유자가 받은 게시 제한.", "items": {
                "type": "object", "required": ["report_id", "until"],
                "properties": { "report_id": uuid, "until": { "type": "string", "format": "date-time" } } } }
        }
    });
    paths["/v1/listings/{listing_id}/reports"]["post"] = json!({
        "operationId": "reportListing",
        "summary": "게시된 매물을 신고한다. 같은 매물에 결정을 기다리는 내 신고가 있으면 409, 하루 한도를 넘으면 429.",
        "security": [{ "member": [] }],
        "parameters": [{ "name": "listing_id", "in": "path", "required": true, "schema": uuid }],
        "requestBody": { "required": true, "content": { "application/json": { "schema": {
            "type": "object", "required": ["reason"], "additionalProperties": false,
            "properties": {
                "reason": { "enum": codes },
                "memo": { "type": ["string", "null"], "maxLength": report.memo_max_chars }
            }
        } } } },
        "responses": {
            "201": { "description": "신고했다.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["report_id"], "properties": { "report_id": uuid } } } } },
            "401": { "description": "로그인 토큰이 없거나 맞지 않다." },
            "403": { "description": "회원이 아니거나 자기 매물이다." },
            "404": { "description": "게시된 매물이 아니다." },
            "409": { "description": "이 매물에 결정을 기다리는 내 신고가 있다." },
            "422": { "description": "사유가 계약에 없거나 메모가 너무 길다." },
            "429": { "description": format!("하루 신고 한도({})를 넘었다.", report.per_member_per_day) },
            "503": { "description": "토큰 발급자·회원 서비스·저장소가 답하지 않았다." }
        }
    });
    paths["/v1/review/reports"]["get"] = json!({
        "operationId": "reviewReports",
        "summary": "결정을 기다리는 신고, 오래된 것부터.",
        "security": [{ "member": [] }],
        "parameters": [
            { "name": "limit", "in": "query", "description": "한 쪽의 신고 수 (1~200, 기본 50).", "schema": { "type": "integer", "minimum": 1, "maximum": 200 } },
            { "name": "cursor", "in": "query", "description": "앞 쪽이 준 next_cursor.", "schema": { "type": "string" } }
        ],
        "responses": review(json!({
            "200": { "description": "한 쪽.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["reports", "next_cursor"], "additionalProperties": false,
                "properties": {
                    "reports": { "type": "array", "items": report_schema },
                    "next_cursor": { "type": ["string", "null"], "description": "다음 쪽의 cursor. 마지막 쪽이면 null." }
                }
            } } } },
            "400": { "description": "limit 이나 cursor 가 맞지 않다." }
        }))
    });
    paths["/v1/review/reports/{report_id}"]["get"] = json!({
        "operationId": "reviewReport",
        "summary": "신고 하나와 그 결정, 매물의 가장 새 판, 같은 매물의 다른 신고, 소유자가 받은 게시 제한.",
        "security": [{ "member": [] }],
        "parameters": [report_param],
        "responses": review(json!({
            "200": { "description": "신고.", "content": { "application/json": { "schema": detail } } },
            "404": { "description": "그런 신고가 없다." }
        }))
    });
    paths["/v1/review/reports/{report_id}:decide"]["post"] = json!({
        "operationId": "decideReport",
        "summary": "신고에 한 번 결정한다. take_down 은 아직 안 닫힌 매물을 같은 트랜잭션에서 닫고, restrict 는 소유자와 매물의 사무소가 days 일 동안 새 매물·제출을 못 한다.",
        "security": [{ "member": [] }],
        "parameters": [report_param],
        "requestBody": { "required": true, "content": { "application/json": { "schema": {
            "type": "object", "required": ["decision"], "additionalProperties": false,
            "properties": {
                "decision": { "enum": decisions },
                "note": { "type": ["string", "null"], "maxLength": NOTE_MAX_CHARS, "description": "직원 메모 (감사 기록에 남고 신고자·소유자에게는 안 보인다). dismiss 말고는 필수." },
                "days": { "type": ["integer", "null"], "enum": days.iter().map(|d| json!(d)).chain([Value::Null]).collect::<Vec<_>>(),
                          "description": "restrict 의 기간 (일)." }
            }
        } } } },
        "responses": review(json!({
            "200": { "description": "결정한 뒤의 신고.", "content": { "application/json": { "schema": detail } } },
            "404": { "description": "그런 신고가 없다." },
            "409": { "description": "이미 결정했다." },
            "422": { "description": "결정·기간이 계약에 없거나 메모가 없다." }
        }))
    });
}
