//! How the members' requests stand, in numbers alone: what the daily run leaves in its record.

use serde::Serialize;
use sqlx::{FromRow, PgConnection};

/// The requests of real members, counted.
#[derive(Debug, Default, PartialEq, Eq, Serialize, FromRow)]
pub struct Tally {
    /// Those no agent has taken yet.
    pub deals_received: i64,
    /// Those an agent works on.
    pub deals_working: i64,
    /// Those whose sale is signed.
    pub deals_settling: i64,
    /// Those that rest until their member says they still look: in none of the above.
    pub deals_resting: i64,
    /// Those that ended in a sale through the brokerage.
    pub deals_traded: i64,
    /// Those whose member traded elsewhere.
    pub deals_traded_elsewhere: i64,
    /// Those their member gave up.
    pub deals_withdrawn: i64,
    /// Those whose member no agent could reach.
    pub deals_unreachable: i64,
    /// Those that ended as their member took a consent back or left.
    pub deals_let_go: i64,
    /// Minutes from the asking to the first agent, the middle one of the last 30 days' requests; none was taken: none.
    pub deals_minutes_to_an_agent: Option<i64>,
    /// Listings the agents sent, whatever came of them.
    pub deal_listings_sent: i64,
    /// Listings a member would go and see.
    pub deal_answers_visit: i64,
    /// Listings a member knew already.
    pub deal_answers_known: i64,
    /// Listings that did not suit.
    pub deal_answers_no: i64,
    /// Listings of an owner's own left to the brokerage.
    pub deal_answers_broker: i64,
    /// Listings of an owner's own whose owner the member wrote to.
    pub deal_answers_direct: i64,
    /// Offices told of a request, once for each of the two.
    pub deal_offices_told: i64,
    /// Requests an agent told the offices of, and there was none to tell.
    pub deals_with_no_office: i64,
    /// Listings the offices proposed.
    pub deal_proposals: i64,
}

/// Counts the requests as they stand now. One whose member is gone is gone with them, and counted no more.
///
/// # Errors
/// The store cannot be read.
pub async fn tally(reads: &mut PgConnection) -> sqlx::Result<Tally> {
    sqlx::query_as(
        "WITH r AS MATERIALIZED (SELECT *, status <> 'ended' AND coalesce(lapses_on < listing.today(), false) AS rests \
             FROM member.deal_request d \
             WHERE NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = d.member_id)), \
         stands AS (SELECT count(*) FILTER (WHERE status = 'received' AND NOT rests) AS deals_received, \
                 count(*) FILTER (WHERE status = 'working' AND NOT rests) AS deals_working, \
                 count(*) FILTER (WHERE status = 'settling' AND NOT rests) AS deals_settling, \
                 count(*) FILTER (WHERE rests) AS deals_resting, \
                 count(*) FILTER (WHERE end_reason = 'traded') AS deals_traded, \
                 count(*) FILTER (WHERE end_reason = 'traded_elsewhere') AS deals_traded_elsewhere, \
                 count(*) FILTER (WHERE end_reason = 'withdrawn') AS deals_withdrawn, \
                 count(*) FILTER (WHERE end_reason = 'unreachable') AS deals_unreachable, \
                 count(*) FILTER (WHERE end_reason IN ('consent_withdrawn', 'member_left')) AS deals_let_go FROM r), \
         waited AS (SELECT round(percentile_cont(0.5) WITHIN GROUP (ORDER BY extract(epoch FROM took.at - r.created_at) / 60))::bigint \
                 AS deals_minutes_to_an_agent \
             FROM r CROSS JOIN LATERAL (SELECT min(p.recorded_at) AS at FROM member.deal_request_step p \
                 WHERE p.request_id = r.request_id AND p.kind = 'assigned') took \
             WHERE took.at IS NOT NULL AND r.created_at > now() - interval '30 days'), \
         sent AS (SELECT count(*) FILTER (WHERE NOT o.by_member) AS deal_listings_sent, \
                 count(*) FILTER (WHERE o.answer = 'visit') AS deal_answers_visit, \
                 count(*) FILTER (WHERE o.answer = 'known') AS deal_answers_known, \
                 count(*) FILTER (WHERE o.answer = 'no') AS deal_answers_no, \
                 count(*) FILTER (WHERE o.answer = 'broker') AS deal_answers_broker, \
                 count(*) FILTER (WHERE o.answer = 'direct') AS deal_answers_direct \
             FROM r JOIN member.deal_offer o USING (request_id)) \
         SELECT stands.*, waited.*, sent.*, \
             (SELECT count(*) FROM r JOIN member.deal_lead USING (request_id)) AS deal_offices_told, \
             (SELECT count(*) FROM r WHERE EXISTS (SELECT FROM member.deal_request_step p \
                     WHERE p.request_id = r.request_id AND p.kind = 'offices_told') \
                 AND NOT EXISTS (SELECT FROM member.deal_lead l WHERE l.request_id = r.request_id)) AS deals_with_no_office, \
             (SELECT count(*) FROM r JOIN member.deal_lead USING (request_id) JOIN listing.proposed USING (lead_id)) AS deal_proposals \
         FROM stands, waited, sent",
    )
    .fetch_one(reads)
    .await
}
