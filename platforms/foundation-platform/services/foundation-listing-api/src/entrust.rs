//! An owner's listing sold by the platform's brokerage: it passes to the brokerage when they signed a contract, and goes
//! back when that is over.
//!
//! A contract is written down for a member's request to sell (`member.may_entrust`, the member service's), by the
//! brokerage's agent. It is a version of the listing, which is the brokerage's from it on, and a row of
//! `listing.entrustment` naming that version, in one transaction. One the brokerage listed itself for an owner who never
//! did is its own already: only the contract is written. Going back changes whose the listing is and nothing it says, but
//! where the property is now is checked again when that changed.

use axum::{extract::State as Shared, http::HeaderMap, response::Response};
use chrono::{NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Path, Staff};
use sqlx::{types::Json as Stored, Acquire, PgConnection, Postgres};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    audit::Actor,
    fields::{Contract, Fields},
    listing::{
        rules::{self, By},
        state::{self, Ending, Publication, Revision, Step, Way},
        store::{commit_in, load_to_write, Listing, Organization, Write},
        view::ListingView,
        write::{named, written, OWNER_CHECKED},
    },
    members::{self, OrganizationKind, Seat},
    refusal::Reason,
    Answer, AppState,
};

/// 옮길 매물의 의뢰와 중개 계약의 기간.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewContract {
    /// 이 매물을 파는 의뢰.
    request_id: Uuid,
    /// 계약이 시작한 날. 오늘이나 그 전.
    contract_starts_on: NaiveDate,
    /// 계약이 끝나는 날. 그날까지 중개법인의 매물이다.
    contract_ends_on: NaiveDate,
}

/// A listing's contract, and the owner's last version before it.
#[derive(sqlx::FromRow)]
struct Entrusted {
    from_version: Option<i32>,
    organization_id: Option<Uuid>,
    organization_kind: Option<OrganizationKind>,
    /// Who answers there now for what the owner answered for.
    in_charge: Option<Uuid>,
    body: Option<Stored<Fields>>,
}

impl Entrusted {
    async fn of(reads: &mut PgConnection, listing_id: Uuid) -> sqlx::Result<Option<Self>> {
        sqlx::query_as(
            "SELECT e.from_version, was.organization_id, was.organization_kind, \
                    member.in_charge(was.organization_id, was.owner_member_id) AS in_charge, was.body \
               FROM listing.entrusted e LEFT JOIN listing.listing_version was \
                 ON was.listing_id = e.listing_id AND was.version = e.from_version WHERE e.listing_id = $1",
        )
        .bind(listing_id)
        .fetch_optional(reads)
        .await
    }
}

/// `body` of a listing sold by `way`: only the service writes that, and what a review said of the owner's papers holds of
/// the owner's own listing alone.
fn sold_by(mut body: Fields, way: Way) -> Fields {
    let method = match way {
        Way::Direct => "direct",
        Way::Brokered => {
            body.remove(OWNER_CHECKED);
            "brokerage"
        }
    };
    body.insert("transaction_method".to_owned(), json!(method));
    body
}

/// Whether `member` had the brokerage take `listing_id`, or no owner did: the brokerage listed it itself.
async fn entrusted_it(
    reads: &mut PgConnection,
    listing_id: Uuid,
    member: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT FROM listing.entrusted WHERE listing_id = $1 AND from_version IS NOT NULL) \
             OR EXISTS (SELECT FROM listing.entrusted_by WHERE listing_id = $1 AND member_id = $2)",
    )
    .bind(listing_id)
    .bind(member)
    .fetch_one(reads)
    .await
}

/// The brokerage that `request_id` has sell `listing`.
async fn brokerage_for(tx: &mut PgConnection, listing: &Listing, request_id: Uuid) -> Answer<Uuid> {
    let asked: Option<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT listing_id, member_id, organization_id FROM member.may_entrust WHERE request_id = $1",
    )
    .bind(request_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (listing_id, member, brokerage) = asked.ok_or(Reason::RequestEnded)?;
    if listing_id != listing.listing_id {
        return Err(Reason::NotTheSellers.into());
    }
    let theirs = match listing.organization {
        Some(Organization {
            organization_id,
            kind: OrganizationKind::Business,
        }) => match Seat::of(tx, member, organization_id).await? {
            Some(seat) => seat.role == "representative" || listing.owner == Some(member),
            None => false,
        },
        Some(office) => {
            office.organization_id == brokerage
                && entrusted_it(tx, listing.listing_id, member).await?
        }
        None => false,
    };
    if theirs {
        Ok(brokerage)
    } else {
        Err(Reason::NotTheSellers.into())
    }
}

/// 매물을 의뢰를 받는 중개법인으로 옮기고 중개 계약의 기간을 적는다. 이미 옮긴 매물이면 새 기간이 앞의 것을 대신하고, 중개법인이 처음부터 올린 매물이면 기간만 적는다. 매물의 내용, 사진, 공개 범위는 그대로다. 중개 매물에 꼭 적어야 하는 것이 빠졌으면 옮기지 않고 무엇이 빠졌는지 돌려준다(`missing`).
#[utoipa::path(
    post,
    path = "/v1/staff/listings/{listing_id}/entrust",
    operation_id = "entrustListing",
    params(
        ("listing_id" = Uuid, Path, description = "매물."),
        ("If-Match" = String, Header, description = "옮기는 판의 `ETag`(`\"<판>\"`)."),
    ),
    request_body = NewContract,
    responses((status = 200, description = "옮긴 매물.", body = ListingView))
)]
pub(crate) async fn entrust(
    Shared(state): Shared<AppState>,
    caller: Caller<Staff>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
    Json(new): Json<NewContract>,
) -> Answer<Response> {
    let version = named(&headers)?;
    let mut tx = state.pool.begin().await?;
    let listing = load_to_write(&mut tx, listing_id)
        .await?
        .ok_or(Reason::NoSuchListing)?;
    if listing.version != version {
        return Err(Reason::VersionChanged.into());
    }
    let holds: bool = sqlx::query_scalar("SELECT listing.today() BETWEEN $1 AND $2")
        .bind(new.contract_starts_on)
        .bind(new.contract_ends_on)
        .fetch_one(&mut *tx)
        .await?;
    if !holds {
        return Err(Reason::BadContract.into());
    }
    let brokerage = brokerage_for(&mut tx, &listing, new.request_id).await?;
    let owners = listing.way() == Way::Direct;
    let from = (listing.state.publication, listing.state.revision);
    // Why it cannot be handed over says what its owner does next.
    match from {
        (Publication::Published, Revision::None) => {}
        (Publication::Published, _) if !owners => {}
        (_, Revision::InReview) => return Err(Reason::StillInReview.into()),
        (_, Revision::Rejected) => return Err(Reason::SentBack.into()),
        (Publication::Published, Revision::Draft) => return Err(Reason::BeingChanged.into()),
        _ => return Err(Reason::NotOut.into()),
    }
    let owner = if owners {
        members::for_an_assistant(&mut tx, brokerage).await?
    } else {
        listing.owner
    };
    let facts = members::facts(&mut tx, Some(brokerage), owner, None).await?;
    let to = rules::step(from, listing.way(), By::Agent, Step::Entrust, &facts)?;
    let (from_version, next) = if owners {
        let body = sold_by(listing.body.clone(), Way::Brokered);
        let violations = state.contract.violations(&body);
        if !violations.is_empty() {
            return Err(Reason::BadFields(violations).into());
        }
        Reason::unless_said(state.contract.missing(&body))?;
        let next = Listing {
            organization: Some(Organization {
                organization_id: brokerage,
                kind: OrganizationKind::Brokerage,
            }),
            owner,
            contract: state.contract.id.clone(),
            updated_at: Utc::now(),
            // An office agrees for itself: whoever has it next was not asked.
            co_brokerage: false,
            ..listing.next(to, body)
        };
        (Some(listing.version), next)
    } else {
        let before = Entrusted::of(&mut tx, listing_id).await?;
        (
            before.and_then(|before| before.from_version),
            listing.next(to, listing.body.clone()),
        )
    };
    let beside = json!({ "request_id": new.request_id, "contract_starts_on": new.contract_starts_on,
                         "contract_ends_on": new.contract_ends_on });
    let write = Write {
        action: "entrust",
        actor: Some(Actor::Staff(&caller.staff_id)),
        member: None,
        written_as: "staff",
        reason: None,
        beside: Some(&beside),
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
    sqlx::query(
        "WITH signed AS (INSERT INTO listing.entrustment (listing_id, version, from_version, request_id, starts_on, ends_on) \
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING listing_id, ends_on) \
         UPDATE listing.listing l SET contract_ends_on = signed.ends_on FROM signed WHERE l.listing_id = signed.listing_id",
    )
    .bind(listing_id)
    .bind(next.version)
    .bind(from_version)
    .bind(new.request_id)
    .bind(new.contract_starts_on)
    .bind(new.contract_ends_on)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    written(&state, listing_id, None).await
}

/// `listing` given back to whoever `entrusted` it, or ended when the brokerage listed it itself. None when it has no such
/// step: it is over already.
fn given_back(contract: &Contract, listing: &Listing, entrusted: Entrusted) -> Option<Listing> {
    let from = (listing.state.publication, listing.state.revision);
    let owners = entrusted
        .organization_id
        .zip(entrusted.organization_kind)
        .zip(entrusted.body);
    let Some(((organization_id, kind), Stored(before))) = owners else {
        let step = Step::Close(Ending::Withdrawn);
        let to = state::next(from.0, from.1, listing.way(), step)?;
        return Some(listing.stepped(step, to));
    };
    let reviewed_fields = contract.reviews_again(&before, &listing.standing);
    let step = Step::Release { reviewed_fields };
    let to = state::next(from.0, from.1, listing.way(), step)?;
    let mut body = sold_by(listing.standing.clone(), Way::Direct);
    if !reviewed_fields {
        if let Some(checked) = before.get(OWNER_CHECKED) {
            body.insert(OWNER_CHECKED.to_owned(), checked.clone());
        }
    }
    Some(Listing {
        organization: Some(Organization {
            organization_id,
            kind,
        }),
        owner: entrusted.in_charge,
        // A review reads the papers staff opened since it came to them.
        updated_at: Utc::now(),
        co_brokerage: false,
        ..listing.next(to, body)
    })
}

/// Gives `listing` back in `tx` for `actor`; whether there was a contract to end.
async fn give_back(
    tx: &mut PgConnection,
    contract: &Contract,
    listing: &Listing,
    (actor, written_as): (Actor<'_>, &str),
) -> anyhow::Result<bool> {
    let Some(entrusted) = Entrusted::of(tx, listing.listing_id).await? else {
        return Ok(false);
    };
    let Some(next) = given_back(contract, listing, entrusted) else {
        return Ok(false);
    };
    let write = Write {
        action: "release",
        actor: Some(actor),
        member: None,
        written_as,
        reason: None,
        beside: None::<&Value>,
    };
    commit_in(tx, contract, Some(listing), &next, None, &write).await?;
    Ok(true)
}

/// 맡은 매물을 계약이 끝나기 전에 맡긴 분에게 돌려준다. 그사이 고친 내용은 남고, 어디를 얼마나 파는지가 바뀌었으면 심사를 거쳐 다시 보인다. 중개법인이 내려 둔 매물이면 내린 채로 돌아가고, 맡긴 분이 고쳐 다시 올린다. 중개법인이 처음부터 올린 매물이면 끝난다. 의뢰는 그대로다.
#[utoipa::path(
    post,
    path = "/v1/staff/listings/{listing_id}/release",
    operation_id = "releaseListing",
    params(
        ("listing_id" = Uuid, Path, description = "매물."),
        ("If-Match" = String, Header, description = "돌려주는 판의 `ETag`(`\"<판>\"`)."),
    ),
    responses((status = 200, description = "돌려준 매물.", body = ListingView))
)]
pub(crate) async fn release(
    Shared(state): Shared<AppState>,
    caller: Caller<Staff>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
) -> Answer<Response> {
    let version = named(&headers)?;
    let mut tx = state.pool.begin().await?;
    let listing = load_to_write(&mut tx, listing_id)
        .await?
        .ok_or(Reason::NoSuchListing)?;
    if listing.version != version {
        return Err(Reason::VersionChanged.into());
    }
    let by = (Actor::Staff(&caller.staff_id), "staff");
    if !give_back(&mut tx, &state.contract, &listing, by).await? {
        let (publication, revision) = (listing.state.publication, listing.state.revision);
        return Err(rules::Refusal::NoSuchStep(publication, revision).into());
    }
    tx.commit().await?;
    written(&state, listing_id, None).await
}

/// Gives `listing_id` back for the daily run; `false` when it was, or is over.
///
/// # Errors
/// The store refuses a read or the write.
pub async fn released_by_program(
    store: impl Acquire<'_, Database = Postgres>,
    contract: &Contract,
    listing_id: Uuid,
) -> anyhow::Result<bool> {
    let mut tx = store.begin().await?;
    let Some(listing) = load_to_write(&mut tx, listing_id).await? else {
        return Ok(false);
    };
    let by = (Actor::Standing, "system");
    let given = give_back(&mut tx, contract, &listing, by).await?;
    tx.commit().await?;
    Ok(given)
}
