//! A member's interests and notifications: what a product screen bookmarks and what it
//! tells a member. Both name their target by kind and id alone and a person by `member_id`, so no answer here
//! holds a person's values and none is audited.

use axum::{extract::State, http::StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Member, Path, Query};
use sqlx::PgPool;
use std::time::Duration;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::{contract, refusal::Reason, Answer, AppState, Queries};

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
/// the listing service's version events the outbox relay delivered to this service's own `member.listing_event`: one
/// notification per event, its id the event's, so a second look adds none. A week back is far more than a look misses; an event older than that, or of an owner who left or is synthetic (`identity.synthetic_members`), tells no one.
/// An approval says who may see the listing, a rejection whether an older version is shown still; why it was rejected is the reviewer's own words, which stay with the listing.
const TELL_REVIEWED: &str = "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
     SELECT e.event_id, e.owner_member_id, \
         CASE e.status WHEN 'published' THEN 'listing_approved' ELSE 'listing_rejected' END, 'listing', e.listing_id, \
         CASE e.status WHEN 'published' THEN jsonb_strip_nulls(jsonb_build_object('visibility', e.visibility)) \
             ELSE jsonb_build_object('still_shown', coalesce((SELECT o.status = 'published' FROM member.listing_event o \
                 WHERE o.listing_id = e.listing_id AND o.version < e.version AND o.status IN ('published', 'paused', 'closed') \
                 ORDER BY o.version DESC LIMIT 1), false)) END \
     FROM member.listing_event e \
     JOIN member.listing_event prior \
         ON prior.listing_id = e.listing_id AND prior.version = e.version - 1 AND prior.status = 'in_review' \
     JOIN member.member_current m ON m.member_id = e.owner_member_id AND m.left_at IS NULL \
     AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
     WHERE e.status IN ('published', 'rejected') AND e.occurred_at > now() - interval '7 days' \
     ON CONFLICT DO NOTHING";

/// Tells a report's reporter its decision, and the listing's owner what a decision did (nothing for a dismissal, or a take-down of a listing closed already), from the report
/// decision events in the service's inbox (the outbox relay delivers them) alone: the reporter's notification id is the event's, the owner's one derived from it, so a
/// second look adds none. Neither names the other (no actor); a week back, and one who left or is synthetic hears nothing.
/// A listing with no owner who is still a member is its office's: the office's 대표 hears instead, or with none its
/// longest-standing 소속 공인중개사, never an 중개보조원 (owner 2026-12-02). A restriction holds the whole office and business, so
/// everyone in them hears of it.
const TELL_DECIDED_REPORTS: &str = "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
     SELECT told.notification_id, told.member_id, told.kind, 'listing', e.listing_id, jsonb_strip_nulls(told.detail) \
     FROM member.listing_report_event e \
     CROSS JOIN LATERAL (SELECT coalesce( \
             (SELECT o.member_id FROM member.member_current o WHERE o.member_id = e.owner_member_id AND o.left_at IS NULL), \
             (SELECT s.member_id FROM member.brokerage_membership_current s \
              JOIN member.member_current d ON d.member_id = s.member_id AND d.left_at IS NULL \
              WHERE s.brokerage_id = e.brokerage_id AND s.active AND s.role IN ('representative', 'broker') \
              ORDER BY s.role <> 'representative', (SELECT min(v.recorded_at) FROM member.brokerage_membership_version v \
                  WHERE v.brokerage_id = s.brokerage_id AND v.member_id = s.member_id), s.member_id LIMIT 1)) AS member_id) AS holder \
     CROSS JOIN LATERAL ( \
         SELECT e.event_id, e.reporter_member_id, 'listing_report_decided', jsonb_build_object('outcome', \
             CASE e.decision WHEN 'dismiss' THEN 'no_problem' \
                 WHEN 'take_down' THEN CASE WHEN e.listing_closed THEN 'taken_down' ELSE 'already_down' END ELSE 'acted' END) \
         UNION ALL SELECT md5(e.event_id::text || ':owner')::uuid, holder.member_id, \
             CASE e.decision WHEN 'take_down' THEN CASE WHEN e.listing_closed THEN 'listing_taken_down' END WHEN 'warn' THEN 'listing_warned' \
                 WHEN 'restrict' THEN 'posting_restricted' END, jsonb_build_object('reason', e.reason, 'until', e.restrict_until) \
         UNION ALL SELECT md5(e.event_id::text || ':' || held.member_id)::uuid, held.member_id, 'posting_restricted', \
             jsonb_build_object('reason', e.reason, 'until', e.restrict_until) \
             FROM (SELECT s.member_id FROM member.brokerage_membership_current s WHERE s.brokerage_id = e.brokerage_id AND s.active \
                 UNION SELECT b.member_id FROM member.business_membership_current b WHERE b.business_id = e.business_id AND b.active) AS held \
             WHERE e.decision = 'restrict' AND held.member_id IS DISTINCT FROM holder.member_id \
     ) AS told (notification_id, member_id, kind, detail) \
     JOIN member.member_current m ON m.member_id = told.member_id AND m.left_at IS NULL \
     AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
     WHERE told.kind IS NOT NULL AND e.occurred_at > now() - interval '7 days' \
     ON CONFLICT DO NOTHING";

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
                   'target_kind', n.target_kind, 'target_id', n.target_id, 'detail', n.detail, \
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

/// Tells the reporters and the listings' owners of report decisions ([`TELL_DECIDED_REPORTS`]); how many were told.
///
/// # Errors
/// The store cannot be read or written.
pub async fn tell_decided_reports(pool: &PgPool) -> sqlx::Result<u64> {
    Ok(sqlx::query(TELL_DECIDED_REPORTS)
        .execute(pool)
        .await?
        .rows_affected())
}

/// Looks for listing review and report news every [`LISTING_NEWS_EVERY`] while the service runs; a look that fails is
/// tried again at the next.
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
        match tell_decided_reports(&pool).await {
            Ok(0) => {}
            Ok(told) => tracing::info!(told, "reporters and owners told of report decisions"),
            Err(error) => tracing::warn!(%error, "report decisions were not read"),
        }
    }
}

/// A target id as the store keeps it: trimmed, 1 to 64 characters.
fn target_id(raw: &str) -> Option<&str> {
    let id = raw.trim();
    (!id.is_empty() && id.chars().count() <= 64).then_some(id)
}

/// What an interest's address names, or its refusal.
fn target<'a>(queries: &Queries, kind: &str, id: &'a str) -> Result<&'a str, Reason> {
    target_id(id)
        .filter(|_| queries.is_target_kind(kind))
        .ok_or(Reason::NoSuchTarget)
}

/// `GET /v1/members/me/interests` query.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct InterestsQuery {
    #[param(value_type = contract::TargetKind, inline, required = false)]
    target_kind: Option<String>,
}

/// 회원의 관심(찜) 목록, 최근 것부터. 대상은 종류와 id 만.
#[utoipa::path(
    get,
    path = "/v1/members/me/interests",
    operation_id = "interests",
    params(InterestsQuery),
    responses(
        (status = 200, description = "지금 두고 있는 관심.", body = [contract::Interest]),
        (status = 422, description = "그런 대상 종류가 없다."),
    )
)]
pub async fn interests(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Query(query): Query<InterestsQuery>,
) -> Answer {
    let kind = query.target_kind.as_deref();
    if kind.is_some_and(|kind| !state.queries.is_target_kind(kind)) {
        return Err(Reason::NoSuchKind.into());
    }
    Ok(Json(
        state
            .queries
            .interests(&state.pool, caller.member_id, kind)
            .await?,
    ))
}

/// 관심 두기. 이미 두고 있으면 그대로 답한다.
#[utoipa::path(
    put,
    path = "/v1/members/me/interests/{target_kind}/{target_id}",
    operation_id = "takeInterest",
    params(("target_kind" = inline(contract::TargetKind), Path), ("target_id" = String, Path, min_length = 1, max_length = 64)),
    responses(
        (status = 200, description = "이미 두고 있던 관심.", body = contract::Interest),
        (status = 201, description = "새로 둔 관심.", body = contract::Interest),
        (status = 404, description = "그런 대상 종류·id 가 없다."),
    )
)]
pub async fn take_interest(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path((target_kind, target_id)): Path<(String, String)>,
) -> Answer<(StatusCode, Json<Value>)> {
    let id = target(&state.queries, &target_kind, &target_id)?;
    let (new, interest) = state
        .queries
        .take_interest(&state.pool, caller.member_id, &target_kind, id)
        .await?;
    let status = if new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(interest)))
}

/// 관심 거두기. 두지 않았어도 같은 답.
#[utoipa::path(
    delete,
    path = "/v1/members/me/interests/{target_kind}/{target_id}",
    operation_id = "dropInterest",
    params(("target_kind" = inline(contract::TargetKind), Path), ("target_id" = String, Path, min_length = 1, max_length = 64)),
    responses(
        (status = 204, description = "관심을 두고 있지 않다."),
        (status = 404, description = "그런 대상 종류·id 가 없다."),
    )
)]
pub async fn drop_interest(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path((target_kind, target_id)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let id = target(&state.queries, &target_kind, &target_id)?;
    state
        .queries
        .drop_interest(&state.pool, caller.member_id, &target_kind, id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /v1/members/me/notifications` query.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NotificationsQuery {
    #[serde(default)]
    #[param(default = false, required = false)]
    unread_only: bool,
    #[param(value_type = i64, minimum = 1, maximum = 200, default = 50, required = false)]
    limit: Option<i64>,
}

/// 회원의 최근 1년 알림, 최근 것부터.
#[utoipa::path(
    get,
    path = "/v1/members/me/notifications",
    operation_id = "notifications",
    params(NotificationsQuery),
    responses(
        (status = 200, description = "알림.", body = [contract::Notification]),
    )
)]
pub async fn notifications(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Query(query): Query<NotificationsQuery>,
) -> Answer {
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    Ok(Json(
        state
            .queries
            .notifications(&state.pool, caller.member_id, query.unread_only, limit)
            .await?,
    ))
}

/// 안 읽은 알림 수 (배지).
#[utoipa::path(
    get,
    path = "/v1/members/me/notifications/unread",
    operation_id = "unreadNotifications",
    responses(
        (status = 200, description = "안 읽은 알림 수.", body = contract::UnreadNotifications),
    )
)]
pub async fn unread(State(state): State<AppState>, caller: Caller<Member>) -> Answer {
    let count = state.queries.unread(&state.pool, caller.member_id).await?;
    Ok(Json(json!({ "count": count })))
}

/// 알림 하나를 읽음으로. 이미 읽었어도 같은 답.
#[utoipa::path(
    post,
    path = "/v1/members/me/notifications/{notification_id}/read",
    operation_id = "readNotification",
    responses(
        (status = 204, description = "읽음이다."),
        (status = 404, description = "그 회원의 알림이 아니다."),
    )
)]
pub async fn read(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(notification_id): Path<Uuid>,
) -> Answer<StatusCode> {
    let mine = state
        .queries
        .read(&state.pool, caller.member_id, notification_id)
        .await?;
    if mine {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Reason::NoSuchNotification.into())
    }
}

/// `POST /v1/members/me/notifications/read` query.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReadAllQuery {
    #[param(value_type = contract::NotificationKind, inline, required = false)]
    kind: Option<String>,
}

/// 안 읽은 알림을 모두 읽음으로. kind 를 주면 그 종류만.
#[utoipa::path(
    post,
    path = "/v1/members/me/notifications/read",
    operation_id = "readAllNotifications",
    params(ReadAllQuery),
    responses(
        (status = 200, description = "이번에 읽음이 된 수.", body = contract::NotificationsMarked),
        (status = 422, description = "그런 알림 종류가 없다."),
    )
)]
pub async fn read_all(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Query(query): Query<ReadAllQuery>,
) -> Answer {
    let kind = query.kind.as_deref();
    let known = |kind| {
        state
            .queries
            .notification_kinds
            .iter()
            .any(|known| known == kind)
    };
    if kind.is_some_and(|kind| !known(kind)) {
        return Err(Reason::NoSuchKind.into());
    }
    let marked = state
        .queries
        .read_all(&state.pool, caller.member_id, kind)
        .await?;
    Ok(Json(json!({ "marked": marked })))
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
