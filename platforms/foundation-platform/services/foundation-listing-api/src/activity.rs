//! An office's activity: the versions of its listings, each with who wrote it, as what and its action, for its
//! representative alone.

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    members::Kind,
    write::{caller, status, unavailable, writes, REVIEW_LIMIT},
    AppState,
};

/// The page an office's activity asks for.
#[derive(Debug, Deserialize)]
pub struct ActivityPage {
    brokerage_id: Uuid,
    limit: Option<i64>,
    cursor: Option<String>,
}

/// One version as the activity answers it, with the key the next page starts after.
type Row = (
    Uuid,
    i32,
    Option<String>,
    Option<Uuid>,
    Option<String>,
    String,
    DateTime<Utc>,
    i64,
);

/// The key a page starts after, `<microseconds>.<listing id>.<version>`, as the page before gave it.
fn activity_cursor(cursor: &str) -> Option<(i64, Uuid, i32)> {
    let mut parts = cursor.splitn(3, '.');
    Some((
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ))
}

/// `office`'s listings' versions after `after`, the latest written first, at most `limit`.
async fn versions(
    pool: &PgPool,
    office: Uuid,
    after: Option<(i64, Uuid, i32)>,
    limit: i64,
) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(
        "SELECT listing_id, version, action, written_by, written_as, status, recorded_at, \
                (extract(epoch FROM recorded_at) * 1000000)::bigint \
         FROM listing.listing_version \
         WHERE brokerage_id = $1 AND ($2::bigint IS NULL \
             OR ((extract(epoch FROM recorded_at) * 1000000)::bigint, listing_id, version) < ($2, $3, $4)) \
         ORDER BY recorded_at DESC, listing_id DESC, version DESC LIMIT $5",
    )
    .bind(office)
    .bind(after.map(|(stamp, _, _)| stamp))
    .bind(after.map(|(_, id, _)| id))
    .bind(after.map(|(_, _, version)| version))
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// `GET /v1/listings/activity`: the versions of an office's listings, the latest written first, in pages as the
/// member's list; only the office's representative reads them.
pub async fn activity(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(page): Query<ActivityPage>,
) -> Response {
    let writes = match writes(&state) {
        Ok(writes) => writes,
        Err(refusal) => return refusal,
    };
    let limit = page.limit.unwrap_or(REVIEW_LIMIT.1);
    if !(1..=REVIEW_LIMIT.0).contains(&limit) {
        return status(StatusCode::BAD_REQUEST, "limit is 1 to 200");
    }
    let after = match page.cursor.as_deref().map(activity_cursor) {
        None => None,
        Some(Some(after)) => Some(after),
        Some(None) => return status(StatusCode::BAD_REQUEST, "cursor is one a page gave"),
    };
    let caller = match caller(writes, &headers).await {
        Ok(caller) => caller,
        Err(refusal) => return refusal,
    };
    let Some(member) = caller.member else {
        return status(
            StatusCode::FORBIDDEN,
            "only an office's representative reads its activity",
        );
    };
    match writes
        .members
        .membership(member, page.brokerage_id, Kind::Brokerage)
        .await
    {
        Ok(Some(membership)) if membership.role == "representative" => {}
        Ok(_) => {
            return status(
                StatusCode::FORBIDDEN,
                "only an office's representative reads its activity",
            )
        }
        Err(error) => return unavailable(error),
    }
    match versions(&state.pool, page.brokerage_id, after, limit + 1).await {
        Ok(mut rows) => {
            let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            let next_cursor = more
                .then(|| {
                    rows.last()
                        .map(|row| format!("{}.{}.{}", row.7, row.0, row.1))
                })
                .flatten();
            let versions: Vec<Value> = rows
                .into_iter()
                .map(
                    |(
                        listing_id,
                        version,
                        action,
                        written_by,
                        written_as,
                        status,
                        recorded_at,
                        _,
                    )| {
                        json!({
                            "listing_id": listing_id,
                            "version": version,
                            "action": action,
                            "written_by": written_by,
                            "written_as": written_as,
                            "status": status,
                            "recorded_at": recorded_at,
                        })
                    },
                )
                .collect();
            Json(json!({ "versions": versions, "next_cursor": next_cursor })).into_response()
        }
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "an office's activity read failed"
            );
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// The activity's operation, for the document's paths.
pub fn operations(paths: &mut Value) {
    paths["/v1/listings/activity"]["get"] = json!({
        "operationId": "officeActivity",
        "summary": "사무소 매물의 판마다 누가(회원 id)·무엇으로(대표·공인중개사·중개보조원·직원·시스템)·무엇을(동작) 했는지, 가장 최근에 쓴 것부터 쪽으로. 그 사무소의 대표만 부른다. 이름은 없다.",
        "security": [{ "member": [] }],
        "parameters": [
            { "name": "brokerage_id", "in": "query", "required": true, "description": "사무소. 부른 회원이 그 대표여야 한다.", "schema": { "type": "string", "format": "uuid" } },
            { "name": "limit", "in": "query", "description": "한 쪽의 판 수, 1~200(기본 50).", "schema": { "type": "integer", "minimum": 1, "maximum": 200 } },
            { "name": "cursor", "in": "query", "description": "앞 쪽이 준 next_cursor.", "schema": { "type": "string" } }
        ],
        "responses": {
            "200": { "description": "사무소 활동.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["versions", "next_cursor"], "additionalProperties": false,
                "properties": {
                    "versions": { "type": "array", "items": {
                        "type": "object",
                        "required": ["listing_id", "version", "action", "written_by", "written_as", "status", "recorded_at"],
                        "additionalProperties": false,
                        "properties": {
                            "listing_id": { "type": "string", "format": "uuid" },
                            "version": { "type": "integer", "minimum": 1 },
                            "action": { "type": ["string", "null"], "description": "매물 수명주기의 동작(create·edit·submit·close·hand_over 등). 이 기록 전에 쓴 판은 null." },
                            "written_by": { "type": ["string", "null"], "format": "uuid", "description": "쓴 회원. 직원·시스템이 쓴 판과 이 기록 전에 쓴 판은 null." },
                            "written_as": { "type": ["string", "null"], "enum": ["representative", "broker", "assistant", "business", "staff", "system", null], "description": "무엇으로 썼는지. 이 기록 전에 쓴 판은 null." },
                            "status": { "type": "string" },
                            "recorded_at": { "type": "string", "format": "date-time" }
                        }
                    } },
                    "next_cursor": { "type": ["string", "null"], "description": "다음 쪽의 cursor. 마지막 쪽이면 null." }
                }
            } } } },
            "400": { "description": "brokerage_id·limit·cursor 가 맞지 않다." },
            "401": { "description": "로그인 토큰이 없거나 맞지 않다." },
            "403": { "description": "부른 회원이 그 사무소의 대표가 아니다." },
            "503": { "description": "토큰 발급자·회원 서비스·저장소가 답하지 않았다." }
        }
    });
}
