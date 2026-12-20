//! A member's interests and notifications: what a product screen bookmarks and what it
//! tells a member. Both name their target by kind and id alone and a person by `member_id`, so no answer here
//! holds a person's values and none is audited.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foundation_identity_token::VerifiedPrincipalKind;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

use crate::{answer, bearer, body, refused, subject, uuid_parameter, AppState, Queries};

/// An interest of `member.interest_current i`, in the contract's shape.
const INTEREST: &str =
    "jsonb_build_object('target_kind', i.target_kind, 'target_id', i.target_id, 'since', i.recorded_at)";

/// What the lists and the badge look back over: a notification is a year's news.
const NOTIFIED_WITHIN: &str = "n.recorded_at > now() - interval '365 days'";

/// The badge counts no further: past 99 it reads "99+".
pub const UNREAD_COUNT_CAP: i64 = 1000;

/// How often the service looks for listings review published or rejected: an owner hears of it this late at most.
pub const LISTING_NEWS_EVERY: Duration = Duration::from_secs(30);

/// Tells each owner of a listing version review just published or rejected (the version before it was in review), from
/// the listing service's version events alone: one notification per event, its id the event's, so a second look adds
/// none. A week back is far more than a look misses; an event older than that, or of an owner who left, tells no one.
const TELL_REVIEWED: &str = "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
     SELECT e.event_id, e.owner_member_id, \
         CASE e.status WHEN 'published' THEN 'listing_approved' ELSE 'listing_rejected' END, 'listing', e.listing_id \
     FROM catalog.listing_version_event e \
     JOIN catalog.listing_version_event prior \
         ON prior.listing_id = e.listing_id AND prior.version = e.version - 1 AND prior.status = 'in_review' \
     JOIN member.member_current m ON m.member_id = e.owner_member_id AND m.left_at IS NULL \
     WHERE e.status IN ('published', 'rejected') AND e.occurred_at > now() - interval '7 days' \
     ON CONFLICT DO NOTHING";

/// Tells a listing's owner (its newest version event's) that `$2` took an interest in it, once per person; never the
/// owner of their own listing, nor one who left.
const TELL_BOOKMARKED: &str = "INSERT INTO member.notification \
         (notification_id, member_id, kind, target_kind, target_id, actor_member_id) \
     SELECT $1, owner.owner_member_id, 'listing_bookmarked', 'listing', $3, $2 \
     FROM (SELECT owner_member_id FROM catalog.listing_version_event WHERE listing_id = $3 \
           ORDER BY version DESC LIMIT 1) owner \
     JOIN member.member_current m ON m.member_id = owner.owner_member_id AND m.left_at IS NULL \
     WHERE owner.owner_member_id <> $2 \
     ON CONFLICT DO NOTHING";

/// The body of a notification a service sends (`NewNotification` of the contract).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewNotification {
    /// What happened.
    pub kind: String,
    /// The kind of what it is about.
    pub target_kind: String,
    /// The id of what it is about.
    pub target_id: String,
    /// The member who caused it, or none.
    #[serde(default)]
    pub actor_member_id: Option<Uuid>,
}

/// What a notification a service sent came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Notified {
    /// Kept, or already kept once for the same person and target.
    Kept,
    /// No such member, or they left.
    NoMember,
    /// The member it names as its cause is not one.
    NoActor,
}

impl Queries {
    /// Whether `kind` is a target kind of the contract.
    #[must_use]
    pub fn is_target_kind(&self, kind: &str) -> bool {
        self.target_kinds.iter().any(|known| known == kind)
    }

    /// `member_id`'s interests that hold, newest first, of `target_kind` alone when given.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn interests(
        &self,
        pool: &PgPool,
        member_id: Uuid,
        target_kind: Option<&str>,
    ) -> sqlx::Result<Value> {
        sqlx::query_scalar(&format!(
            "SELECT COALESCE(jsonb_agg({INTEREST} ORDER BY i.recorded_at DESC, i.target_kind, i.target_id), '[]'::jsonb) \
             FROM member.interest_current i WHERE i.member_id = $1 AND i.active AND ($2::text IS NULL OR i.target_kind = $2)"
        ))
        .bind(member_id)
        .bind(target_kind)
        .fetch_one(pool)
        .await
    }

    /// Keeps `member_id`'s interest in the target, and answers it with whether it is new: one that holds adds
    /// no version.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn take_interest(
        &self,
        pool: &PgPool,
        member_id: Uuid,
        target_kind: &str,
        target_id: &str,
    ) -> sqlx::Result<(bool, Value)> {
        let mut tx = pool.begin().await?;
        let current: Option<(i32, bool)> = sqlx::query_as(
            "SELECT version, active FROM member.interest_current WHERE member_id = $1 AND target_kind = $2 AND target_id = $3",
        )
        .bind(member_id)
        .bind(target_kind)
        .bind(target_id)
        .fetch_optional(&mut *tx)
        .await?;
        let new = !current.is_some_and(|(_, active)| active);
        if new {
            // Two takes at once write the same version: the second adds nothing.
            sqlx::query(
                "INSERT INTO member.interest_version (member_id, target_kind, target_id, version, active) \
                 VALUES ($1, $2, $3, $4, true) ON CONFLICT DO NOTHING",
            )
            .bind(member_id)
            .bind(target_kind)
            .bind(target_id)
            .bind(current.map_or(1, |(version, _)| version + 1))
            .execute(&mut *tx)
            .await?;
            if target_kind == "listing" {
                sqlx::query(TELL_BOOKMARKED)
                    .bind(Uuid::now_v7())
                    .bind(member_id)
                    .bind(target_id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        let interest = sqlx::query_scalar(&format!(
            "SELECT {INTEREST} FROM member.interest_current i \
             WHERE i.member_id = $1 AND i.target_kind = $2 AND i.target_id = $3"
        ))
        .bind(member_id)
        .bind(target_kind)
        .bind(target_id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((new, interest))
    }

    /// Drops `member_id`'s interest in the target: its next version, inactive. One that does not hold adds none.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn drop_interest(
        &self,
        pool: &PgPool,
        member_id: Uuid,
        target_kind: &str,
        target_id: &str,
    ) -> sqlx::Result<()> {
        sqlx::query(
            "INSERT INTO member.interest_version (member_id, target_kind, target_id, version, active) \
             SELECT member_id, target_kind, target_id, version + 1, false FROM member.interest_current \
             WHERE member_id = $1 AND target_kind = $2 AND target_id = $3 AND active ON CONFLICT DO NOTHING",
        )
        .bind(member_id)
        .bind(target_kind)
        .bind(target_id)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// `member_id`'s notifications of the last year, newest first, `limit` at most, the unread alone when asked.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn notifications(
        &self,
        pool: &PgPool,
        member_id: Uuid,
        unread_only: bool,
        limit: i64,
    ) -> sqlx::Result<Value> {
        sqlx::query_scalar(&format!(
            "SELECT COALESCE(jsonb_agg(s.notification ORDER BY s.recorded_at DESC, s.notification_id DESC), '[]'::jsonb) \
             FROM (SELECT jsonb_build_object('notification_id', n.notification_id, 'kind', n.kind, \
                   'target_kind', n.target_kind, 'target_id', n.target_id, 'actor_member_id', n.actor_member_id, \
                   'read_at', r.recorded_at, 'created_at', n.recorded_at) AS notification, n.recorded_at, n.notification_id \
                   FROM member.notification n LEFT JOIN member.notification_read r ON r.notification_id = n.notification_id \
                   WHERE n.member_id = $1 AND {NOTIFIED_WITHIN} AND (NOT $2 OR r.notification_id IS NULL) \
                   ORDER BY n.recorded_at DESC, n.notification_id DESC LIMIT $3) s"
        ))
        .bind(member_id)
        .bind(unread_only)
        .bind(limit)
        .fetch_one(pool)
        .await
    }

    /// How many of `member_id`'s notifications of the last year are unread, counted to [`UNREAD_COUNT_CAP`].
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn unread(&self, pool: &PgPool, member_id: Uuid) -> sqlx::Result<i64> {
        sqlx::query_scalar(&format!(
            "SELECT count(*) FROM (SELECT 1 FROM member.notification n WHERE n.member_id = $1 AND {NOTIFIED_WITHIN} \
             AND NOT EXISTS (SELECT 1 FROM member.notification_read r WHERE r.notification_id = n.notification_id) \
             LIMIT $2) s"
        ))
        .bind(member_id)
        .bind(UNREAD_COUNT_CAP)
        .fetch_one(pool)
        .await
    }

    /// Marks `member_id`'s notification read, once; `false` when it is not theirs.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn read(
        &self,
        pool: &PgPool,
        member_id: Uuid,
        notification_id: Uuid,
    ) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "WITH mine AS (SELECT notification_id FROM member.notification WHERE notification_id = $1 AND member_id = $2), \
             added AS (INSERT INTO member.notification_read (notification_id) SELECT notification_id FROM mine \
             ON CONFLICT DO NOTHING) SELECT EXISTS (SELECT 1 FROM mine)",
        )
        .bind(notification_id)
        .bind(member_id)
        .fetch_one(pool)
        .await
    }

    /// Marks every unread notification of `member_id` read, of `kind` alone when given: how many it marked.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn read_all(
        &self,
        pool: &PgPool,
        member_id: Uuid,
        kind: Option<&str>,
    ) -> sqlx::Result<i64> {
        sqlx::query_scalar(
            "WITH added AS (INSERT INTO member.notification_read (notification_id) \
             SELECT n.notification_id FROM member.notification n WHERE n.member_id = $1 AND ($2::text IS NULL OR n.kind = $2) \
             AND NOT EXISTS (SELECT 1 FROM member.notification_read r WHERE r.notification_id = n.notification_id) \
             ON CONFLICT DO NOTHING RETURNING 1) SELECT count(*) FROM added",
        )
        .bind(member_id)
        .bind(kind)
        .fetch_one(pool)
        .await
    }

    /// Keeps a service's notification to `member_id`. The same person causing the same news about the same target
    /// is kept once.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn notify(
        &self,
        pool: &PgPool,
        member_id: Uuid,
        new: &NewNotification,
    ) -> sqlx::Result<Notified> {
        let kept = sqlx::query_scalar(
            "WITH target AS (SELECT member_id FROM member.member_current WHERE member_id = $2 AND left_at IS NULL), \
             added AS (INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, actor_member_id) \
             SELECT $1, member_id, $3, $4, $5, $6 FROM target ON CONFLICT DO NOTHING) SELECT EXISTS (SELECT 1 FROM target)",
        )
        .bind(Uuid::now_v7())
        .bind(member_id)
        .bind(&new.kind)
        .bind(&new.target_kind)
        .bind(new.target_id.trim())
        .bind(new.actor_member_id)
        .fetch_one(pool)
        .await;
        match kept {
            Ok(true) => Ok(Notified::Kept),
            Ok(false) => Ok(Notified::NoMember),
            Err(sqlx::Error::Database(error)) if error.is_foreign_key_violation() => {
                Ok(Notified::NoActor)
            }
            Err(error) => Err(error),
        }
    }
}

/// Tells the owners of listing versions review just published or rejected ([`TELL_REVIEWED`]); how many were told.
///
/// # Errors
/// The store cannot be read or written.
pub async fn tell_reviewed_listings(pool: &PgPool) -> sqlx::Result<u64> {
    Ok(sqlx::query(TELL_REVIEWED)
        .execute(pool)
        .await?
        .rows_affected())
}

/// Looks for listing review news every [`LISTING_NEWS_EVERY`] while the service runs; a look that fails is tried
/// again at the next.
pub async fn tell_listing_news(pool: PgPool) {
    let mut every = tokio::time::interval(LISTING_NEWS_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        match tell_reviewed_listings(&pool).await {
            Ok(0) => {}
            Ok(told) => tracing::info!(
                told,
                "listing owners told what review made of their listings"
            ),
            Err(error) => tracing::warn!(%error, "listing review news was not read"),
        }
    }
}

/// A target id as the store keeps it: trimmed, 1 to 64 characters.
fn target_id(raw: &str) -> Option<&str> {
    let id = raw.trim();
    (!id.is_empty() && id.chars().count() <= 64).then_some(id)
}

/// The member the request's sign-in token names, or the answer that refuses it: `404` when there is none.
pub async fn me(state: &AppState, headers: &HeaderMap) -> Result<Uuid, StatusCode> {
    let subject = subject(state, headers).await?;
    match state.queries.member_id(&state.pool, &subject).await {
        Ok(Some(member_id)) => Ok(member_id),
        Ok(None) => Err(StatusCode::NOT_FOUND),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "the member store failed");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

fn failed(error: &sqlx::Error, what: &str) -> Response {
    tracing::error!(what, error = %error, "the member store failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

fn stored<T: IntoResponse>(result: sqlx::Result<T>, what: &str) -> Response {
    result.map_or_else(|error| failed(&error, what), IntoResponse::into_response)
}

/// `GET /v1/members/me/interests` query.
#[derive(Deserialize)]
pub struct InterestsQuery {
    target_kind: Option<String>,
}

/// `GET /v1/members/me/interests`: the member's interests that hold.
pub async fn interests(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<InterestsQuery>,
) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    if query
        .target_kind
        .as_deref()
        .is_some_and(|kind| !state.queries.is_target_kind(kind))
    {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    stored(
        state
            .queries
            .interests(&state.pool, member_id, query.target_kind.as_deref())
            .await
            .map(Json),
        "interests",
    )
}

/// `PUT /v1/members/me/interests/{target_kind}/{target_id}`: `201` with the interest when new, `200` when it held.
pub async fn take_interest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((target_kind, raw_id)): Path<(String, String)>,
) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    let Some(id) = target_id(&raw_id).filter(|_| state.queries.is_target_kind(&target_kind)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    stored(
        state
            .queries
            .take_interest(&state.pool, member_id, &target_kind, id)
            .await
            .map(|(new, interest)| {
                let status = if new {
                    StatusCode::CREATED
                } else {
                    StatusCode::OK
                };
                (status, Json(interest))
            }),
        "interest",
    )
}

/// `DELETE /v1/members/me/interests/{target_kind}/{target_id}`: `204`, held or not.
pub async fn drop_interest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((target_kind, raw_id)): Path<(String, String)>,
) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    let Some(id) = target_id(&raw_id).filter(|_| state.queries.is_target_kind(&target_kind)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    stored(
        state
            .queries
            .drop_interest(&state.pool, member_id, &target_kind, id)
            .await
            .map(|()| StatusCode::NO_CONTENT),
        "interest",
    )
}

/// `GET /v1/members/me/notifications` query.
#[derive(Deserialize)]
pub struct NotificationsQuery {
    #[serde(default)]
    unread_only: bool,
    limit: Option<i64>,
}

/// `GET /v1/members/me/notifications`: the member's notifications of the last year, 50 by default, 200 at most.
pub async fn notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<NotificationsQuery>,
) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    stored(
        state
            .queries
            .notifications(&state.pool, member_id, query.unread_only, limit)
            .await
            .map(Json),
        "notifications",
    )
}

/// `GET /v1/members/me/notifications/unread`: the badge.
pub async fn unread(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    stored(
        state
            .queries
            .unread(&state.pool, member_id)
            .await
            .map(|count| Json(json!({ "count": count }))),
        "unread notifications",
    )
}

/// `POST /v1/members/me/notifications/{notification_id}/read`: `204`, or `404` when it is not the member's.
pub async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(notification_id): Path<Uuid>,
) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    stored(
        state
            .queries
            .read(&state.pool, member_id, notification_id)
            .await
            .map(|mine| {
                if mine {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::NOT_FOUND
                }
            }),
        "notification",
    )
}

/// `POST /v1/members/me/notifications/read` query.
#[derive(Deserialize)]
pub struct ReadAllQuery {
    kind: Option<String>,
}

/// `POST /v1/members/me/notifications/read`: marks every unread notification read, of `kind` alone when given.
pub async fn read_all(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ReadAllQuery>,
) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    if query.kind.as_deref().is_some_and(|kind| {
        !state
            .queries
            .notification_kinds
            .iter()
            .any(|known| known == kind)
    }) {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    stored(
        state
            .queries
            .read_all(&state.pool, member_id, query.kind.as_deref())
            .await
            .map(|marked| Json(json!({ "marked": marked }))),
        "notifications",
    )
}

/// `POST /v1/members/{member_id}/notifications`: a service tells a member something. Only a service's token
/// (`principal_kind` service) writes; a member's or a staff member's token is refused.
pub async fn notify(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<Uuid>,
    Json(new): Json<NewNotification>,
) -> Response {
    let Some(token) = bearer(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    // shortcut: [scale-ledger S43] every platform service's token may write; ask identity-api for a capability once a writer other
    // than the product API is a workload principal.
    match state.verifier.verify(token).await {
        Ok(VerifiedPrincipalKind::Service) => {}
        Ok(VerifiedPrincipalKind::Staff) => return StatusCode::FORBIDDEN.into_response(),
        Err(error) => return refused(error).into_response(),
    }
    let known = state.queries.notification_kinds.contains(&new.kind)
        && state.queries.is_target_kind(&new.target_kind)
        && target_id(&new.target_id).is_some();
    if !known {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match state.queries.notify(&state.pool, member_id, &new).await {
        Ok(Notified::Kept) => StatusCode::NO_CONTENT.into_response(),
        Ok(Notified::NoMember) => StatusCode::NOT_FOUND.into_response(),
        Ok(Notified::NoActor) => StatusCode::UNPROCESSABLE_ENTITY.into_response(),
        Err(error) => failed(&error, "notification"),
    }
}

/// The `OpenAPI` paths of interests and notifications.
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let mut paths = object(interest_paths());
    paths.extend(object(notification_paths()));
    paths
}

fn object(value: Value) -> serde_json::Map<String, Value> {
    let Value::Object(map) = value else {
        unreachable!("a JSON object literal")
    };
    map
}

/// A JSON answer of an array of the component `schema`.
pub fn list(description: &str, schema: &str) -> Value {
    json!({
        "description": description,
        "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": format!("#/components/schemas/{schema}") } } } }
    })
}

pub fn unsigned() -> Value {
    json!({ "description": "로그인 토큰이 없거나 검증되지 않았다." })
}

pub fn no_member() -> Value {
    json!({ "description": "이 로그인의 회원이 없거나 탈퇴했다." })
}

pub fn unavailable() -> Value {
    json!({ "description": "로그인 토큰의 서명 키를 읽지 못했다." })
}

fn interest_paths() -> Value {
    let target = |name: &str, schema: &Value| json!({ "name": name, "in": "path", "required": true, "schema": schema });
    let kind = json!({ "$ref": "#/components/schemas/Interest/properties/target_kind" });
    let id = json!({ "type": "string", "minLength": 1, "maxLength": 64 });
    let (unsigned, no_member, unavailable) = (unsigned(), no_member(), unavailable());
    json!({
            "/v1/members/me/interests": {
                "get": {
                    "operationId": "interests",
                    "summary": "회원의 관심(찜) 목록, 최근 것부터. 대상은 종류와 id 만.",
                    "security": [{ "memberToken": [] }],
                    "parameters": [{ "name": "target_kind", "in": "query", "required": false, "schema": kind }],
                    "responses": {
                        "200": list("지금 두고 있는 관심.", "Interest"),
                        "401": unsigned, "404": no_member,
                        "422": { "description": "그런 대상 종류가 없다." },
                        "503": unavailable
                    }
                }
            },
            "/v1/members/me/interests/{target_kind}/{target_id}": {
                "put": {
                    "operationId": "takeInterest",
                    "summary": "관심 두기. 이미 두고 있으면 그대로 답한다.",
                    "security": [{ "memberToken": [] }],
                    "parameters": [target("target_kind", &kind), target("target_id", &id)],
                    "responses": {
                        "200": answer("이미 두고 있던 관심.", "Interest"),
                        "201": answer("새로 둔 관심.", "Interest"),
                        "401": unsigned, "404": { "description": "이 로그인의 회원이 없거나 탈퇴했거나, 그런 대상 종류·id 가 없다." },
                        "503": unavailable
                    }
                },
                "delete": {
                    "operationId": "dropInterest",
                    "summary": "관심 거두기. 두지 않았어도 같은 답.",
                    "security": [{ "memberToken": [] }],
                    "parameters": [target("target_kind", &kind), target("target_id", &id)],
                    "responses": {
                        "204": { "description": "관심을 두고 있지 않다." },
                        "401": unsigned, "404": { "description": "이 로그인의 회원이 없거나 탈퇴했거나, 그런 대상 종류·id 가 없다." },
                        "503": unavailable
                    }
                }
            }
    })
}

fn notification_paths() -> Value {
    let (unsigned, no_member, unavailable) = (unsigned(), no_member(), unavailable());
    json!({
            "/v1/members/me/notifications": {
                "get": {
                    "operationId": "notifications",
                    "summary": "회원의 최근 1년 알림, 최근 것부터.",
                    "security": [{ "memberToken": [] }],
                    "parameters": [
                        { "name": "unread_only", "in": "query", "required": false, "schema": { "type": "boolean", "default": false } },
                        { "name": "limit", "in": "query", "required": false, "schema": { "type": "integer", "minimum": 1, "maximum": 200, "default": 50 } }
                    ],
                    "responses": {
                        "200": list("알림.", "Notification"),
                        "401": unsigned, "404": no_member, "503": unavailable
                    }
                }
            },
            "/v1/members/me/notifications/unread": {
                "get": {
                    "operationId": "unreadNotifications",
                    "summary": "안 읽은 알림 수 (배지).",
                    "security": [{ "memberToken": [] }],
                    "responses": {
                        "200": answer("안 읽은 알림 수.", "UnreadNotifications"),
                        "401": unsigned, "404": no_member, "503": unavailable
                    }
                }
            },
            "/v1/members/me/notifications/read": {
                "post": {
                    "operationId": "readAllNotifications",
                    "summary": "안 읽은 알림을 모두 읽음으로. kind 를 주면 그 종류만.",
                    "security": [{ "memberToken": [] }],
                    "parameters": [{ "name": "kind", "in": "query", "required": false, "schema": { "$ref": "#/components/schemas/Notification/properties/kind" } }],
                    "responses": {
                        "200": answer("이번에 읽음이 된 수.", "NotificationsMarked"),
                        "401": unsigned, "404": no_member,
                        "422": { "description": "그런 알림 종류가 없다." },
                        "503": unavailable
                    }
                }
            },
            "/v1/members/me/notifications/{notification_id}/read": {
                "post": {
                    "operationId": "readNotification",
                    "summary": "알림 하나를 읽음으로. 이미 읽었어도 같은 답.",
                    "security": [{ "memberToken": [] }],
                    "parameters": [uuid_parameter("notification_id")],
                    "responses": {
                        "204": { "description": "읽음이다." },
                        "401": unsigned, "404": { "description": "이 로그인의 회원이 없거나, 그 회원의 알림이 아니다." },
                        "503": unavailable
                    }
                }
            },
            "/v1/members/{member_id}/notifications": {
                "post": {
                    "operationId": "notifyMember",
                    "summary": "서비스가 회원에게 알림을 보낸다. 같은 사람이 같은 대상으로 낳은 같은 알림은 한 번만 남는다.",
                    "security": [{ "serviceToken": [] }],
                    "parameters": [uuid_parameter("member_id")],
                    "requestBody": body("NewNotification"),
                    "responses": {
                        "204": { "description": "남겼다 (이미 있으면 그대로)." },
                        "401": { "description": "서비스 토큰이 없거나 검증되지 않았다." },
                        "403": { "description": "서비스의 토큰이 아니다." },
                        "404": { "description": "그런 회원이 없거나 탈퇴했다." },
                        "422": { "description": "알림 종류·대상이 틀렸거나, actor_member_id 가 회원이 아니다." },
                        "503": { "description": "토큰의 서명 키를 읽지 못했다." }
                    }
                }
            }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_target_id_is_trimmed_and_at_most_64_characters() {
        assert_eq!(
            super::target_id(" 9999999999999999999 "),
            Some("9999999999999999999")
        );
        assert_eq!(super::target_id("  "), None);
        assert_eq!(
            super::target_id(&"가".repeat(64)).map(str::len),
            Some(64 * 3)
        );
        assert_eq!(super::target_id(&"가".repeat(65)), None);
    }
}
