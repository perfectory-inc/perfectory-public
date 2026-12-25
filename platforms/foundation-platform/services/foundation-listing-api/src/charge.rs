//! Who answers for the listings of an office or a business: how many each, and handing them to another of its people.
//!
//! Its representative alone asks and hands over. Who answers for a listing now is the database's `member.in_charge`, so
//! one who left hands theirs over with nothing written; a hand-over is a version of each listing that changes its owner
//! and nothing else.

use axum::extract::State as Shared;
use serde::{Deserialize, Serialize};
use service_shell::{Caller, Json, Member, Path};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    audit::Actor,
    listing::store::{commit_in, load_to_write, Listing, Write},
    members::{OrganizationKind, Seat},
    refusal::Reason,
    Answer, AppState,
};

/// The most listings one hand-over names: each is a version and an audit event in one transaction.
const MOST_NAMED: usize = 500;

/// The place of `member`, a representative of `organization_id`.
///
/// # Errors
/// They are none, or the store refuses the read.
pub async fn represents(
    reads: &mut PgConnection,
    member: Uuid,
    organization_id: Uuid,
) -> Answer<Seat> {
    let seat = Seat::of(reads, member, organization_id)
        .await?
        .ok_or(Reason::NotTheirOrganization)?;
    if seat.role != "representative" {
        return Err(Reason::NotItsRepresentative.into());
    }
    Ok(seat)
}

/// 한 회원이 담당하는 매물의 수.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct ListingsInCharge {
    /// 담당하는 회원.
    member_id: Uuid,
    /// 끝나지 않은 매물의 수. 초안과 심사 중인 것도 센다.
    count: i64,
}

/// 사무소나 사업자의 끝나지 않은 매물을 누가 몇 개 담당하나. 담당하는 매물이 없는 회원은 없다. 그 대표만 본다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/listing-counts",
    operation_id = "listingsInCharge",
    params(("organization_id" = Uuid, Path, description = "사무소나 사업자.")),
    responses((status = 200, description = "담당하는 회원마다의 수.", body = Vec<ListingsInCharge>))
)]
pub async fn in_charge(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<Uuid>,
) -> Answer<Json<Vec<ListingsInCharge>>> {
    let mut reads = state.pool.acquire().await?;
    represents(&mut reads, caller.member_id, organization_id).await?;
    let counts = sqlx::query_as(
        "SELECT c.member_id, count(*) AS count FROM listing.listing l \
          CROSS JOIN LATERAL (SELECT member.in_charge(l.organization_id, l.owner_member_id) AS member_id) c \
          WHERE l.organization_id = $1 AND NOT (l.publication = 'closed' AND l.revision = 'none') \
            AND c.member_id IS NOT NULL GROUP BY 1 ORDER BY 1",
    )
    .bind(organization_id)
    .fetch_all(&mut *reads)
    .await?;
    Ok(Json(counts))
}

/// 넘길 매물과 받을 사람. `from` 과 `listing_ids` 가운데 하나만 적는다.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct HandOver {
    /// 이제부터 담당할 회원. 사무소면 대표나 소속 공인중개사, 사업자면 구성원.
    to: Uuid,
    /// 이 회원이 담당하는, 끝나지 않은 매물을 모두 넘긴다.
    from: Option<Uuid>,
    /// 넘길 매물. 500개까지.
    #[serde(default)]
    listing_ids: Vec<Uuid>,
}

/// 넘긴 것.
#[derive(Debug, Serialize, ToSchema)]
pub struct HandedOver {
    /// 담당이 바뀐 매물의 수. 받는 사람이 이미 담당하던 매물은 세지 않는다.
    count: usize,
}

/// 매물의 담당을 같은 사무소나 사업자의 다른 사람에게 넘긴다. 대표만 한다. 모두 넘기거나 하나도 넘기지 않는다. 매물의 내용, 공개, 심사는 그대로다.
#[utoipa::path(
    post,
    path = "/v1/organizations/{organization_id}/listing-hand-overs",
    operation_id = "handOverListings",
    params(("organization_id" = Uuid, Path, description = "사무소나 사업자.")),
    request_body = HandOver,
    responses((status = 200, description = "넘긴 매물의 수.", body = HandedOver))
)]
pub async fn hand_over(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<Uuid>,
    Json(HandOver {
        to,
        from,
        mut listing_ids,
    }): Json<HandOver>,
) -> Answer<Json<HandedOver>> {
    if from.is_some() != listing_ids.is_empty() || listing_ids.len() > MOST_NAMED {
        return Err(Reason::BadHandOver.into());
    }
    let mut tx = state.pool.begin().await?;
    let seat = represents(&mut tx, caller.member_id, organization_id).await?;
    may_take(&mut tx, to, organization_id).await?;
    if let Some(from) = from {
        listing_ids = sqlx::query_scalar(
            "SELECT listing_id FROM listing.listing WHERE organization_id = $1 \
               AND NOT (publication = 'closed' AND revision = 'none') \
               AND member.in_charge(organization_id, owner_member_id) = $2",
        )
        .bind(organization_id)
        .bind(from)
        .fetch_all(&mut *tx)
        .await?;
    }
    // Two hand-overs at once take the listings in one order, so neither waits for the other's.
    listing_ids.sort_unstable();
    listing_ids.dedup();
    let write = Write {
        action: "reassign",
        actor: Some(Actor::Member(&caller.subject)),
        member: Some(caller.member_id),
        written_as: seat.written_as(),
        reason: None,
        beside: None,
    };
    let mut count = 0;
    for listing_id in listing_ids {
        let listing = load_to_write(&mut tx, listing_id)
            .await?
            .filter(|listing| listing.organization_id() == Some(organization_id))
            .ok_or(Reason::NoSuchListing)?;
        if listing.owner == Some(to) {
            continue;
        }
        // It keeps when it was last changed: a review goes by that, and nothing the listing says did.
        let next = Listing {
            owner: Some(to),
            ..listing.next(
                (listing.state.publication, listing.state.revision),
                listing.body.clone(),
            )
        };
        commit_in(
            &mut tx,
            &state.contract,
            Some(&listing),
            &next,
            None,
            &write,
        )
        .await?;
        count += 1;
    }
    tx.commit().await?;
    Ok(Json(HandedOver { count }))
}

/// Refuses `member` when they may not answer for a listing of `organization_id`.
async fn may_take(reads: &mut PgConnection, member: Uuid, organization_id: Uuid) -> Answer<()> {
    let seat = Seat::of(reads, member, organization_id)
        .await?
        .ok_or(Reason::TakerElsewhere)?;
    if seat.kind == OrganizationKind::Brokerage && seat.role == "assistant" {
        return Err(Reason::TakerAnAssistant.into());
    }
    let acts: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM member.acting_member WHERE member_id = $1)")
            .bind(member)
            .fetch_one(reads)
            .await?;
    if acts {
        Ok(())
    } else {
        Err(Reason::TakerSuspended.into())
    }
}
