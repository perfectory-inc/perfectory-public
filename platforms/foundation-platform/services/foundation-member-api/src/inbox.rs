//! A member's interests and notifications: what a product screen bookmarks and what it
//! tells a member. Both name their target by kind and id alone and a person by `member_id`, so no answer here
//! holds a person's values and none is audited.

use axum::{extract::State, http::StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Member, Path, Query};
use sqlx::{PgConnection, PgPool};
use std::time::Duration;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::{contract, conversation, deal, place, refusal::Reason, Answer, AppState, Queries};

/// An interest of `member.interest i`, in the contract's shape.
const INTEREST: &str =
    "jsonb_build_object('target_kind', i.target_kind, 'target_id', i.target_id, 'since', i.since)";

/// The interests `i` of `$1` in the target `$3` of kind `$2`: a parcel's by whatever number it had.
fn in_it() -> String {
    let parcel = place::same("i.target_id", "$3");
    format!("i.member_id = $1 AND i.target_kind = $2 AND CASE WHEN $2 = 'parcel' THEN {parcel} ELSE i.target_id = $3 END")
}

/// What the lists and the badge look back over: a notification is a year's news, and one of a conversation is theirs only
/// while they are of a side of it, one of an office's lead while they are of that office. The brokerage's are told of what their agents read as staff.
const NOTIFIED_WITHIN: &str = "n.recorded_at > now() - interval '365 days' AND CASE WHEN n.target_kind = 'conversation' \
     THEN EXISTS (SELECT FROM member.conversation c WHERE c.conversation_id = n.target_id::uuid \
         AND (c.holder_member_id = n.member_id OR (c.seeker_organization_id IS NULL AND c.seeker_member_id = n.member_id) \
              OR EXISTS (SELECT FROM member.membership_current m WHERE m.member_id = n.member_id \
                          AND m.organization_id IN (c.seeker_organization_id, c.holder_organization_id)))) \
     WHEN n.target_kind = 'deal_lead' THEN EXISTS (SELECT FROM member.deal_lead d JOIN member.membership_current m USING (organization_id) \
         WHERE d.lead_id = n.target_id::uuid AND m.member_id = n.member_id) ELSE true END";

/// Deletes the notifications [`NOTIFIED_WITHIN`] shows no one any more, read or not (the erasure run, every day).
pub const PAST: &str =
    "DELETE FROM member.notification WHERE recorded_at <= now() - interval '365 days'";

/// The badge counts no further: past 99 it reads "99+".
pub const UNREAD_COUNT_CAP: i64 = 1000;

/// How often the service looks for news of listings: a member hears of it this late at most.
pub const LISTING_NEWS_EVERY: Duration = Duration::from_secs(30);

/// News waiting longer than this is not being told: a look keeps failing, or another write has been open that long.
const LISTING_NEWS_LATE: Duration = Duration::from_secs(600);

/// Up to which transaction all have ended, and the one that may move the cursor there: a version numbered before it and
/// committed after a look would be passed over by one that read by time. Beside it, whether the cursor stands past every
/// number this server ever gave.
const ENDED: &str = "SELECT pg_snapshot_xmin(pg_current_snapshot())::text, \
     read_to > pg_snapshot_xmax(pg_current_snapshot()) FROM member.listing_news FOR UPDATE";

/// The news a look reads: past the cursor, and before the transaction `$1`.
macro_rules! since_the_last_look {
    () => {
        "e.written_tx >= (SELECT read_to FROM member.listing_news) AND e.written_tx < $1::xid8"
    };
}

/// Who hears of the listing of `e`: who answers for it now, never a 중개보조원.
macro_rules! who_holds_it {
    () => {
        "CROSS JOIN LATERAL (SELECT member.in_charge(e.organization_id, e.owner_member_id) AS member_id) AS holder "
    };
}

/// Tells who holds a listing ([`who_holds_it`]) that review just published or rejected its version. One who left or is
/// synthetic (`identity.synthetic_members`) hears nothing. It says which listing by its category and the end of its address. An approval says who may see the listing, a rejection whether an older
/// version is shown still and why it was, in the reviewer's own words.
const TELL_REVIEWED: &str = concat!(
    "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
     SELECT md5(e.listing_id || ':' || e.version)::uuid, holder.member_id, \
         CASE WHEN e.approved THEN 'listing_approved' ELSE 'listing_rejected' END, 'listing', e.listing_id::text, \
         jsonb_strip_nulls(jsonb_build_object('category', e.category, 'address', e.address, \
             'visibility', CASE WHEN e.approved THEN e.visibility END, 'told', e.reason, \
             'still_shown', CASE WHEN NOT e.approved THEN e.still_shown END)) \
     FROM listing.review_news e ",
    who_holds_it!(),
    "JOIN member.member_current m ON m.member_id = holder.member_id AND m.left_at IS NULL \
     AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
     WHERE ",
    since_the_last_look!(),
    " ON CONFLICT DO NOTHING"
);

/// Tells a report's reporter its decision, and who holds the listing ([`who_holds_it`]) what a decision did (nothing for a
/// dismissal, or a take-down of a listing closed already). Neither names the other (no actor); one who left or is
/// synthetic hears nothing. A restriction holds the whole organization, so everyone in it hears of it.
const TELL_DECIDED_REPORTS: &str = concat!(
    "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
     SELECT told.notification_id, told.member_id, told.kind, 'listing', e.listing_id::text, \
         jsonb_strip_nulls(told.detail || jsonb_build_object('category', e.category, 'address', e.address)) \
     FROM listing.report_news e ",
    who_holds_it!(),
    "CROSS JOIN LATERAL ( \
         SELECT md5(e.report_id || ':reporter')::uuid, e.reporter_member_id, 'listing_report_decided', jsonb_build_object('outcome', \
             CASE e.decision WHEN 'dismiss' THEN 'no_problem' \
                 WHEN 'take_down' THEN CASE WHEN e.listing_closed THEN 'taken_down' ELSE 'already_down' END ELSE 'acted' END) \
         UNION ALL SELECT md5(e.report_id || ':owner')::uuid, holder.member_id, \
             CASE e.decision WHEN 'take_down' THEN CASE WHEN e.listing_closed THEN 'listing_taken_down' END WHEN 'warn' THEN 'listing_warned' \
                 WHEN 'restrict' THEN 'posting_restricted' END, CASE e.decision WHEN 'restrict' \
                 THEN jsonb_build_object('reasons', e.reasons, 'told', e.told, 'until', e.restrict_until) ELSE jsonb_build_object('reason', e.reason) END \
         UNION ALL SELECT md5(e.report_id || ':' || held.member_id)::uuid, held.member_id, 'posting_restricted', \
             jsonb_build_object('reasons', e.reasons, 'told', e.told, 'until', e.restrict_until) \
             FROM member.membership_current held \
             WHERE held.organization_id = e.organization_id AND e.decision = 'restrict' \
             AND held.member_id IS DISTINCT FROM holder.member_id \
     ) AS told (notification_id, member_id, kind, detail) \
     JOIN member.member_current m ON m.member_id = told.member_id AND m.left_at IS NULL \
     AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
     WHERE told.kind IS NOT NULL AND ",
    since_the_last_look!(),
    " ON CONFLICT DO NOTHING"
);

/// Tells who answers for an owner's listing ([`who_holds_it`]) that the brokerage has it now, or that it is theirs again and
/// whether it is shown, waits for a review, or is closed as the brokerage left it. A contract written again is no news.
const TELL_ENTRUSTED: &str = concat!(
    "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
     SELECT md5(e.listing_id || ':' || e.version)::uuid, holder.member_id, \
         CASE WHEN e.given_back THEN 'listing_given_back' ELSE 'listing_entrusted' END, 'listing', e.listing_id::text, \
         jsonb_strip_nulls(jsonb_build_object('category', e.category, 'address', e.address, \
             'still_shown', CASE WHEN e.given_back THEN e.shown END, \
             'in_review', CASE WHEN e.given_back AND e.in_review THEN true END)) \
     FROM listing.entrust_news e ",
    who_holds_it!(),
    "JOIN member.member_current m ON m.member_id = holder.member_id AND m.left_at IS NULL \
     AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
     WHERE ",
    since_the_last_look!(),
    " ON CONFLICT DO NOTHING"
);

/// Tells everyone in the brokerage that an office proposed a listing for a request it still has, once while they have not
/// read it.
const TELL_PROPOSED: &str = concat!(
    "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
     SELECT DISTINCT ON (m.member_id, d.request_id) md5(e.lead_id || ':' || e.listing_id || ':' || m.member_id)::uuid, m.member_id, \
         'deal_proposed', 'deal_request', d.request_id::text \
     FROM listing.proposed e JOIN member.deal_lead d USING (lead_id) JOIN member.deal_request r USING (request_id) \
     JOIN member.deal_notice n ON n.version = r.notice_version JOIN member.deal_brokerage b ON b.organization_id = n.organization_id \
     JOIN member.membership_current m ON m.organization_id = b.organization_id \
     WHERE r.status <> 'ended' AND NOT EXISTS (SELECT FROM member.notification had WHERE had.member_id = m.member_id \
         AND had.kind = 'deal_proposed' AND had.target_id = d.request_id::text AND had.read_at IS NULL) AND ",
    since_the_last_look!(),
    " ORDER BY m.member_id, d.request_id, e.lead_id, e.listing_id ON CONFLICT DO NOTHING"
);

/// Tells whom a listing is asked of whether it is offered still, and that it is shown no more as nobody answered: who
/// answers for an owner's listing ([`who_holds_it`]) each of theirs, everyone in an office how many of its own that day.
const TELL_ASKED: &str = concat!(
    "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
     SELECT md5(told.target_id || ':' || told.said || ':' || told.at || ':' || told.member_id)::uuid, told.member_id, \
         'listing_' || told.said, told.target_kind, told.target_id, told.detail FROM ( \
         SELECT holder.member_id, e.said, e.said_at::text AS at, 'listing' AS target_kind, e.listing_id::text AS target_id, \
             jsonb_strip_nulls(jsonb_build_object('category', e.category, 'address', e.address)) AS detail \
         FROM listing.validity_news e ",
    who_holds_it!(),
    "WHERE e.organization_kind IS DISTINCT FROM 'brokerage' AND ",
    since_the_last_look!(),
    " UNION ALL \
         SELECT held.member_id, e.said, max(e.said_at)::text, 'brokerage', e.organization_id::text, jsonb_build_object('count', count(*)) \
         FROM listing.validity_news e JOIN member.membership_current held USING (organization_id) \
         WHERE e.organization_kind = 'brokerage' AND ",
    since_the_last_look!(),
    " GROUP BY held.member_id, e.said, e.organization_id) told \
     JOIN member.member_current m ON m.member_id = told.member_id AND m.left_at IS NULL \
     AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
     ON CONFLICT DO NOTHING"
);

/// Tells who answers for a listing ([`who_holds_it`]) that staff took it down, and why in their words, or brought it back.
const TELL_REMOVED: &str = concat!(
    "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
     SELECT md5(e.listing_id || ':' || e.version)::uuid, holder.member_id, \
         CASE WHEN e.restored THEN 'listing_restored' ELSE 'listing_removed' END, 'listing', e.listing_id::text, \
         jsonb_strip_nulls(jsonb_build_object('category', e.category, 'address', e.address, 'told', e.reason, \
             'still_shown', CASE WHEN e.restored THEN e.shown END, \
             'in_review', CASE WHEN e.restored AND NOT e.shown AND e.in_review THEN true END)) \
     FROM listing.removal_news e ",
    who_holds_it!(),
    "JOIN member.member_current m ON m.member_id = holder.member_id AND m.left_at IS NULL \
     AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
     WHERE ",
    since_the_last_look!(),
    " ON CONFLICT DO NOTHING"
);

/// Tells everyone a restriction held ([`TELL_DECIDED_REPORTS`]) that staff lifted it: once, however many were lifted
/// together.
const TELL_LIFTED: &str = concat!(
    "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
     SELECT md5(e.listing_id || ':lifted:' || e.written_tx || ':' || m.member_id)::uuid, m.member_id, \
         'posting_restriction_lifted', 'listing', e.listing_id::text, \
         jsonb_strip_nulls(jsonb_build_object('category', e.category, 'address', e.address)) \
     FROM listing.lifted_news e ",
    who_holds_it!(),
    "JOIN member.member_current m ON m.left_at IS NULL AND (m.member_id = holder.member_id \
         OR m.member_id IN (SELECT held.member_id FROM member.membership_current held WHERE held.organization_id = e.organization_id)) \
     AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
     WHERE ",
    since_the_last_look!(),
    " ON CONFLICT DO NOTHING"
);

/// How many seconds the oldest news not told yet has waited.
const WAITING: &str = "SELECT extract(epoch FROM now() - min(e.at))::bigint FROM ( \
     SELECT written_tx, recorded_at AS at FROM listing.review_news UNION ALL \
     SELECT written_tx, recorded_at FROM listing.entrust_news UNION ALL \
     SELECT written_tx, proposed_at FROM listing.proposed UNION ALL \
     SELECT written_tx, said_at FROM listing.validity_news UNION ALL \
     SELECT written_tx, recorded_at FROM listing.removal_news UNION ALL \
     SELECT written_tx, undone_at FROM listing.lifted_news UNION ALL \
     SELECT written_tx, decided_at FROM listing.report_news) e \
     WHERE e.written_tx >= (SELECT read_to FROM member.listing_news)";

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
        let parcel = place::now("k.target_id");
        sqlx::query_scalar(&format!(
            "SELECT COALESCE(jsonb_agg({INTEREST} ORDER BY i.since DESC, i.target_kind, i.target_id), '[]'::jsonb) \
             FROM (SELECT target_kind, CASE WHEN target_kind = 'parcel' THEN {parcel} ELSE target_id END AS target_id, \
                          max(since) AS since FROM member.interest k \
                    WHERE member_id = $1 AND active AND ($2::text IS NULL OR target_kind = $2) GROUP BY 1, 2) i"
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
        let target_id = standing_at(&mut tx, target_kind, target_id).await?;
        let in_it = in_it();
        let (last, held): (i32, bool) = sqlx::query_as(&format!(
            "SELECT coalesce(max(i.version) FILTER (WHERE i.target_id = $3), 0), coalesce(bool_or(i.active), false) \
             FROM member.interest i WHERE {in_it}"
        ))
        .bind(member_id)
        .bind(target_kind)
        .bind(&target_id)
        .fetch_one(&mut *tx)
        .await?;
        let new = !held;
        if new {
            // Two takes at once write the same version: the second adds nothing.
            sqlx::query(
                "INSERT INTO member.interest_version (member_id, target_kind, target_id, version, active) \
                 VALUES ($1, $2, $3, $4, true) ON CONFLICT DO NOTHING",
            )
            .bind(member_id)
            .bind(target_kind)
            .bind(&target_id)
            .bind(last + 1)
            .execute(&mut *tx)
            .await?;
        }
        let interest = sqlx::query_scalar(&format!(
            "SELECT {INTEREST} FROM (SELECT $2 AS target_kind, $3 AS target_id, max(i.since) AS since \
                                       FROM member.interest i WHERE {in_it} AND i.active) i"
        ))
        .bind(member_id)
        .bind(target_kind)
        .bind(&target_id)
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
        let in_it = in_it();
        sqlx::query(&format!(
            "INSERT INTO member.interest_version (member_id, target_kind, target_id, version, active) \
             SELECT i.member_id, i.target_kind, i.target_id, i.version + 1, false FROM member.interest i \
             WHERE {in_it} AND i.active ON CONFLICT DO NOTHING"
        ))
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
                   'read_at', n.read_at, 'created_at', n.recorded_at) AS notification, n.recorded_at, n.notification_id \
                   FROM member.notification n \
                   WHERE n.member_id = $1 AND {NOTIFIED_WITHIN} AND (NOT $2 OR n.read_at IS NULL) \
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
             AND n.read_at IS NULL LIMIT $2) s"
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
            "WITH marked AS (UPDATE member.notification SET read_at = now() \
                 WHERE notification_id = $1 AND member_id = $2 AND read_at IS NULL) \
             SELECT EXISTS (SELECT FROM member.notification WHERE notification_id = $1 AND member_id = $2)",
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
    ) -> sqlx::Result<u64> {
        let marked = sqlx::query(
            "UPDATE member.notification SET read_at = now() \
             WHERE member_id = $1 AND read_at IS NULL AND ($2::text IS NULL OR kind = $2)",
        )
        .bind(member_id)
        .bind(kind)
        .execute(pool)
        .await?
        .rows_affected();
        Ok(marked)
    }
}

/// Where the target `target_id` is now: a parcel's under the number it was found to be, any other's as it is named.
async fn standing_at(
    reads: &mut PgConnection,
    target_kind: &str,
    target_id: &str,
) -> sqlx::Result<String> {
    if target_kind != "parcel" {
        return Ok(target_id.to_owned());
    }
    sqlx::query_scalar(&format!("SELECT {}", place::now("$1")))
        .bind(target_id)
        .fetch_one(reads)
        .await
}

/// Tells whom the news of listings since the last look concerns, and moves the cursor past it; how many were told.
///
/// The reviews ([`TELL_REVIEWED`]), the decisions on reports ([`TELL_DECIDED_REPORTS`]), what the brokerage took or gave
/// back ([`TELL_ENTRUSTED`]), what offices proposed to it ([`TELL_PROPOSED`]), which are asked of ([`TELL_ASKED`]),
/// which staff took down or brought back ([`TELL_REMOVED`]), and which restriction they lifted ([`TELL_LIFTED`]).
///
/// # Errors
/// The store cannot be read or written: the next look reads the same news. Or the cursor is another server's: one the
/// store moved to counts its transactions anew, and until it counts past the cursor every news would be passed over.
pub async fn tell_listing_news(pool: &PgPool) -> sqlx::Result<u64> {
    let mut tx = pool.begin().await?;
    let (ended, of_another): (String, bool) = sqlx::query_as(ENDED).fetch_one(&mut *tx).await?;
    if of_another {
        return Err(sqlx::Error::Protocol(
            "member.listing_news.read_to is past this server's transactions: the store moved, set it anew".to_owned(),
        ));
    }
    let mut told = 0;
    for tell in [
        TELL_REVIEWED,
        TELL_DECIDED_REPORTS,
        TELL_ENTRUSTED,
        TELL_PROPOSED,
        TELL_ASKED,
        TELL_REMOVED,
        TELL_LIFTED,
    ] {
        let done = sqlx::query(tell).bind(&ended).execute(&mut *tx).await?;
        told += done.rows_affected();
    }
    sqlx::query(
        "UPDATE member.listing_news SET read_to = greatest(read_to, $1::xid8), read_at = now()",
    )
    .bind(&ended)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(told)
}

/// Tells the news of listings every [`LISTING_NEWS_EVERY`] while the service runs; a look that fails is tried again at
/// the next, and news that has waited [`LISTING_NEWS_LATE`] is said in an ERROR line, which the alarm counts.
pub async fn follow_listing_news(pool: PgPool) {
    let mut every = tokio::time::interval(LISTING_NEWS_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        match tell_listing_news(&pool).await {
            Ok(0) => {}
            Ok(told) => tracing::info!(told, "members told of reviews and report decisions"),
            Err(error) => tracing::warn!(%error, "the news of listings was not read"),
        }
        let waiting = sqlx::query_scalar::<_, Option<i64>>(WAITING)
            .fetch_one(&pool)
            .await;
        if let Ok(Some(seconds)) = waiting {
            if u64::try_from(seconds).is_ok_and(|seconds| seconds > LISTING_NEWS_LATE.as_secs()) {
                tracing::error!(seconds, "the news of listings is not reaching the members");
            }
        }
    }
}

/// A target id as the store keeps it: trimmed, 1 to 64 characters.
fn target_id(raw: &str) -> Option<&str> {
    let id = raw.trim();
    (!id.is_empty() && id.chars().count() <= 64).then_some(id)
}

/// Whether `id` is a PNU. A parcel is followed by its `place_id`: its PNU changes with its district or its lot.
fn is_pnu(id: &str) -> bool {
    id.len() == 19 && id.bytes().all(|byte| byte.is_ascii_digit())
}

/// What an interest's address names, or its refusal.
fn target<'a>(queries: &Queries, kind: &str, id: &'a str) -> Result<&'a str, Reason> {
    target_id(id)
        .filter(|id| queries.is_target_kind(kind) && !(kind == "parcel" && is_pnu(id)))
        .ok_or(Reason::NoSuchTarget)
}

/// `GET /v1/me/interests` query.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct InterestsQuery {
    #[param(value_type = contract::TargetKind, inline, required = false)]
    target_kind: Option<String>,
}

/// 회원의 관심(찜) 목록, 최근 것부터. 대상은 종류와 id 만.
#[utoipa::path(
    get,
    path = "/v1/me/interests",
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
    path = "/v1/me/interests/{target_kind}/{target_id}",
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
    path = "/v1/me/interests/{target_kind}/{target_id}",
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

/// `GET /v1/me/notifications` query.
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
    path = "/v1/me/notifications",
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

/// 안 읽은 알림 수, 연락에서 기다리는 것의 수, 사무소가 받은 새 의뢰의 수 (배지 셋).
#[utoipa::path(
    get,
    path = "/v1/me/notifications/unread",
    operation_id = "unreadNotifications",
    responses(
        (status = 200, description = "세 수.", body = contract::UnreadNotifications),
    )
)]
pub async fn unread(State(state): State<AppState>, caller: Caller<Member>) -> Answer {
    Ok(Json(badges(&state, caller.member_id).await?))
}

/// `member_id`'s three badges (`UnreadNotifications`).
///
/// # Errors
/// The store cannot be read.
pub async fn badges(state: &AppState, member_id: Uuid) -> sqlx::Result<Value> {
    let count = state.queries.unread(&state.pool, member_id).await?;
    let contacts = conversation::store::waiting(&state.pool, member_id).await?;
    let leads = deal::office::unread(&state.pool, member_id).await?;
    Ok(json!({ "count": count, "contacts": contacts, "deal_leads": leads }))
}

/// 알림 하나를 읽음으로. 이미 읽었어도 같은 답.
#[utoipa::path(
    post,
    path = "/v1/me/notifications/{notification_id}/read",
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

/// `POST /v1/me/notifications/read` query.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReadAllQuery {
    #[param(value_type = contract::NotificationKind, inline, required = false)]
    kind: Option<String>,
}

/// 안 읽은 알림을 모두 읽음으로. kind 를 주면 그 종류만.
#[utoipa::path(
    post,
    path = "/v1/me/notifications/read",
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

    #[test]
    fn a_parcel_is_followed_by_its_place_not_its_pnu() -> anyhow::Result<()> {
        let queries = crate::Queries::from_contract(&crate::schema()?)?;
        assert!(super::target(&queries, "parcel", "9999999999999999999").is_err());
        assert!(super::target(&queries, "parcel", "place-synthetic-1").is_ok());
        assert!(super::target(&queries, "listing", "9999999999999999999").is_ok());
        Ok(())
    }
}
