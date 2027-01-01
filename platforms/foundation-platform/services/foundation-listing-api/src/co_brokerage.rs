//! An office's listing sold together with the platform's brokerage: its agreement to that, and proposing it for a buyer the
//! brokerage told the office of.
//!
//! The agreement is a version of the listing that changes nothing it says and waits for no review. A proposal turns it on
//! and names the office's lead (`member.office_lead`) in one transaction. The office learns nothing of whose lead it is,
//! and no one but it and staff reads that the listing is shared.

use axum::{extract::State as Shared, response::Response};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{commit, Caller, Duty, Json, Member, Path};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    audit::Actor,
    listing::{
        rules::may_be_public,
        state::{Publication, Way},
        store::{commit_in, Listing, Write},
        view::ListingView,
        write::{theirs, written},
    },
    members,
    refusal::Reason,
    Answer, AppState,
};

/// 공동중개를 할까.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CoBrokerage {
    /// 의뢰를 받는 중개법인과 이 매물을 공동중개한다.
    agreed: bool,
}

/// 받은 의뢰에 제안하기.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewProposal {
    /// 이 매물의 사무소가 받은 의뢰(`GET /v1/organizations/{organization_id}/deal-leads` 의 `lead_id`).
    lead_id: Uuid,
}

/// Refuses `listing` when its office may not share it now: it is an office's, out, and others may see it.
async fn may_share(reads: &mut PgConnection, listing: &Listing) -> Answer<()> {
    if listing.way() != Way::Brokered {
        return Err(Reason::NotAnOffices.into());
    }
    let the_brokerages: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.deal_brokerage WHERE organization_id = $1)",
    )
    .bind(listing.organization_id())
    .fetch_one(&mut *reads)
    .await?;
    if the_brokerages {
        return Err(Reason::TheBrokerages.into());
    }
    if listing.state.publication != Publication::Published {
        return Err(Reason::NotShown.into());
    }
    if listing.visibility() == Some("private") {
        return Err(Reason::KeptPrivate.into());
    }
    let facts = members::facts(reads, listing.organization_id(), listing.owner, None).await?;
    may_be_public(&facts)?;
    Ok(())
}

/// Writes that `listing` is shared, or no more, unless it is written so already.
async fn share(
    tx: &mut PgConnection,
    state: &AppState,
    listing: &Listing,
    agreed: bool,
    (caller, written_as): (&Caller<Member>, &str),
) -> Answer<()> {
    if listing.co_brokerage == agreed {
        return Ok(());
    }
    // As in a hand-over it keeps when it was last changed, and what waits for a review goes on waiting.
    let next = Listing {
        co_brokerage: agreed,
        ..listing.next(
            (listing.state.publication, listing.state.revision),
            listing.body.clone(),
        )
    };
    let beside: Value = json!({ "agreed": agreed });
    let write = Write {
        action: "co_broker",
        actor: Some(Actor::Member(&caller.subject)),
        member: Some(caller.member_id.as_uuid()),
        written_as,
        beside: Some(&beside),
    };
    commit_in(tx, &state.contract, Some(listing), &next, &write).await?;
    Ok(())
}

/// 의뢰를 받는 중개법인과의 공동중개에 동의하거나 그만둔다. 대표와 소속 공인중개사만 한다. 공개된 중개 매물만 동의할 수 있고, 그만두기는 언제든 된다. 비공개로 바꾸면 저절로 그만둔 것이 된다. 매물의 내용은 그대로다.
#[utoipa::path(
    put,
    path = "/v1/listings/{listing_id}/co-brokerage",
    operation_id = "agreeToCoBrokerage",
    params(("listing_id" = Uuid, Path, description = "매물.")),
    request_body = CoBrokerage,
    responses((status = 200, description = "고친 매물(`state.co_brokerage`).", body = ListingView))
)]
pub async fn agree(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    Json(CoBrokerage { agreed }): Json<CoBrokerage>,
) -> Answer<Response> {
    let mut tx = state.pool.begin().await?;
    let (listing, written_as) =
        theirs(&mut tx, listing_id, caller.member_id.as_uuid(), Duty::Offer).await?;
    if agreed {
        may_share(&mut tx, &listing).await?;
    }
    share(&mut tx, &state, &listing, agreed, (&caller, &written_as)).await?;
    commit(tx).await?;
    written(&state, listing_id, Some(caller.member_id.as_uuid())).await
}

/// 사무소가 받은 의뢰에 이 매물을 제안한다. 대표와 소속 공인중개사만 한다. 매물의 공동중개 동의도 같이 켜지며, 둘 다 되거나 둘 다 안 된다. 제안은 담당자만 보고, 이미 제안했으면 그대로다.
#[utoipa::path(
    post,
    path = "/v1/listings/{listing_id}/proposals",
    operation_id = "proposeListing",
    params(("listing_id" = Uuid, Path, description = "사무소의 매물. 공개된 매매 매물만 된다.")),
    request_body = NewProposal,
    responses((status = 200, description = "제안한 매물.", body = ListingView))
)]
pub async fn propose(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    Json(NewProposal { lead_id }): Json<NewProposal>,
) -> Answer<Response> {
    let mut tx = state.pool.begin().await?;
    let (listing, written_as) =
        theirs(&mut tx, listing_id, caller.member_id.as_uuid(), Duty::Offer).await?;
    may_share(&mut tx, &listing).await?;
    if listing.standing.get("deal_type").and_then(Value::as_str) != Some("sale") {
        return Err(Reason::NotForSale.into());
    }
    let open: Option<bool> = sqlx::query_scalar(
        "SELECT open FROM member.office_lead WHERE lead_id = $1 AND organization_id = $2",
    )
    .bind(lead_id)
    .bind(listing.organization_id())
    .fetch_optional(&mut *tx)
    .await?;
    if !open.ok_or(Reason::NoSuchLead)? {
        return Err(Reason::LeadOver.into());
    }
    share(&mut tx, &state, &listing, true, (&caller, &written_as)).await?;
    sqlx::query(
        "INSERT INTO listing.proposal (lead_id, listing_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(lead_id)
    .bind(listing_id)
    .execute(&mut *tx)
    .await?;
    commit(tx).await?;
    written(&state, listing_id, Some(caller.member_id.as_uuid())).await
}
