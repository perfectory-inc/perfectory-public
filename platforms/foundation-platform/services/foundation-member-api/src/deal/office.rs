//! What the local offices have of a request: where each works, and what they were told of and proposed.
//!
//! A proposal is the listing service's to write, with the office's agreement to share the listing (`listing.proposed`).
//! An office reads what a buyer looks for and nothing of who they are: a lead has an id of its own, and neither the request
//! nor its number is in any answer or notification of theirs.

use axum::{extract::State, http::HeaderMap};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use service_shell::{Caller, Member, Page, PageQuery, Path, Query};
use sqlx::{types::Json, FromRow, PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{http::named, Card, Conditions, Purpose};
use crate::{
    membership::{rules::duties, store::role, Duty, Role},
    organization::Kind,
    refusal::Reason,
    Answer, AppState,
};

/// More than every 시도 and 시군구 there is.
const MOST_AREAS: usize = 300;

/// 중개사무소의 활동지역. 담당자가 지역 중개사에게 알릴 때 여기와 겹치는 의뢰만 온다.
#[derive(Clone, Debug, Serialize, ToSchema, FromRow)]
pub struct ActivityAreas {
    /// 판. 고칠 때 `If-Match` 로 보낸다. 한 번도 고치지 않았으면 0 이고, 그때는 사무소가 있는 시군구 하나다.
    pub version: i32,
    /// 시도 코드(2자리)나 시군구 코드(5자리)들. 시도 코드는 그 안 전부다.
    pub areas: Vec<String>,
}

/// 새 활동지역. 보낸 것이 전부다.
#[derive(Clone, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewActivityAreas {
    /// 시도 코드(2자리)나 시군구 코드(5자리)들. 하나는 있어야 한다.
    #[schema(min_items = 1, max_items = 300)]
    pub areas: Vec<String>,
}

/// 사무소가 받은 의뢰 하나. 의뢰한 사람에 관한 것은 없다.
#[derive(Clone, Debug, Serialize, ToSchema, FromRow)]
pub struct DealLead {
    /// 받은 의뢰. 제안할 때 매물 서비스에 보낸다(`POST /v1/listings/{listing_id}/proposals`).
    pub lead_id: Uuid,
    /// 무엇을 하려고 찾나.
    pub purpose: Purpose,
    /// 찾는 조건.
    #[schema(value_type = Conditions)]
    pub conditions: Json<Conditions>,
    /// 받은 때.
    pub told_at: DateTime<Utc>,
    /// 부른 사람이 이 의뢰의 알림을 아직 읽지 않았다.
    pub new: bool,
    /// 끝났거나 계약한 의뢰다. 더 제안할 수 없고, 제안한 매물이 있어 남아 있다.
    pub ended: bool,
    /// 이 사무소가 제안한 매물들, 새것부터.
    #[schema(value_type = Vec<LeadProposal>)]
    pub proposals: Json<Vec<LeadProposal>>,
}

/// 사무소가 제안한 매물 하나.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct LeadProposal {
    /// 매물.
    pub listing_id: Uuid,
    /// 분류(매물 계약의 `category`).
    #[schema(required = true)]
    pub category: Option<String>,
    /// 맨 앞 필지의 주소.
    #[schema(required = true)]
    pub address: Option<String>,
    /// 매매가 (원). 이제 이 사무소의 매물이 아니면 null.
    #[schema(required = true)]
    pub price_krw: Option<i64>,
    /// 제안한 때.
    pub proposed_at: DateTime<Utc>,
    /// 어디까지 갔나.
    pub state: ProposalState,
}

/// 제안이 어디까지 갔나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    /// 담당자가 보는 중.
    WithAgent,
    /// 매수자에게 보냈다.
    Sent,
    /// 의뢰가 끝났다.
    Ended,
}

/// 담당자가 보는 제안 하나.
#[derive(Clone, Debug, Serialize, ToSchema, FromRow)]
pub struct StaffDealProposal {
    /// 매물. 보내려면 `POST /v1/staff/deal-requests/{request_id}/sends`.
    pub listing_id: Uuid,
    /// 카드. 사무소가 공동중개를 그만두었거나 매물이 나와 있지 않아 지금 보낼 수 없으면 null.
    #[schema(value_type = Option<Card>, required = true)]
    pub card: Option<Json<Card>>,
    /// 제안한 사무소.
    pub organization_id: Uuid,
    /// 그 사무소의 이름.
    #[schema(required = true)]
    pub office_name: Option<String>,
    /// 제안한 때.
    pub proposed_at: DateTime<Utc>,
    /// 이 의뢰에 보냈고 거두지 않았다.
    pub sent: bool,
}

/// Tells the offices that work where `request_id` looks, and were not told yet, of it: how many.
///
/// The brokerage that has the request is none of them, nor is an office that is not open.
///
/// # Errors
/// The store cannot be written.
pub async fn tell(tx: &mut PgConnection, request_id: Uuid) -> sqlx::Result<u64> {
    let offices: Vec<Uuid> = sqlx::query_scalar(
        "SELECT a.organization_id FROM member.deal_request r CROSS JOIN member.activity_area a \
         JOIN member.organization_open USING (organization_id) \
         WHERE r.request_id = $1 \
           AND NOT EXISTS (SELECT FROM member.deal_brokerage b WHERE b.organization_id = a.organization_id) \
           AND NOT EXISTS (SELECT FROM member.deal_lead t WHERE t.request_id = r.request_id AND t.organization_id = a.organization_id) \
           AND (r.conditions->'regions' = '[]' OR EXISTS ( \
               SELECT FROM jsonb_array_elements_text(r.conditions->'regions') looked JOIN unnest(a.areas) area ON starts_with(looked, area)))",
    )
    .bind(request_id)
    .fetch_all(&mut *tx)
    .await?;
    let leads: Vec<Uuid> = offices.iter().map(|_| Uuid::now_v7()).collect();
    let told = sqlx::query(
        "INSERT INTO member.deal_lead (lead_id, request_id, organization_id) \
         SELECT lead_id, $1, organization_id FROM unnest($2::uuid[], $3::uuid[]) told (lead_id, organization_id)",
    )
    .bind(request_id)
    .bind(&leads)
    .bind(&offices)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
         SELECT gen_random_uuid(), m.member_id, 'deal_lead_new', 'deal_lead', d.lead_id::text \
         FROM member.deal_lead d JOIN member.membership_current m USING (organization_id) WHERE d.lead_id = ANY ($1)",
    )
    .bind(&leads)
    .execute(tx)
    .await?;
    Ok(told.rows_affected())
}

/// Tells the offices that proposed `listing_id` for `request_id` that its agent sent it.
///
/// # Errors
/// The store cannot be written.
pub async fn tell_sent(
    tx: &mut PgConnection,
    request_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
         SELECT gen_random_uuid(), m.member_id, 'deal_proposal_sent', 'deal_lead', d.lead_id::text \
         FROM member.deal_lead d JOIN listing.proposed p USING (lead_id) JOIN member.membership_current m USING (organization_id) \
         WHERE d.request_id = $1 AND p.listing_id = $2 AND NOT EXISTS (SELECT FROM member.notification had \
             WHERE had.member_id = m.member_id AND had.kind = 'deal_proposal_sent' AND had.target_id = d.lead_id::text \
               AND had.read_at IS NULL)",
    )
    .bind(request_id)
    .bind(listing_id)
    .execute(tx)
    .await?;
    Ok(())
}

/// What offices proposed for `request_id`, newest first.
///
/// # Errors
/// The store cannot be read.
pub async fn proposed(
    reads: &mut PgConnection,
    request_id: Uuid,
) -> sqlx::Result<Vec<StaffDealProposal>> {
    sqlx::query_as(&format!(
        "SELECT p.listing_id, (SELECT to_jsonb(card) FROM (SELECT {card} FROM listing.offer f WHERE f.listing_id = p.listing_id) card) AS card, \
                d.organization_id, (SELECT g.name FROM member.organization_standing g WHERE g.organization_id = d.organization_id) AS office_name, \
                p.proposed_at, EXISTS (SELECT FROM member.deal_offer o \
                    WHERE o.request_id = d.request_id AND o.listing_id = p.listing_id AND o.sent) AS sent \
         FROM member.deal_lead d JOIN listing.proposed p USING (lead_id) WHERE d.request_id = $1 \
         ORDER BY p.proposed_at DESC, p.listing_id",
        card = super::store::CARD
    ))
    .bind(request_id)
    .fetch_all(reads)
    .await
}

/// How many requests `member_id`'s office was told of, and may still propose for, that they have not read of.
///
/// # Errors
/// The store cannot be read.
pub async fn unread(pool: &PgPool, member_id: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*) FROM member.notification n JOIN member.office_lead d ON d.lead_id::text = n.target_id AND d.open \
         JOIN member.membership_current m ON m.organization_id = d.organization_id AND m.member_id = n.member_id \
         WHERE n.member_id = $1 AND n.kind = 'deal_lead_new' AND n.read_at IS NULL",
    )
    .bind(member_id)
    .fetch_one(pool)
    .await
}

/// The role of `member_id` in the office `organization_id`: another's office is none.
async fn of_office(
    reads: &mut PgConnection,
    organization_id: Uuid,
    member_id: Uuid,
) -> Answer<Role> {
    role(reads, organization_id, member_id)
        .await?
        .ok_or_else(|| Reason::NoSuchBrokerage.into())
}

/// Where the office `organization_id` works: none for what is no office.
async fn works(
    reads: &mut PgConnection,
    organization_id: Uuid,
) -> sqlx::Result<Option<ActivityAreas>> {
    sqlx::query_as(
        "SELECT (SELECT coalesce(max(v.version), 0) FROM member.activity_area_version v \
                  WHERE v.organization_id = a.organization_id) AS version, a.areas \
         FROM member.activity_area a WHERE a.organization_id = $1",
    )
    .bind(organization_id)
    .fetch_optional(reads)
    .await
}

/// `areas` in order, each once: none when one is no code, or there is none.
fn sound(mut areas: Vec<String>) -> Option<Vec<String>> {
    areas.sort_unstable();
    areas.dedup();
    let codes = areas
        .iter()
        .all(|area| matches!(area.len(), 2 | 5) && area.bytes().all(|byte| byte.is_ascii_digit()));
    (codes && (1..=MOST_AREAS).contains(&areas.len())).then_some(areas)
}

/// 사무소의 활동지역. 그 사무소의 사람이면 본다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/activity-areas",
    operation_id = "activityAreas",
    params(("organization_id" = Uuid, Path, description = "중개사무소.")),
    responses(
        (status = 200, description = "지금 활동지역.", body = ActivityAreas),
        (status = 404, description = "부른 사람의 중개사무소가 아니다."),
    )
)]
pub(crate) async fn areas(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<Uuid>,
) -> Answer<service_shell::Json<ActivityAreas>> {
    let mut reads = state.pool.acquire().await?;
    of_office(&mut reads, organization_id, caller.member_id).await?;
    let works = works(&mut reads, organization_id).await?;
    Ok(service_shell::Json(works.ok_or(Reason::NoSuchBrokerage)?))
}

/// 활동지역을 고친다. 이미 받은 의뢰는 그대로고, 다음에 알리는 것부터 새 지역으로 온다.
#[utoipa::path(
    put,
    path = "/v1/organizations/{organization_id}/activity-areas",
    operation_id = "setActivityAreas",
    params(
        ("organization_id" = Uuid, Path, description = "중개사무소."),
        ("If-Match" = String, Header, description = "부른 사람이 본 활동지역의 판, `\"<version>\"`."),
    ),
    request_body = NewActivityAreas,
    responses(
        (status = 200, description = "고친 뒤.", body = ActivityAreas),
        (status = 403, description = "대표나 소속 공인중개사가 아니다(`brokers_only`)."),
        (status = 404, description = "부른 사람의 중개사무소가 아니다."),
        (status = 412, description = "그 사이 다른 사람이 고쳤다(`version_changed`)."),
        (status = 422, description = "하나도 없거나 코드가 아닌 것이 있다."),
        (status = 428, description = "`If-Match` 가 없다."),
    )
)]
pub(crate) async fn set_areas(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    service_shell::Json(NewActivityAreas { areas }): service_shell::Json<NewActivityAreas>,
) -> Answer<service_shell::Json<ActivityAreas>> {
    let seen = named(&headers)?;
    let areas = sound(areas).ok_or(Reason::ValuesInvalid)?;
    let mut tx = state.pool.begin().await?;
    let role = of_office(&mut tx, organization_id, caller.member_id).await?;
    if !duties(Kind::Brokerage, role).contains(&Duty::Offer) {
        return Err(Reason::BrokersOnly.into());
    }
    let now = works(&mut tx, organization_id)
        .await?
        .ok_or(Reason::NoSuchBrokerage)?;
    if now.version != seen {
        return Err(Reason::VersionChanged.into());
    }
    if now.areas == areas {
        return Ok(service_shell::Json(now));
    }
    let version = seen + 1;
    // Two who saw the same version write the same next: the second is told it changed.
    let written = sqlx::query(
        "INSERT INTO member.activity_area_version (organization_id, version, areas) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(organization_id)
    .bind(version)
    .bind(&areas)
    .execute(&mut *tx)
    .await?;
    if written.rows_affected() == 0 {
        return Err(Reason::VersionChanged.into());
    }
    tx.commit().await?;
    Ok(service_shell::Json(ActivityAreas { version, areas }))
}

/// 사무소가 받은 의뢰들, 새것부터. 이름과 연락처, 회원이 쓴 글은 없다. 끝난 의뢰는 이 사무소가 제안한 것만 남고, 회원이 동의를 거두었거나 탈퇴했거나 멈춘 의뢰는 빠진다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/deal-leads",
    operation_id = "dealLeads",
    params(("organization_id" = Uuid, Path, description = "중개사무소."), PageQuery),
    responses(
        (status = 200, description = "한 쪽.", body = Page<DealLead>),
        (status = 404, description = "부른 사람의 중개사무소가 아니다."),
    )
)]
pub(crate) async fn leads(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> Answer<service_shell::Json<Page<DealLead>>> {
    let after = page.after()?;
    let mut reads = state.pool.acquire().await?;
    of_office(&mut reads, organization_id, caller.member_id).await?;
    let rows: Vec<DealLead> = sqlx::query_as(
        "SELECT d.lead_id, r.purpose, r.conditions, d.told_at, \
                EXISTS (SELECT FROM member.notification n WHERE n.member_id = $2 AND n.kind = 'deal_lead_new' \
                    AND n.target_id = d.lead_id::text AND n.read_at IS NULL) AS new, \
                r.status NOT IN ('received', 'working') AS ended, \
                (SELECT coalesce(jsonb_agg(jsonb_build_object('listing_id', p.listing_id, 'category', s.category, 'address', s.address, \
                        'price_krw', p.price_krw, 'proposed_at', p.proposed_at, 'state', CASE WHEN r.status = 'ended' THEN 'ended' \
                            WHEN EXISTS (SELECT FROM member.deal_offer o WHERE o.request_id = d.request_id \
                                AND o.listing_id = p.listing_id AND o.sent) THEN 'sent' \
                            WHEN r.status = 'settling' THEN 'ended' ELSE 'with_agent' END) \
                        ORDER BY p.proposed_at DESC, p.listing_id), '[]') \
                   FROM listing.proposed p JOIN listing.spoken_of s USING (listing_id) WHERE p.lead_id = d.lead_id) AS proposals \
         FROM member.deal_lead d JOIN member.deal_request r USING (request_id) JOIN member.acting_member a USING (member_id) \
         WHERE d.organization_id = $1 AND ($3::uuid IS NULL OR d.lead_id < $3) \
           AND (r.status IN ('received', 'working') OR EXISTS (SELECT FROM listing.proposed p WHERE p.lead_id = d.lead_id)) \
           AND NOT EXISTS (SELECT FROM member.deal_taken_back b WHERE b.request_id = d.request_id) \
           AND (r.status = 'ended' OR ((r.lapses_on IS NULL OR r.lapses_on >= listing.today()) \
               AND NOT EXISTS (SELECT FROM member.deal_again g WHERE g.request_id = d.request_id))) \
         ORDER BY d.lead_id DESC LIMIT $4",
    )
    .bind(organization_id)
    .bind(caller.member_id)
    .bind(after)
    .bind(page.read())
    .fetch_all(&mut *reads)
    .await?;
    Ok(service_shell::Json(page.page(rows, |lead| lead.lead_id)))
}

#[cfg(test)]
mod tests {
    use super::sound;

    #[test]
    fn an_office_works_in_one_place_at_least_and_in_each_once() {
        let areas = |codes: &[&str]| sound(codes.iter().map(|&code| code.to_owned()).collect());
        assert_eq!(
            areas(&["99999", "98", "99999"]),
            Some(vec!["98".to_owned(), "99999".to_owned()])
        );
        for none in [&[][..], &["999"], &["9a"], &["99999", ""]] {
            assert_eq!(areas(none), None, "{none:?}");
        }
    }
}
