//! The store of requests: each one row as it stands now, its steps beside it, and the listings sent for it.
//!
//! Whoever writes a member's request locks the member first ([`lock`]), so a request, a consent taken back, a suspension,
//! a leaving and an agent's step come one after another.

use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{types::Json, FromRow, PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    assignee::DealAssignee,
    notice::{DealNoticeWords, FILLED},
    Actor, Again, Card, Conditions, DealContract, EndReason, HandledBy, Purpose, Said, Side,
    Status, Words,
};
pub(crate) use crate::erasure::lock;
use crate::{
    audit, conversation,
    organization::{self, notice::BrokerageNotice},
};

/// How many owners' numbers an agent may be given in a day: past what a person calls.
pub const SELLERS_A_DAY: i64 = 300;

/// A listing's [`Card`], of `listing.offer f`.
pub(super) const CARD: &str = "f.handled_by, f.visibility <> 'public' AS not_public, f.category, f.price_krw::bigint AS price_krw, \
     f.area_m2 AS land_area_m2, f.floor_area_m2 AS building_area_m2, f.address, f.photo, f.hoists";

/// 의뢰하기 전에 회원이 보는 것.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct DealNotice {
    /// 판. 의뢰할 때 `notice_version` 으로 그대로 보낸다. 요율, 중개법인, 화면의 문구 가운데 하나라도 바뀌면 새 판이다.
    pub version: i32,
    /// 요율: 거래금액의 몇 퍼센트인가.
    pub fee_percent: f64,
    /// 의뢰를 받는 중개법인.
    pub brokerage: BrokerageNotice,
    /// 물어본 매물의 파는 분이 이 중개법인의 연락을 받지 않는다. 화면은 중개 맡기기를 고를 수 없게 하고 직접 연락하기만 보인다.
    pub direct_only: bool,
    /// 화면에 보일 글: 중개보수의 조건과 누가 이름과 연락처를 보는지. 화면은 옮기기만 한다.
    pub words: DealNoticeWords,
    /// The third-party terms in force, which list that brokerage.
    #[serde(skip)]
    #[schema(ignore)]
    pub terms_id: String,
}

/// The notice in force, for `listing_id` when one is asked of, while its brokerage is open and the third-party terms in force list it: with none no request is
/// taken.
///
/// # Errors
/// The store cannot be read.
pub async fn notice(
    reads: &mut PgConnection,
    listing_id: Option<Uuid>,
) -> sqlx::Result<Option<DealNotice>> {
    let newest: Option<(i32, f64, Uuid, String, Json<DealNoticeWords>)> = sqlx::query_as(&format!(
        "SELECT version, n.fee_percent::float8, organization_id, b.terms_id, {FILLED} \
         FROM member.deal_recipient b JOIN member.deal_notice n USING (version, organization_id) \
         JOIN member.organization_open USING (organization_id)",
    ))
    .fetch_optional(&mut *reads)
    .await?;
    let Some((version, fee_percent, organization_id, terms_id, Json(words))) = newest else {
        return Ok(None);
    };
    let direct_only = match listing_id {
        Some(listing_id) => direct_only(reads, listing_id).await?,
        None => false,
    };
    let brokerage = organization::notice::notice(reads, organization_id).await?;
    Ok(brokerage.map(|brokerage| DealNotice {
        version,
        fee_percent,
        brokerage,
        direct_only,
        words,
        terms_id,
    }))
}

/// Whether who lists `listing_id` takes nothing from the brokerage that takes requests, only from buyers themselves.
///
/// # Errors
/// The store cannot be read.
pub async fn direct_only(reads: &mut PgConnection, listing_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT FROM listing.direct_only WHERE listing_id = $1)")
        .bind(listing_id)
        .fetch_one(reads)
        .await
}

/// Whether an agent could call `member_id`: verified with a phone, or a synthetic member, whom no one calls.
///
/// # Errors
/// The store cannot be read.
pub async fn callable(reads: &mut PgConnection, member_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = $1) OR ( \
             EXISTS (SELECT FROM member.identity_verification v WHERE v.member_id = $1) \
             AND EXISTS (SELECT FROM member.member m JOIN member.contact_current c USING (contact_id) \
                 WHERE m.member_id = $1 AND c.phone IS NOT NULL))",
    )
    .bind(member_id)
    .fetch_one(reads)
    .await
}

/// A request as it stands now.
#[derive(Debug, FromRow)]
pub struct Row {
    /// Its id.
    pub request_id: Uuid,
    /// What people call it by.
    pub number: i64,
    /// Whose.
    pub member_id: Uuid,
    /// The number of its newest step: what staff name.
    pub version: i32,
    /// The number of the step that says what is asked for: what its member names.
    pub asked_version: i32,
    /// What it is for.
    pub purpose: Purpose,
    /// On what conditions.
    pub conditions: Json<Conditions>,
    /// The listing it sells.
    pub listing_id: Option<Uuid>,
    /// Where it stands.
    pub status: Status,
    /// Why it ended.
    pub end_reason: Option<EndReason>,
    /// The fee its member read.
    pub fee_percent: f64,
    /// Why its member must agree again, if they must.
    pub again: Option<Again>,
    /// Whether its member took back a consent since, whatever they agreed to after.
    pub taken_back: bool,
    /// Its member's conversation with the agents.
    pub conversation_id: Uuid,
    /// The staff member whose it is.
    pub assigned_to: Option<String>,
    /// The day its agent means to be in touch.
    pub next_contact_on: Option<NaiveDate>,
    /// The day the balance of its signed sale is due.
    pub settle_on: Option<NaiveDate>,
    /// The contract the listing it sells is under, or was under last.
    pub contract: Option<Json<DealContract>>,
    /// The version of that listing.
    pub listing_version: Option<i32>,
    /// How many listings its member has not seen.
    pub new_listings: i64,
    /// How many offices were told of it.
    pub offices_told: i64,
    /// Whether its member is suspended.
    pub suspended: bool,
    /// Since when its member is asked whether they still look.
    pub asked_at: Option<DateTime<Utc>>,
    /// Whether it rests, as they did not answer.
    pub resting: bool,
    /// When it was asked.
    pub created_at: DateTime<Utc>,
    /// When it ended.
    pub ended_at: Option<DateTime<Utc>>,
    words_step_id: Uuid,
    words: Option<Vec<u8>>,
}

impl Row {
    /// What the member told the agent, sealed.
    #[must_use]
    pub fn words(&self) -> Words {
        Words {
            step_id: self.words_step_id,
            sealed: self.words.clone(),
        }
    }

    /// Whether it is open.
    #[must_use]
    pub fn open(&self) -> bool {
        self.status != Status::Ended
    }

    /// Whether its agent may work on it: one that rests is its member's alone.
    #[must_use]
    pub fn at_work(&self) -> bool {
        self.open() && !self.resting
    }

    /// Why it waits for its member to agree again: an ended one waits for nothing.
    #[must_use]
    pub fn must_agree_again(&self) -> Option<Again> {
        self.again.filter(|_| self.open())
    }

    /// Whether what its member told and gave may be read: it is given to whom, and for what, they agreed.
    #[must_use]
    pub const fn disclosed(&self) -> bool {
        self.again.is_none() && !self.taken_back
    }
}

/// The columns of a [`Row`]. A member who left has none: their requests ended with them, and a restored store may not know.
const ROW: &str = "SELECT r.request_id, r.number, r.member_id, r.version, said.version AS asked_version, r.purpose, r.conditions, \
     r.listing_id, r.status, r.end_reason, n.fee_percent::float8 AS fee_percent, (SELECT a.why FROM member.deal_again a WHERE a.request_id = r.request_id) AS again, \
     EXISTS (SELECT FROM member.deal_taken_back b WHERE b.request_id = r.request_id) AS taken_back, r.assigned_to, r.next_contact_on, \
     CASE WHEN r.status = 'settling' THEN r.settle_on END AS settle_on, \
     (SELECT jsonb_build_object('starts_on', e.starts_on, 'ends_on', e.ends_on) FROM listing.entrusted e \
       WHERE e.request_id = r.request_id AND e.listing_id = r.listing_id) AS contract, \
     (SELECT l.version FROM listing.listing_of l WHERE l.listing_id = r.listing_id) AS listing_version, \
     talk.conversation_id, \
     (SELECT count(*) FROM member.deal_offer o JOIN listing.offer f USING (listing_id) \
       WHERE o.request_id = r.request_id AND o.sent AND o.seen_at IS NULL AND r.status <> 'ended') AS new_listings, \
     (SELECT count(*) FROM member.deal_lead t WHERE t.request_id = r.request_id) AS offices_told, \
     coalesce(m.suspended_until > now(), false) AS suspended, r.asked_at, \
     r.status <> 'ended' AND coalesce(r.lapses_on < listing.today(), false) AS resting, r.created_at, r.ended_at, \
     said.step_id AS words_step_id, said.words \
     FROM member.deal_request r JOIN member.deal_notice n ON n.version = r.notice_version \
     JOIN member.member m ON m.member_id = r.member_id AND m.left_at IS NULL \
     JOIN member.conversation talk ON talk.request_id = r.request_id \
     CROSS JOIN LATERAL (SELECT s.version, s.step_id, s.words FROM member.deal_request_step s \
         WHERE s.request_id = r.request_id AND s.kind IN ('asked', 'changed') ORDER BY s.version DESC LIMIT 1) said";

/// The request `request_id`.
///
/// # Errors
/// The store cannot be read.
pub async fn one(reads: &mut PgConnection, request_id: Uuid) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(&format!("{ROW} WHERE r.request_id = $1"))
        .bind(request_id)
        .fetch_optional(reads)
        .await
}

/// The request `request_id` with its member locked, to write.
///
/// # Errors
/// The store cannot be read.
pub async fn one_to_write(tx: &mut PgConnection, request_id: Uuid) -> sqlx::Result<Option<Row>> {
    let whose: Option<Uuid> =
        sqlx::query_scalar("SELECT member_id FROM member.deal_request WHERE request_id = $1")
            .bind(request_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(member_id) = whose else {
        return Ok(None);
    };
    lock(tx, member_id).await?;
    one(tx, request_id).await
}

/// `member_id`'s requests before `after`, newest first.
///
/// # Errors
/// The store cannot be read.
pub async fn of_member(
    reads: &mut PgConnection,
    member_id: Uuid,
    after: Option<Uuid>,
    most: i64,
) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(&format!(
        "{ROW} WHERE r.member_id = $1 AND ($2::uuid IS NULL OR r.request_id < $2) ORDER BY r.request_id DESC LIMIT $3"
    ))
    .bind(member_id)
    .bind(after)
    .bind(most)
    .fetch_all(reads)
    .await
}

/// The request `member_id` made, or left another listing to, with `idempotency_key`.
///
/// # Errors
/// The store cannot be read.
pub async fn asked(
    reads: &mut PgConnection,
    member_id: Uuid,
    idempotency_key: Uuid,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT r.request_id FROM member.deal_request r WHERE r.member_id = $1 AND (r.idempotency_key = $2 OR EXISTS ( \
             SELECT FROM member.deal_request_step s WHERE s.request_id = r.request_id AND s.idempotency_key = $2))",
    )
    .bind(member_id)
    .bind(idempotency_key)
    .fetch_optional(reads)
    .await
}

/// The newest request of `member_id` that still looks for a place to buy.
///
/// # Errors
/// The store cannot be read.
pub async fn newest_looking(
    reads: &mut PgConnection,
    member_id: Uuid,
) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(&format!(
        "{ROW} WHERE r.member_id = $1 AND r.side = 'buy' AND r.status IN ('received', 'working') ORDER BY r.request_id DESC LIMIT 1"
    ))
    .bind(member_id)
    .fetch_optional(reads)
    .await
}

/// A listing as someone of its business may have it sold.
#[derive(Clone, Copy, Debug, FromRow)]
pub struct ToEntrust {
    /// Whether it is for sale.
    pub for_sale: bool,
    /// Whether it is out, and its business open.
    pub published: bool,
}

/// `listing_id`, when `member_id` may have it sold for them.
///
/// # Errors
/// The store cannot be read.
pub async fn to_entrust(
    reads: &mut PgConnection,
    member_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<Option<ToEntrust>> {
    sqlx::query_as(
        "SELECT coalesce(for_sale, false) AS for_sale, published FROM listing.to_entrust WHERE listing_id = $1 AND member_id = $2",
    )
    .bind(listing_id)
    .bind(member_id)
    .fetch_optional(reads)
    .await
}

/// The open request that sells `listing_id` and whose it is, held until the transaction ends: no other begins meanwhile.
///
/// # Errors
/// The store cannot be read.
pub async fn sold_by(
    tx: &mut PgConnection,
    listing_id: Uuid,
) -> sqlx::Result<Option<(Uuid, Uuid)>> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('deal_sells:' || $1::text, 0))")
        .bind(listing_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query_as(
        "SELECT request_id, member_id FROM member.deal_request WHERE listing_id = $1 AND status <> 'ended'",
    )
    .bind(listing_id)
    .fetch_optional(tx)
    .await
}

/// What a member asks for.
#[derive(Debug)]
pub struct Asked<'a> {
    /// What it is for.
    pub purpose: Purpose,
    /// On what conditions.
    pub conditions: &'a Conditions,
    /// The listing it sells.
    pub listing_id: Option<Uuid>,
    /// Whether it is begun to leave a listing, not theirs, to the brokerage.
    pub leaves_one: bool,
    /// What they tell the agent.
    pub words: &'a Words,
}

/// Keeps `member_id`'s new request, which goes to the agent who has another of theirs: its id. `agreed` is the notice and
/// the terms they agreed to.
///
/// # Errors
/// The store cannot be written.
pub async fn ask(
    tx: &mut PgConnection,
    member_id: Uuid,
    asked: &Asked<'_>,
    agreed: (i32, &str),
    idempotency_key: Uuid,
) -> sqlx::Result<Uuid> {
    let agent: Option<String> = sqlx::query_scalar(
        "SELECT assigned_to FROM member.deal_request \
         WHERE member_id = $1 AND status <> 'ended' AND assigned_to IS NOT NULL ORDER BY worked_at DESC LIMIT 1",
    )
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await?;
    let request_id = Uuid::now_v7();
    let mut detail = json!({ "purpose": asked.purpose, "conditions": asked.conditions });
    // One begun to leave a listing to the brokerage was agreed to by that listing's words: the answer keeps them.
    if !asked.leaves_one {
        detail["notice_version"] = json!(agreed.0);
        detail["terms_id"] = json!(agreed.1);
    }
    sqlx::query(
        "INSERT INTO member.deal_request \
             (request_id, member_id, version, purpose, conditions, status, notice_version, terms_id, idempotency_key, listing_id) \
         VALUES ($1, $2, 1, $3, $4, 'received', $5, $6, $7, $8)",
    )
    .bind(request_id)
    .bind(member_id)
    .bind(asked.purpose)
    .bind(Json(asked.conditions))
    .bind(agreed.0)
    .bind(agreed.1)
    .bind(idempotency_key)
    .bind(asked.listing_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO member.deal_request_step (request_id, version, step_id, kind, actor, detail, words) \
         VALUES ($1, 1, $2, 'asked', 'member', $3, $4)",
    )
    .bind(request_id)
    .bind(asked.words.step_id)
    .bind(detail)
    .bind(&asked.words.sealed)
    .execute(&mut *tx)
    .await?;
    conversation::store::begin_for_request(tx, member_id, request_id).await?;
    if let Some(agent) = agent {
        assign(tx, member_id, &agent, Actor::System, None).await?;
    }
    Ok(request_id)
}

/// Changes what `request_id` asks for, but not the listing it sells.
///
/// # Errors
/// The store cannot be written.
pub async fn change(
    tx: &mut PgConnection,
    request_id: Uuid,
    asked: &Asked<'_>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.deal_request SET purpose = $2, conditions = $3 WHERE request_id = $1",
    )
    .bind(request_id)
    .bind(asked.purpose)
    .bind(Json(asked.conditions))
    .execute(&mut *tx)
    .await?;
    let step = Step {
        detail: json!({ "purpose": asked.purpose, "conditions": asked.conditions }),
        words: Some(asked.words),
        ..Step::of("changed", Actor::Member)
    };
    record(tx, request_id, &step).await
}

/// Gives `request_id` to the brokerage that takes requests now, whose notice and terms its member `agreed` to.
///
/// # Errors
/// The store cannot be written.
pub async fn agree(
    tx: &mut PgConnection,
    request_id: Uuid,
    agreed: (i32, &str),
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.deal_request SET notice_version = $2, terms_id = $3 WHERE request_id = $1",
    )
    .bind(request_id)
    .bind(agreed.0)
    .bind(agreed.1)
    .execute(&mut *tx)
    .await?;
    let step = Step {
        detail: json!({ "notice_version": agreed.0, "terms_id": agreed.1 }),
        ..Step::of("agreed", Actor::Member)
    };
    conversation::store::hand_over(tx, request_id).await?;
    record(tx, request_id, &step).await
}

/// One thing that happened to a request.
#[derive(Debug)]
pub struct Step<'a> {
    /// What, of the table's kinds.
    pub kind: &'static str,
    /// By whom.
    pub actor: Actor<'a>,
    /// The listing it is about.
    pub listing_id: Option<Uuid>,
    /// Its particulars.
    pub detail: Value,
    /// What was written with it.
    pub words: Option<&'a Words>,
    /// The key it was asked with, once a request.
    pub idempotency_key: Option<Uuid>,
}

impl<'a> Step<'a> {
    /// A step of `kind` by `actor`, with nothing more to it.
    #[must_use]
    pub fn of(kind: &'static str, actor: Actor<'a>) -> Self {
        Self {
            kind,
            actor,
            listing_id: None,
            detail: json!({}),
            words: None,
            idempotency_key: None,
        }
    }
}

/// Whether a step of `request_id` was asked with `idempotency_key` already.
///
/// # Errors
/// The store cannot be read.
pub async fn taken(
    reads: &mut PgConnection,
    request_id: Uuid,
    idempotency_key: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.deal_request_step WHERE request_id = $1 AND idempotency_key = $2)",
    )
    .bind(request_id)
    .bind(idempotency_key)
    .fetch_one(reads)
    .await
}

/// Adds `step` to `request_id`: what its agent does starts its waiting anew, and what its member does says they still look.
///
/// # Errors
/// The store cannot be written.
pub async fn record(tx: &mut PgConnection, request_id: Uuid, step: &Step<'_>) -> sqlx::Result<()> {
    sqlx::query(
        "WITH moved AS (UPDATE member.deal_request SET version = version + 1, \
                 worked_at = CASE WHEN $4 LIKE 'staff:%' THEN now() ELSE worked_at END, \
                 confirmed_on = CASE WHEN $4 = 'member' THEN listing.today() ELSE confirmed_on END, \
                 asked_at = CASE WHEN $4 <> 'member' THEN asked_at END, lapses_on = CASE WHEN $4 <> 'member' THEN lapses_on END \
             WHERE request_id = $1 RETURNING version) \
         INSERT INTO member.deal_request_step \
             (request_id, version, step_id, kind, actor, listing_id, detail, words, idempotency_key) \
         SELECT $1, version, $2, $3, $4, $5, $6, $7, $8 FROM moved",
    )
    .bind(request_id)
    .bind(step.words.map_or_else(Uuid::now_v7, |words| words.step_id))
    .bind(step.kind)
    .bind(step.actor.to_string())
    .bind(step.listing_id)
    .bind(&step.detail)
    .bind(step.words.and_then(|words| words.sealed.as_deref()))
    .bind(step.idempotency_key)
    .execute(tx)
    .await?;
    Ok(())
}

/// Gives every open request of `member_id` to the staff member `agent`: one person hears from one agent. `asked` is the
/// request the agent took and the key they took it with.
///
/// # Errors
/// The store cannot be written.
pub async fn assign(
    tx: &mut PgConnection,
    member_id: Uuid,
    agent: &str,
    actor: Actor<'_>,
    asked: Option<(Uuid, Uuid)>,
) -> sqlx::Result<()> {
    let (request_id, idempotency_key) = asked.unzip();
    sqlx::query(
        "WITH moved AS (UPDATE member.deal_request SET version = version + 1, assigned_to = $2, \
                 status = CASE status WHEN 'received' THEN 'working' ELSE status END, \
                 worked_at = CASE WHEN $3 LIKE 'staff:%' THEN now() ELSE worked_at END \
             WHERE member_id = $1 AND status <> 'ended' AND assigned_to IS DISTINCT FROM $2 RETURNING request_id, version) \
         INSERT INTO member.deal_request_step (request_id, version, step_id, kind, actor, detail, idempotency_key) \
         SELECT request_id, version, gen_random_uuid(), 'assigned', $3, jsonb_build_object('to', $2::text), \
                CASE WHEN request_id = $4 THEN $5::uuid END FROM moved",
    )
    .bind(member_id)
    .bind(agent)
    .bind(actor.to_string())
    .bind(request_id)
    .bind(idempotency_key)
    .execute(tx)
    .await?;
    Ok(())
}

/// How many open requests each staff member has who has any.
///
/// # Errors
/// The store cannot be read.
pub async fn assignees(pool: &PgPool) -> sqlx::Result<Vec<DealAssignee>> {
    sqlx::query_as(
        "SELECT assigned_to AS staff_id, count(*) AS open FROM member.deal_request \
         WHERE status <> 'ended' AND assigned_to IS NOT NULL GROUP BY assigned_to ORDER BY assigned_to",
    )
    .fetch_all(pool)
    .await
}

/// Leaves every open request of the staff member `agent` to no one, each as far as it had come, as the staff member `by`
/// asks: how many.
///
/// # Errors
/// The store cannot be written; the members done before it stay done, and asked again it goes on.
pub async fn release(pool: &PgPool, agent: &str, by: &str) -> sqlx::Result<u64> {
    let members: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT member_id FROM member.deal_request WHERE assigned_to = $1 AND status <> 'ended'",
    )
    .bind(agent)
    .fetch_all(pool)
    .await?;
    let by = Actor::Staff(by).to_string();
    let mut released = 0;
    for member_id in members {
        let mut tx = pool.begin().await?;
        lock(&mut tx, member_id).await?;
        let moved: Vec<Uuid> = sqlx::query_scalar(
            "WITH moved AS (UPDATE member.deal_request SET version = version + 1, assigned_to = NULL \
                 WHERE member_id = $1 AND assigned_to = $2 AND status <> 'ended' RETURNING request_id, version) \
             INSERT INTO member.deal_request_step (request_id, version, step_id, kind, actor, detail) \
             SELECT request_id, version, gen_random_uuid(), 'unassigned', $3, jsonb_build_object('from', $2::text) FROM moved \
             RETURNING request_id",
        )
        .bind(member_id)
        .bind(agent)
        .bind(&by)
        .fetch_all(&mut *tx)
        .await?;
        // Another press may have moved them since they were read.
        if moved.is_empty() {
            continue;
        }
        let what = json!({ "member_id": member_id, "request_ids": moved });
        audit(&mut tx, "staff.deal_requests_release", &by, agent, &what).await?;
        tx.commit().await?;
        released += moved.len() as u64;
    }
    Ok(released)
}

/// Ends the open requests of `member_id`, `only` that one when given (with the key its end was asked with): what was sent
/// for them closes and no one opens the contact any more.
///
/// # Errors
/// The store cannot be written.
pub async fn end(
    tx: &mut PgConnection,
    member_id: Uuid,
    only: Option<(Uuid, Option<Uuid>)>,
    actor: Actor<'_>,
    reason: EndReason,
) -> sqlx::Result<()> {
    lock(tx, member_id).await?;
    let (request_id, idempotency_key) = only.unzip();
    sqlx::query(
        "WITH moved AS (UPDATE member.deal_request SET version = version + 1, status = 'ended', end_reason = $3, ended_at = now() \
             WHERE member_id = $1 AND status <> 'ended' AND ($4::uuid IS NULL OR request_id = $4) \
             RETURNING request_id, version) \
         INSERT INTO member.deal_request_step (request_id, version, step_id, kind, actor, detail, idempotency_key) \
         SELECT request_id, version, gen_random_uuid(), 'ended', $2, jsonb_build_object('reason', $3::text), $5 FROM moved",
    )
    .bind(member_id)
    .bind(actor.to_string())
    .bind(reason)
    .bind(request_id)
    .bind(idempotency_key.flatten())
    .execute(tx)
    .await?;
    Ok(())
}

/// Tells everyone in the brokerage that `member_id` is about to end a request whose listing it still sells.
///
/// It is of each open request of theirs, `only` that one when given. The contract goes on, and its agent asks whether to
/// end it early.
///
/// # Errors
/// The store cannot be written.
pub async fn tell_a_seller_withdraws(
    tx: &mut PgConnection,
    member_id: Uuid,
    only: Option<Uuid>,
) -> sqlx::Result<()> {
    lock(tx, member_id).await?;
    sqlx::query(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
         SELECT gen_random_uuid(), m.member_id, 'deal_seller_withdrew', 'deal_request', r.request_id::text \
           FROM member.deal_request r JOIN listing.entrusted e USING (request_id) \
           JOIN member.membership_current m ON m.organization_id = e.organization_id \
          WHERE NOT e.ended AND r.member_id = $1 AND r.status <> 'ended' AND ($2::uuid IS NULL OR r.request_id = $2)",
    )
    .bind(member_id)
    .bind(only)
    .execute(tx)
    .await?;
    Ok(())
}

/// Writes down when the agent means to be in touch, `None` for no day.
///
/// # Errors
/// The store cannot be written.
pub async fn plan(
    tx: &mut PgConnection,
    request_id: Uuid,
    on: Option<NaiveDate>,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE member.deal_request SET next_contact_on = $2 WHERE request_id = $1")
        .bind(request_id)
        .bind(on)
        .execute(tx)
        .await?;
    Ok(())
}

/// Keeps `listing_id`, which its agent listed, as what `request_id` sells.
///
/// # Errors
/// The store cannot be written.
pub async fn listed(tx: &mut PgConnection, request_id: Uuid, listing_id: Uuid) -> sqlx::Result<()> {
    sqlx::query("UPDATE member.deal_request SET listing_id = $2 WHERE request_id = $1")
        .bind(request_id)
        .bind(listing_id)
        .execute(tx)
        .await?;
    Ok(())
}

/// Has the sale of `request_id` signed, its balance due `on` that day, or broken off with `None`: it is worked on again.
///
/// Meanwhile its member is not asked whether they still look, and after it they are as from that day.
///
/// # Errors
/// The store cannot be written.
pub async fn settle(
    tx: &mut PgConnection,
    request_id: Uuid,
    on: Option<NaiveDate>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.deal_request SET settle_on = $2, status = CASE WHEN $2 IS NULL THEN 'working' ELSE 'settling' END, \
             confirmed_on = listing.today(), asked_at = NULL, lapses_on = NULL \
         WHERE request_id = $1",
    )
    .bind(request_id)
    .bind(on)
    .execute(tx)
    .await?;
    Ok(())
}

/// Whether `day` is still to come.
///
/// # Errors
/// The store cannot be read.
pub async fn to_come(reads: &mut PgConnection, day: NaiveDate) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT $1 > listing.today()")
        .bind(day)
        .fetch_one(reads)
        .await
}

/// On how many days the agent called in vain since the member last answered.
///
/// # Errors
/// The store cannot be read.
pub async fn days_called_in_vain(reads: &mut PgConnection, request_id: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(DISTINCT (s.recorded_at AT TIME ZONE 'Asia/Seoul')::date) FROM member.deal_request_step s \
         WHERE s.request_id = $1 AND s.kind = 'called' AND s.version > coalesce(( \
             SELECT max(a.version) FROM member.deal_request_step a \
             WHERE a.request_id = $1 AND a.kind = 'called' AND a.detail->'reached' = 'true'), 0)",
    )
    .bind(request_id)
    .fetch_one(reads)
    .await
}

/// A listing sent for a request.
#[derive(Debug, FromRow)]
#[allow(clippy::struct_excessive_bools)]
pub struct Sent {
    /// Which.
    pub listing_id: Uuid,
    /// Whether it still is: false once the agent took it back.
    pub sent: bool,
    /// When.
    pub sent_at: DateTime<Utc>,
    /// Whether the member found it themselves.
    pub by_member: bool,
    /// Whether the member saw it.
    pub seen: bool,
    /// What they answered.
    pub answer: Option<Said>,
    /// When.
    pub answered_at: Option<DateTime<Utc>>,
    /// Whether who lists it takes nothing from the brokerage.
    pub direct_only: bool,
    /// Its card, while the member may open it.
    pub card: Option<Json<Card>>,
}

/// The listings ever sent for `request_id`, newest first. One taken back, off the market, or closed with the request has
/// no card; nor, for its member (`theirs`), one they found and may no longer see.
///
/// # Errors
/// The store cannot be read.
pub async fn sent(
    reads: &mut PgConnection,
    request_id: Uuid,
    theirs: bool,
) -> sqlx::Result<Vec<Sent>> {
    sqlx::query_as(&format!(
        "SELECT o.listing_id, o.sent, o.sent_at, o.by_member, o.seen_at IS NOT NULL AS seen, o.answer, o.answered_at, \
                EXISTS (SELECT FROM listing.direct_only d WHERE d.listing_id = o.listing_id) AS direct_only, \
                (SELECT to_jsonb(card) FROM (SELECT {CARD} FROM listing.offer f WHERE f.listing_id = o.listing_id \
                    AND o.sent AND (f.visibility = 'public' OR (r.status <> 'ended' \
                        AND (r.lapses_on IS NULL OR r.lapses_on >= listing.today()) AND (NOT $2 OR NOT o.by_member \
                        OR member.may_open(r.member_id, o.listing_id))))) card) AS card \
         FROM member.deal_offer o JOIN member.deal_request r USING (request_id) \
         WHERE o.request_id = $1 ORDER BY o.sent_at DESC, o.listing_id"
    ))
    .bind(request_id)
    .bind(theirs)
    .fetch_all(reads)
    .await
}

/// The card of `listing_id`, when it is for sale and one the brokerage may send now.
///
/// # Errors
/// The store cannot be read.
pub async fn offered(reads: &mut PgConnection, listing_id: Uuid) -> sqlx::Result<Option<Card>> {
    sqlx::query_as(&format!(
        "SELECT {CARD} FROM listing.offer f WHERE f.listing_id = $1 AND f.deal_type = 'sale'"
    ))
    .bind(listing_id)
    .fetch_optional(reads)
    .await
}

/// Whether `listing_id` is sent for `request_id` and not taken back.
///
/// # Errors
/// The store cannot be read.
pub async fn is_sent(
    reads: &mut PgConnection,
    request_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.deal_offer WHERE request_id = $1 AND listing_id = $2 AND sent)",
    )
    .bind(request_id)
    .bind(listing_id)
    .fetch_one(reads)
    .await
}

/// Sends `listing_id` for `request_id`, unless an agent did: whether it was. Its member is asked anew of one taken back,
/// and what they answered of one they found stands.
///
/// # Errors
/// The store cannot be written.
pub async fn send(tx: &mut PgConnection, request_id: Uuid, listing_id: Uuid) -> sqlx::Result<bool> {
    let sent = sqlx::query(
        "INSERT INTO member.deal_offer AS o (request_id, listing_id, sent, sent_at) VALUES ($1, $2, true, now()) \
         ON CONFLICT (request_id, listing_id) DO UPDATE \
             SET sent = true, sent_at = now(), seen_at = NULL, by_member = false, \
                 answer = CASE WHEN o.sent THEN o.answer END, answered_at = CASE WHEN o.sent THEN o.answered_at END \
             WHERE NOT o.sent OR o.by_member",
    )
    .bind(request_id)
    .bind(listing_id)
    .execute(tx)
    .await?;
    Ok(sent.rows_affected() > 0)
}

/// Puts `listing_id`, which its member found themselves, among those of `request_id`, unless it is there.
///
/// # Errors
/// The store cannot be written.
pub async fn find(tx: &mut PgConnection, request_id: Uuid, listing_id: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.deal_offer AS o (request_id, listing_id, sent, sent_at, seen_at, by_member) \
         VALUES ($1, $2, true, now(), now(), true) ON CONFLICT (request_id, listing_id) DO UPDATE \
             SET sent = true, sent_at = now(), seen_at = now(), answer = NULL, answered_at = NULL, by_member = true WHERE NOT o.sent",
    )
    .bind(request_id)
    .bind(listing_id)
    .execute(tx)
    .await?;
    Ok(())
}

/// Takes `listing_id` back; whether an agent sent it and it was not yet.
///
/// # Errors
/// The store cannot be written.
pub async fn unsend(
    tx: &mut PgConnection,
    request_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<bool> {
    let taken_back = sqlx::query(
        "UPDATE member.deal_offer SET sent = false \
         WHERE request_id = $1 AND listing_id = $2 AND sent AND NOT by_member",
    )
    .bind(request_id)
    .bind(listing_id)
    .execute(tx)
    .await?;
    Ok(taken_back.rows_affected() > 0)
}

/// What the member answered of `listing_id`, while it is among those of `request_id`.
///
/// # Errors
/// The store cannot be read.
pub async fn answered(
    reads: &mut PgConnection,
    request_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<Option<Said>> {
    let answer: Option<Option<Said>> = sqlx::query_scalar(
        "SELECT answer FROM member.deal_offer WHERE request_id = $1 AND listing_id = $2 AND sent",
    )
    .bind(request_id)
    .bind(listing_id)
    .fetch_optional(reads)
    .await?;
    Ok(answer.flatten())
}

/// Writes down in the open requests of `member_id` that they wrote to who lists `listing_id` themselves.
///
/// It is where that listing is among what was sent for them: the last they chose stands, so one left to the brokerage no
/// longer is.
///
/// # Errors
/// The store cannot be written.
pub async fn wrote_to_owner(
    tx: &mut PgConnection,
    member_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<()> {
    let requests: Vec<Uuid> = sqlx::query_scalar(
        "SELECT o.request_id FROM member.deal_offer o JOIN member.deal_request r USING (request_id) \
         JOIN listing.offer f ON f.listing_id = o.listing_id \
         WHERE r.member_id = $1 AND r.status <> 'ended' AND o.listing_id = $2 AND o.sent AND f.handled_by = 'direct'",
    )
    .bind(member_id)
    .bind(listing_id)
    .fetch_all(&mut *tx)
    .await?;
    for request_id in requests {
        if answer(tx, request_id, listing_id, Said::Direct).await? {
            let step = Step {
                listing_id: Some(listing_id),
                detail: json!({ "answer": Said::Direct }),
                ..Step::of("answered", Actor::Member)
            };
            record(tx, request_id, &step).await?;
            tell_brokerage(tx, "deal_answered", request_id).await?;
        }
    }
    Ok(())
}

/// Puts on every open request that left a listing of `organization_id` to `brokerage_id` that its agent may no longer reach
/// its owner, and tells both its member and that brokerage.
///
/// # Errors
/// The store cannot be written.
pub async fn stopped(
    tx: &mut PgConnection,
    organization_id: Uuid,
    brokerage_id: Uuid,
) -> sqlx::Result<()> {
    let left: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT e.request_id, e.listing_id FROM member.deal_entrusted e JOIN listing.listing_of l USING (listing_id) \
         JOIN member.deal_brokerage b ON b.organization_id = $2 WHERE l.organization_id = $1 \
         ORDER BY e.request_id, e.listing_id",
    )
    .bind(organization_id)
    .bind(brokerage_id)
    .fetch_all(&mut *tx)
    .await?;
    for (request_id, listing_id) in left {
        let step = Step {
            listing_id: Some(listing_id),
            ..Step::of("seller_refused", Actor::System)
        };
        record(tx, request_id, &step).await?;
        tell_member(tx, "deal_seller_refused", request_id).await?;
        tell_brokerage(tx, "deal_seller_refused", request_id).await?;
    }
    Ok(())
}

/// Keeps what the member answered of `listing_id`. Whether it is another answer than before.
///
/// # Errors
/// The store cannot be written.
pub async fn answer(
    tx: &mut PgConnection,
    request_id: Uuid,
    listing_id: Uuid,
    said: Said,
) -> sqlx::Result<bool> {
    let changed = sqlx::query(
        "UPDATE member.deal_offer SET answer = $3, answered_at = now(), seen_at = coalesce(seen_at, now()) \
         WHERE request_id = $1 AND listing_id = $2 AND answer IS DISTINCT FROM $3",
    )
    .bind(request_id)
    .bind(listing_id)
    .bind(said)
    .execute(tx)
    .await?;
    Ok(changed.rows_affected() > 0)
}

/// Marks what was sent for `member_id`'s request `request_id` as seen.
///
/// # Errors
/// The store cannot be written.
pub async fn seen(tx: &mut PgConnection, member_id: Uuid, request_id: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.deal_offer SET seen_at = now() WHERE request_id = $2 AND seen_at IS NULL AND EXISTS \
             (SELECT FROM member.deal_request r WHERE r.request_id = $2 AND r.member_id = $1)",
    )
    .bind(member_id)
    .bind(request_id)
    .execute(tx)
    .await?;
    Ok(())
}

/// Tells each member whose open request waits for them to agree again ([`Row::must_agree_again`]), once for a notice and
/// terms; how many were told.
///
/// # Errors
/// The store cannot be written.
pub async fn tell_to_agree_again(pool: &PgPool) -> sqlx::Result<u64> {
    let told = sqlx::query(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
         SELECT md5(r.request_id || ':' || b.version || ':' || t.terms_id)::uuid, r.member_id, 'deal_must_agree_again', \
                'deal_request', r.request_id::text \
         FROM member.deal_request r JOIN member.deal_again USING (request_id) CROSS JOIN member.deal_brokerage b \
         JOIN member.consent_terms_current t ON t.kind = 'third_party' \
         WHERE r.status <> 'ended' ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await?;
    Ok(told.rows_affected())
}

/// Tells `request_id`'s member `kind`, once while they have not read it: five listings sent in a row are one piece of news.
///
/// # Errors
/// The store cannot be written.
pub async fn tell_member(tx: &mut PgConnection, kind: &str, request_id: Uuid) -> sqlx::Result<()> {
    tell(
        tx,
        kind,
        request_id,
        "SELECT member_id FROM member.deal_request WHERE request_id = $2",
    )
    .await
}

/// Tells everyone in the brokerage that has `request_id` of `kind`, while it is the one that takes requests.
///
/// Staff accounts and members are not joined, so no one is picked out, and an agent who left takes no news with them.
///
/// # Errors
/// The store cannot be written.
pub async fn tell_brokerage(
    tx: &mut PgConnection,
    kind: &str,
    request_id: Uuid,
) -> sqlx::Result<()> {
    tell(
        tx,
        kind,
        request_id,
        "SELECT m.member_id FROM member.deal_request r JOIN member.deal_notice n ON n.version = r.notice_version \
         JOIN member.deal_brokerage USING (organization_id) JOIN member.membership_current m USING (organization_id) WHERE r.request_id = $2",
    )
    .await
}

/// Tells the members `whom` selects.
async fn tell(tx: &mut PgConnection, kind: &str, request_id: Uuid, whom: &str) -> sqlx::Result<()> {
    sqlx::query(&format!(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
         SELECT gen_random_uuid(), whom.member_id, $1, 'deal_request', $2::text FROM ({whom}) whom \
         WHERE NOT EXISTS (SELECT FROM member.notification n WHERE n.member_id = whom.member_id AND n.kind = $1 \
             AND n.target_id = $2::text AND n.read_at IS NULL)"
    ))
    .bind(kind)
    .bind(request_id)
    .execute(tx)
    .await?;
    Ok(())
}

/// 담당자의 목록에 있는 의뢰 하나. 의뢰한 사람에 관한 것은 없다.
#[derive(Clone, Debug, Serialize, ToSchema, FromRow)]
pub struct StaffDealRow {
    /// 의뢰.
    pub request_id: Uuid,
    /// 사람이 부르는 의뢰 번호.
    pub number: i64,
    /// 사는 의뢰인가 파는 의뢰인가.
    pub side: Side,
    /// 무엇을 하려고 하는 의뢰인가.
    pub purpose: Purpose,
    /// 조건.
    #[schema(value_type = Conditions)]
    pub conditions: Json<Conditions>,
    /// 파는 매물. 사는 의뢰거나 아직 올린 매물이 없으면 null.
    #[schema(required = true)]
    pub listing_id: Option<Uuid>,
    /// 파는 매물의 카드. 매물이 없거나 지금 나와 있지 않으면 null.
    #[schema(value_type = Option<Card>, required = true)]
    pub listing: Option<Json<Card>>,
    /// 지금 상태.
    pub status: Status,
    /// 끝난 까닭. 끝났을 때만.
    #[schema(required = true)]
    pub end_reason: Option<EndReason>,
    /// 맡은 직원의 id.
    #[schema(required = true)]
    pub assigned_to: Option<String>,
    /// 이때부터 기다렸다: 의뢰한 때와 담당자가 마지막으로 한 일 가운데 늦은 때.
    pub waiting_since: DateTime<Utc>,
    /// 다음에 연락할 날.
    #[schema(required = true)]
    pub next_contact_on: Option<NaiveDate>,
    /// 잔금을 치를 날. 계약한 의뢰만.
    #[schema(required = true)]
    pub settle_on: Option<NaiveDate>,
    /// 연락할 날이 됐는데 그날부터 아무 일도 하지 않았다. 목록의 맨 위에 온다.
    pub due: bool,
    /// 보낸 매물 수.
    pub sent_count: i64,
    /// 그 가운데 회원이 답한 수.
    pub answered_count: i64,
    /// 알린 지역 중개사무소 수.
    pub offices_told: i64,
    /// 회원이 쓴 글 가운데 담당자가 읽지 않은 수.
    pub unread_messages: i64,
    /// 정지된 회원의 의뢰다. 매물을 새로 보낼 수 없다.
    pub suspended: bool,
    /// 회원이 다시 동의해야 이어지는 의뢰면 그 까닭.
    #[schema(required = true)]
    pub must_agree_again: Option<Again>,
    /// 의뢰한 때.
    pub created_at: DateTime<Utc>,
    /// Where it is in the list, as text that sorts.
    #[serde(skip)]
    #[schema(ignore)]
    pub place: String,
}

/// Which requests staff list.
#[derive(Debug, Default)]
pub struct Listed<'a> {
    /// Those that stand so: the ended ones latest first, or all the open ones that do not rest, due first, then longest waiting,
    /// a day to come last.
    pub status: Option<Status>,
    /// Those of buyers alone, or of sellers.
    pub side: Option<Side>,
    /// Those looking in this 시군구, or anywhere, and those that sell there, or do not say where.
    pub region: Option<&'a str>,
    /// This staff member's alone, or no one's (`Some(None)`).
    pub assigned_to: Option<Option<&'a str>>,
    /// Those after this place and id.
    pub after: Option<(String, Uuid)>,
}

/// The requests `listed` says, `most` of them.
///
/// # Errors
/// The store cannot be read.
// shortcut: every open request is put in order for each page, until thousands are open at once: then `place` is a column.
pub async fn list(
    reads: &mut PgConnection,
    listed: &Listed<'_>,
    most: i64,
) -> sqlx::Result<Vec<StaffDealRow>> {
    let (place, request_id) = listed.after.clone().unzip();
    sqlx::query_as(&format!(
        "SELECT * FROM (SELECT r.request_id, r.number, r.side, r.purpose, r.conditions, r.listing_id, \
                (SELECT to_jsonb(card) FROM (SELECT {CARD} FROM listing.offer f WHERE f.listing_id = r.listing_id) card) AS listing, \
                r.status, r.end_reason, r.assigned_to, \
                r.worked_at AS waiting_since, r.next_contact_on, CASE WHEN r.status = 'settling' THEN r.settle_on END AS settle_on, d.due, \
                (SELECT count(*) FROM member.deal_offer o \
                  WHERE o.request_id = r.request_id AND o.sent AND NOT o.by_member) AS sent_count, \
                (SELECT count(*) FROM member.deal_offer o \
                  WHERE o.request_id = r.request_id AND o.sent AND NOT o.by_member AND o.answer IS NOT NULL) AS answered_count, \
                (SELECT count(*) FROM member.deal_lead t WHERE t.request_id = r.request_id) AS offices_told, \
                (SELECT count(*) FROM member.conversation c JOIN member.conversation_message w USING (conversation_id) \
                  WHERE c.request_id = r.request_id AND w.side = 'seeker' AND w.unsent_at IS NULL AND w.number > c.holder_read) AS unread_messages, \
                coalesce(m.suspended_until > now(), false) AS suspended, \
                CASE WHEN r.status <> 'ended' THEN (SELECT a.why FROM member.deal_again a WHERE a.request_id = r.request_id) END \
                AS must_agree_again, r.created_at, \
                (CASE WHEN r.status = 'ended' THEN lpad((9999999999999999 - extract(epoch FROM r.ended_at) * 1000000)::bigint::text, 16, '0') \
                      WHEN d.due THEN '0' || to_char(r.next_contact_on, 'YYYYMMDD') \
                      WHEN r.next_contact_on > listing.today() THEN '2' || to_char(r.next_contact_on, 'YYYYMMDD') \
                      ELSE '1' || to_char(r.worked_at AT TIME ZONE 'UTC', 'YYYYMMDDHH24MISSUS') END) COLLATE \"C\" AS place \
             FROM member.deal_request r JOIN member.member m ON m.member_id = r.member_id AND m.left_at IS NULL \
             CROSS JOIN LATERAL (SELECT r.status <> 'ended' AND coalesce(r.next_contact_on <= listing.today() \
                 AND (r.worked_at AT TIME ZONE 'Asia/Seoul')::date < r.next_contact_on, false) AS due) d \
             WHERE CASE WHEN $1::text IS NULL THEN r.status <> 'ended' ELSE r.status = $1 END \
             AND (r.status = 'ended' OR r.lapses_on IS NULL OR r.lapses_on >= listing.today()) \
             AND ($7::text IS NULL OR CASE r.side \
                 WHEN 'sell' THEN ((SELECT left(f.pnu, 5) FROM listing.offer f WHERE f.listing_id = r.listing_id) = $7) IS NOT FALSE \
                 ELSE r.conditions->'regions' = '[]' OR r.conditions->'regions' ? $7 END) \
             AND ($8::text IS NULL OR r.side = $8) AND (NOT $6 OR CASE \
                 WHEN $2::text IS NULL AND r.status <> 'ended' \
                 THEN r.request_id IN (SELECT w.item::uuid FROM member.staff_waiting w WHERE w.queue = 'deal_request') \
                 ELSE r.assigned_to IS NOT DISTINCT FROM $2 END)) listed \
         WHERE $3::text IS NULL OR (place, request_id) > ($3, $4) ORDER BY place, request_id LIMIT $5"
    ))
    .bind(listed.status)
    .bind(listed.assigned_to.flatten())
    .bind(place)
    .bind(request_id)
    .bind(most)
    .bind(listed.assigned_to.is_some())
    .bind(listed.region)
    .bind(listed.side)
    .fetch_all(reads)
    .await
}

/// 중개법인이 맡은 매물 하나와 그 계약.
#[derive(Clone, Debug, Serialize, ToSchema, FromRow)]
pub struct ListingUnderContract {
    /// 매물.
    pub listing_id: Uuid,
    /// 매물의 판. 계약을 다시 적거나 돌려줄 때 매물 서비스에 `If-Match` 로 보낸다.
    pub listing_version: i32,
    /// 매물의 카드. 지금 나와 있지 않으면 null.
    #[schema(value_type = Option<Card>, required = true)]
    pub card: Option<Json<Card>>,
    /// 맡긴 의뢰. 지워진 의뢰면 null.
    #[schema(required = true)]
    pub request_id: Option<Uuid>,
    /// 사람이 부르는 그 의뢰의 번호. 지워진 의뢰면 null.
    #[schema(required = true)]
    pub number: Option<i64>,
    /// 그 의뢰를 맡은 직원의 id.
    #[schema(required = true)]
    pub assigned_to: Option<String>,
    /// 계약이 시작한 날.
    pub starts_on: NaiveDate,
    /// 계약이 끝나는 날. 지났으면 곧 맡긴 분에게 돌아간다.
    pub ends_on: NaiveDate,
}

/// The listings the brokerage has under a contract, after `after`, the one that ends first first.
///
/// # Errors
/// The store cannot be read.
pub async fn under_contract(
    reads: &mut PgConnection,
    after: Option<(NaiveDate, Uuid)>,
    most: i64,
) -> sqlx::Result<Vec<ListingUnderContract>> {
    let (ends_on, listing_id) = after.unzip();
    sqlx::query_as(&format!(
        "SELECT e.listing_id, l.version AS listing_version, e.request_id, r.number, r.assigned_to, e.starts_on, e.ends_on, \
                (SELECT to_jsonb(card) FROM (SELECT {CARD} FROM listing.offer f WHERE f.listing_id = e.listing_id) card) AS card \
         FROM listing.entrusted e JOIN listing.listing_of l ON l.listing_id = e.listing_id \
         LEFT JOIN member.deal_request r ON r.request_id = e.request_id \
         WHERE NOT e.ended AND ($1::date IS NULL OR (e.ends_on, e.listing_id) > ($1, $2)) ORDER BY e.ends_on, e.listing_id LIMIT $3"
    ))
    .bind(ends_on)
    .bind(listing_id)
    .bind(most)
    .fetch_all(reads)
    .await
}

/// 같은 회원의 다른 의뢰.
#[derive(Clone, Copy, Debug, Serialize, ToSchema, FromRow)]
pub struct OtherDealRequest {
    /// 의뢰.
    pub request_id: Uuid,
    /// 사람이 부르는 의뢰 번호.
    pub number: i64,
}

/// The other open requests of `member_id`.
///
/// # Errors
/// The store cannot be read.
pub async fn others(
    reads: &mut PgConnection,
    member_id: Uuid,
    request_id: Uuid,
) -> sqlx::Result<Vec<OtherDealRequest>> {
    sqlx::query_as(
        "SELECT request_id, number FROM member.deal_request \
         WHERE member_id = $1 AND request_id <> $2 AND status <> 'ended' ORDER BY request_id DESC",
    )
    .bind(member_id)
    .bind(request_id)
    .fetch_all(reads)
    .await
}

/// A step as it is read.
#[derive(Debug, FromRow)]
pub struct StepRow {
    /// Its id, to which its words are sealed.
    pub step_id: Uuid,
    /// What.
    pub kind: String,
    /// By whom.
    pub actor: String,
    /// Of which listing.
    pub listing_id: Option<Uuid>,
    /// Its particulars.
    pub detail: Value,
    /// Its words, sealed.
    pub words: Option<Vec<u8>>,
    /// When.
    pub recorded_at: DateTime<Utc>,
}

/// The newest steps of `request_id`, `most` of them.
///
/// # Errors
/// The store cannot be read.
pub async fn steps(
    reads: &mut PgConnection,
    request_id: Uuid,
    most: i64,
) -> sqlx::Result<Vec<StepRow>> {
    sqlx::query_as(
        "SELECT step_id, kind, actor, listing_id, detail, words, recorded_at FROM member.deal_request_step \
         WHERE request_id = $1 ORDER BY version DESC LIMIT $2",
    )
    .bind(request_id)
    .bind(most)
    .fetch_all(reads)
    .await
}

/// How wide the agent looks for listings.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum DealMatch {
    /// 조건에 모두 맞는 것. 매물에 값이 없으면 맞는 것으로 본다.
    #[default]
    All,
    /// 지역만 맞는 것.
    Region,
    /// 보낼 수 있는 매매 매물 전부.
    Any,
}

/// 담당자가 고르는 매물 하나.
#[derive(Clone, Debug, Serialize, ToSchema, FromRow)]
pub struct DealCandidate {
    /// 매물.
    pub listing_id: Uuid,
    /// 카드.
    #[sqlx(flatten)]
    pub card: Card,
    /// 맨 앞 필지에 나와 있는 다른 매물의 수. 누구나 보는 것과 보낼 수 있는 것만 센다.
    pub others_on_parcel: i64,
    /// 이 의뢰에 이미 보냈고 거두지 않았다.
    pub sent: bool,
    /// 회원의 답.
    #[schema(required = true)]
    pub answer: Option<Said>,
}

/// The listings for sale the brokerage may send for `request_id`, of all or of one who handles them, newest first.
///
/// # Errors
/// The store cannot be read.
pub async fn candidates(
    reads: &mut PgConnection,
    request_id: Uuid,
    (fits, handled_by): (DealMatch, Option<HandledBy>),
    after: Option<Uuid>,
    most: i64,
) -> sqlx::Result<Vec<DealCandidate>> {
    // A value the listing or the request does not say keeps nothing out.
    let within = |column: &str, least: &str, most: &str| {
        format!(
            "({column} >= (r.conditions->>'{least}')::float8) IS NOT FALSE \
             AND ({column} <= (r.conditions->>'{most}')::float8) IS NOT FALSE"
        )
    };
    let (price, land, building) = (
        within("f.price_krw", "price_min_krw", "price_max_krw"),
        within("f.area_m2", "land_area_min_m2", "land_area_max_m2"),
        within(
            "f.floor_area_m2",
            "building_area_min_m2",
            "building_area_max_m2",
        ),
    );
    sqlx::query_as(&format!(
        "SELECT f.listing_id, {CARD}, f.others_on_parcel, coalesce(o.sent, false) AS sent, CASE WHEN o.sent THEN o.answer END AS answer \
         FROM member.deal_request r CROSS JOIN listing.offer f \
         LEFT JOIN member.deal_offer o ON o.request_id = r.request_id AND o.listing_id = f.listing_id \
         WHERE r.request_id = $1 AND f.deal_type = 'sale' AND ($5::text IS NULL OR f.handled_by = $5) AND ($3::uuid IS NULL OR f.listing_id < $3) \
         AND ($2 = 'any' OR r.conditions->'regions' = '[]' OR coalesce(r.conditions->'regions' ? left(f.pnu, 5), false)) \
         AND ($2 <> 'all' OR ((r.conditions->'categories' = '[]' OR (r.conditions->'categories' ? f.category) IS NOT FALSE) \
             AND {price} AND {land} AND {building})) \
         ORDER BY f.listing_id DESC LIMIT $4"
    ))
    .bind(request_id)
    .bind(fits)
    .bind(after)
    .bind(most)
    .bind(handled_by)
    .fetch_all(reads)
    .await
}

/// A member's contact.
#[derive(Debug, FromRow)]
pub struct Contact {
    /// What its values are sealed to.
    pub contact_id: Uuid,
    /// Their name, sealed.
    pub name: Option<Vec<u8>>,
    /// Their phone, sealed.
    pub phone: Option<Vec<u8>>,
}

/// `member_id`'s contact now, sealed.
///
/// # Errors
/// The store cannot be read.
pub async fn contact(reads: &mut PgConnection, member_id: Uuid) -> sqlx::Result<Option<Contact>> {
    sqlx::query_as(
        "SELECT c.contact_id, c.name, c.phone FROM member.member m JOIN member.contact_current c USING (contact_id) \
         WHERE m.member_id = $1 AND m.left_at IS NULL",
    )
    .bind(member_id)
    .fetch_optional(reads)
    .await
}

/// Whose number an agent may be given for `listing_id`: who lists it themselves, while they agreed to that.
///
/// # Errors
/// The store cannot be read.
pub async fn seller(reads: &mut PgConnection, listing_id: Uuid) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT member_id FROM listing.seller_to_call WHERE listing_id = $1")
        .bind(listing_id)
        .fetch_optional(reads)
        .await
}

/// Counts that `staff_id` is given the number of `seller_id`, who lists `listing_id`, for `request_id`: false, and not
/// counted, once they were given [`SELLERS_A_DAY`] others' today.
///
/// # Errors
/// The store cannot be written.
pub async fn look(
    tx: &mut PgConnection,
    staff_id: &str,
    (request_id, listing_id): (Uuid, Uuid),
    seller_id: Uuid,
) -> sqlx::Result<bool> {
    // Two at once would each count without the other.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('seller_look:' || $1::text, 0))")
        .bind(staff_id)
        .execute(&mut *tx)
        .await?;
    let others: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT o.owner_member_id) FROM member.seller_look k JOIN listing.listing_of o USING (listing_id) \
         WHERE k.staff_id = $1 AND k.looked_on = listing.today() AND o.owner_member_id <> $2",
    )
    .bind(staff_id)
    .bind(seller_id)
    .fetch_one(&mut *tx)
    .await?;
    if others >= SELLERS_A_DAY {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO member.seller_look (staff_id, looked_on, request_id, listing_id) \
         VALUES ($1, listing.today(), $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(staff_id)
    .bind(request_id)
    .bind(listing_id)
    .execute(tx)
    .await?;
    Ok(true)
}
