//! What a listing's lister does to it: makes it, changes it, and takes the steps of [`super::state`].
//!
//! Each is one transaction: the listing is read and kept ([`store::load_to_write`]), the facts are read, [`rules::step`]
//! says where it goes, and [`store::commit_in`] writes it. A write names the version it changes in `If-Match`.

use axum::{
    extract::State as Shared,
    http::{
        header::{IF_MATCH, LOCATION},
        HeaderMap, HeaderValue, StatusCode,
    },
    response::Response,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use service_shell::{Caller, Duty, Json, Member, Path, Query};
use sqlx::{Acquire, PgConnection, Postgres};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{
    rules::{self, may_be_public, By},
    state::{self, Ending, Publication, Revision, Step, Way},
    store::{self, commit_in, Listing, Organization, Write},
    view::{self, ListingView},
};
use crate::{
    audit::Actor,
    fields::{unsaid, Contract, Fields},
    members::{self, OrganizationKind, Seat, BUSINESS},
    openapi, photo, place,
    refusal::Reason,
    Answer, AppState,
};

/// What a maker calls the listing they make: asked twice with it, one is made.
const IDEMPOTENCY_KEY: &str = "idempotency-key";

/// The version a write names in `If-Match`, by its strong tag `"<version>"`.
///
/// # Errors
/// They name none, or no version.
pub fn named(headers: &HeaderMap) -> Result<i32, Reason> {
    let tag = headers.get(IF_MATCH).ok_or(Reason::VersionUnnamed)?;
    tag.to_str()
        .ok()
        .and_then(|tag| {
            tag.trim()
                .strip_prefix('"')?
                .strip_suffix('"')?
                .parse()
                .ok()
        })
        .ok_or(Reason::VersionChanged)
}

/// The listing `listing_id` for `member` to do to it what takes `duty`, and what they write it as.
///
/// # Errors
/// There is none, it is not theirs, they may not do that where they have it, or the store refuses a read.
pub async fn theirs(
    tx: &mut PgConnection,
    listing_id: Uuid,
    member: Uuid,
    duty: Duty,
) -> Answer<(Listing, String)> {
    let listing = store::load_to_write(tx, listing_id)
        .await?
        .ok_or(Reason::NoSuchListing)?;
    let written_as = match listing.organization_id() {
        Some(organization) => Seat::of(tx, member, organization, duty)
            .await?
            .ok_or(Reason::NoSuchListing)?
            .written_as()
            .to_owned(),
        None if listing.owner == Some(member) => BUSINESS.to_owned(),
        None => return Err(Reason::NoSuchListing.into()),
    };
    Ok((listing, written_as))
}

/// [`theirs`] to change, at the version `headers` name.
async fn held(
    tx: &mut PgConnection,
    listing_id: Uuid,
    member: Uuid,
    headers: &HeaderMap,
) -> Answer<(Listing, String)> {
    let (listing, written_as) = theirs(tx, listing_id, member, Duty::WriteListings).await?;
    if named(headers)? != listing.version {
        return Err(Reason::VersionChanged.into());
    }
    Ok((listing, written_as))
}

/// The listing as its lister has it, after a write of it; the photos the public may now see, or no longer, are marked.
///
/// `member` is who wrote it, none for staff.
///
/// # Errors
/// The store refuses the read.
pub async fn written(state: &AppState, listing_id: Uuid, member: Option<Uuid>) -> Answer<Response> {
    photo::mark_one(state, listing_id).await;
    place::values::read_soon(state, listing_id);
    let row = view::own(&state.pool, listing_id, member).await?;
    Ok(view::tagged(
        row.version,
        row.view(state, usize::MAX).await?,
    ))
}

/// 누구의 매물로 올리나.
#[derive(Clone, Copy, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Lister {
    /// 매물을 올리는 사무소나 사업자. 부른 회원이 거기 속해 있어야 한다. 사무소의 매물은 중개, 사업자의 매물은 직거래다.
    organization_id: Uuid,
}

/// The place of `member` in `organization`, and who answers for a listing they make there.
async fn lister(
    reads: &mut PgConnection,
    member: Uuid,
    organization: Uuid,
) -> Answer<(Seat, Option<Uuid>)> {
    let seat = Seat::of(reads, member, organization, Duty::WriteListings)
        .await?
        .ok_or(Reason::NotTheirOrganization)?;
    let owner = members::in_charge(reads, organization, Some(member)).await?;
    Ok((seat, owner))
}

/// 신고로 매물 올리기가 막혔나.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct PostingRestriction {
    /// 막힘이 끝나는 때. 막히지 않았으면 null.
    #[schema(required = true)]
    restricted_until: Option<DateTime<Utc>>,
    /// 지금 걸린 막힘의 까닭. 직원이 확인해 고른 신고 사유의 코드이고, 같은 까닭은 한 번만 적는다. 막히지 않았으면 빈 배열.
    reasons: Vec<String>,
    /// 직원이 회원에게 적은 이유, 적은 그대로. 까닭에 `other` 가 있으면 있다. 없으면 빈 배열.
    told: Vec<String>,
}

/// 부른 회원이 이 사무소나 사업자의 매물을 신고 때문에 언제까지 못 올리나. 새 매물이 `posting_restricted` 로 거절되는 것과 같은 규칙이다. 거기 속한 회원만 본다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/posting-restriction",
    operation_id = "postingRestriction",
    params(("organization_id" = Uuid, Path, description = "사무소나 사업자.")),
    responses((status = 200, description = "막힘이 끝나는 때.", body = PostingRestriction))
)]
pub(crate) async fn restriction(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<Uuid>,
) -> Answer<Json<PostingRestriction>> {
    let member = caller.member_id;
    let mut reads = state.pool.acquire().await?;
    let (_, owner) = lister(&mut reads, member, organization_id).await?;
    let facts = members::facts(&mut reads, Some(organization_id), owner, Some(member)).await?;
    let (reasons, told) =
        members::restricted_for(&mut reads, organization_id, owner, member).await?;
    Ok(Json(PostingRestriction {
        restricted_until: facts.restricted_until,
        reasons,
        told,
    }))
}

/// 새 매물을 만든다. 첫 판은 아무도 못 보는 초안이다. 중개보조원이 만든 매물은 그 사무소의 대표가, 대표가 없으면 가장 오래된 소속 공인중개사가 담당한다. `photos` 에는 부른 회원이 올리고 확인까지 마친 사진만 적는다(`photo_not_ready`).
#[utoipa::path(
    post,
    path = "/v1/listings",
    operation_id = "createListing",
    params(
        Lister,
        ("Idempotency-Key" = Option<String>, Header, description = "만드는 쪽이 정한 값. 같은 값으로 다시 보내면 새로 만들지 않고 이미 만든 매물을 답한다."),
    ),
    request_body = openapi::ListingFields,
    responses((status = 201, description = "만든 매물. `ETag` 를 다음 쓰기의 `If-Match` 로 보낸다.", body = ListingView))
)]
pub(crate) async fn create(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Query(Lister { organization_id }): Query<Lister>,
    headers: HeaderMap,
    Json(fields): Json<Fields>,
) -> Answer<Response> {
    let member = caller.member_id;
    let mut reads = state.pool.acquire().await?;
    let (seat, owner) = lister(&mut reads, member, organization_id).await?;
    let key = headers
        .get(IDEMPOTENCY_KEY)
        .map(|key| {
            key.to_str()
                .ok()
                .filter(|key| (1..=200).contains(&key.len()))
        })
        .map(|key| key.ok_or(Reason::BadIdempotencyKey))
        .transpose()?;
    let earlier = made(&mut reads, organization_id, owner, key).await?;
    drop(reads);
    if let Some(listing_id) = earlier {
        return created(&state, listing_id, member).await;
    }
    if seat.kind == OrganizationKind::Business {
        state
            .members
            .ask_the_tax_office(member, organization_id)
            .await;
    }
    let organization = Organization {
        organization_id,
        kind: seat.kind,
    };
    let way = match seat.kind {
        OrganizationKind::Brokerage => Way::Brokered,
        OrganizationKind::Business => Way::Direct,
    };
    let mut body = state.contract.written(fields, None, way);
    accepted(&state, None, &body)?;
    place::on_write(state.places.as_deref(), &mut body, None).await;
    let mut tx = state.pool.begin().await?;
    let facts = members::facts(&mut tx, Some(organization_id), owner, Some(member)).await?;
    may_be_public(&facts)?;
    photo::put_up(&mut tx, member, None, &body).await?;
    let listing = Listing::made(organization, owner, body, &state.contract);
    let write = Write {
        action: "create",
        actor: Some(Actor::Member(&caller.subject)),
        member: Some(member),
        written_as: seat.written_as(),
        reason: None,
        beside: None,
    };
    if let Err(error) = commit_in(&mut tx, &state.contract, None, &listing, key, &write).await {
        tx.rollback().await?;
        // The same ask, sent twice at once: the other one made it.
        let mut reads = state.pool.acquire().await?;
        let twin = made(&mut reads, organization_id, owner, key).await?;
        drop(reads);
        return created(&state, twin.ok_or(error)?, member).await;
    }
    tx.commit().await?;
    created(&state, listing.listing_id, member).await
}

/// The listing made with `key` before for `owner` at `organization`, where the caller has a seat.
async fn made(
    reads: &mut PgConnection,
    organization: Uuid,
    owner: Option<Uuid>,
    key: Option<&str>,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT listing_id FROM listing.listing \
         WHERE organization_id = $1 AND owner_member_id = $2 AND idempotency_key = $3",
    )
    .bind(organization)
    .bind(owner)
    .bind(key)
    .fetch_optional(reads)
    .await
}

async fn created(state: &AppState, listing_id: Uuid, member: Uuid) -> Answer<Response> {
    let mut response = written(state, listing_id, Some(member)).await?;
    *response.status_mut() = StatusCode::CREATED;
    if let Ok(location) = HeaderValue::from_str(&format!("/v1/listings/{listing_id}")) {
        response.headers_mut().insert(LOCATION, location);
    }
    Ok(response)
}

/// Whether `body` may follow `before` ([`crate::fields::Contract::violations`], [`unsaid`]).
fn accepted(state: &AppState, before: Option<&Fields>, body: &Fields) -> Result<(), Reason> {
    let mut violations = state.contract.violations(body);
    violations.extend(unsaid(before, body));
    if violations.is_empty() {
        Ok(())
    } else {
        Err(Reason::BadFields(violations))
    }
}

/// 매물을 고친다. 공개된 매물은 바로 바뀌고, 직거래 매물에서 어디를 얼마나 파는지가 바뀌면 심사가 끝날 때까지 공개된 판이 그대로 보인다. 공개된 중개 매물에서 꼭 적어야 하는 것을 지울 수는 없다(`missing`). `photos` 에는 이 매물에 있던 사진과 부른 회원이 올리고 확인까지 마친 사진만 적는다(`photo_not_ready`).
#[utoipa::path(
    put,
    path = "/v1/listings/{listing_id}",
    operation_id = "editListing",
    params(
        ("listing_id" = Uuid, Path, description = "매물."),
        ("If-Match" = String, Header, description = "고치는 판의 `ETag`."),
    ),
    request_body = openapi::ListingFields,
    responses((status = 200, description = "고친 매물.", body = ListingView))
)]
pub(crate) async fn edit(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
    Json(sent): Json<Fields>,
) -> Answer<Response> {
    let mut found = None;
    let (mut tx, listing, written_as, mut body) = loop {
        let mut tx = state.pool.begin().await?;
        let (listing, written_as) = held(&mut tx, listing_id, caller.member_id, &headers).await?;
        let before = Some(&listing.body);
        let mut body = state.contract.written(sent.clone(), before, listing.way());
        accepted(&state, before, &body)?;
        photo::put_up(&mut tx, caller.member_id, Some(listing_id), &body).await?;
        let new = place::unplaced(&body, before);
        if new.is_empty() || found.is_some() {
            place::placed(&mut body, before, &found.unwrap_or_default());
            break (tx, listing, written_as, body);
        }
        // Where new land is is asked with neither the listing nor a connection held: it is read again after.
        tx.rollback().await?;
        found = Some(place::find(state.places.as_deref(), place::ON_WRITE, new).await);
    };
    let before = &listing.body;
    let step = Step::Edit {
        reviewed_fields: state.contract.reviews_again(before, &body),
    };
    let to = allowed(&mut tx, &listing, caller.member_id, step).await?;
    if to == (Publication::Published, Revision::None) && listing.way() == Way::Brokered {
        // One put out before it was asked may lack it still; none that is out loses what it had.
        let lacked = state.contract.missing(before);
        let mut missing = state.contract.missing(&body);
        missing.retain(|one| !lacked.contains(one));
        Reason::unless_said(missing)?;
    }
    // An edit that leaves what review checked as it was keeps review's word on the owner's papers.
    if to == (Publication::Published, Revision::None) && listing.way() == Way::Direct {
        if let Some(verified) = before.get(OWNER_CHECKED) {
            body.insert(OWNER_CHECKED.to_owned(), verified.clone());
        }
    }
    let next = Listing {
        contract: state.contract.id.clone(),
        updated_at: Utc::now(),
        ..listing.next(to, body)
    };
    let write = by_member("edit", &caller, &written_as);
    commit_in(
        &mut tx,
        &state.contract,
        Some(&listing),
        &next,
        None,
        &write,
    )
    .await?;
    tx.commit().await?;
    written(&state, listing_id, Some(caller.member_id)).await
}

/// The field that says our review opened the title deed and heard every owner of it.
pub const OWNER_CHECKED: &str = "real_ownership_verified";

const fn by_member<'a>(
    action: &'a str,
    caller: &'a service_shell::access::ActingMember,
    written_as: &'a str,
) -> Write<'a> {
    Write {
        action,
        actor: Some(Actor::Member(caller.subject.as_str())),
        member: Some(caller.member_id),
        written_as,
        reason: None,
        beside: None,
    }
}

/// Where `step` by `member`, who holds `listing`, takes it.
async fn allowed(
    tx: &mut PgConnection,
    listing: &Listing,
    member: Uuid,
    step: Step,
) -> Answer<(Publication, Revision)> {
    let facts = members::facts(tx, listing.organization_id(), listing.owner, Some(member)).await?;
    let from = (listing.state.publication, listing.state.revision);
    Ok(rules::step(from, listing.way(), By::Lister, step, &facts)?)
}

/// Takes `step`, which changes no field: the version it writes says what the one it goes on from said.
async fn take(
    state: &AppState,
    caller: &Caller<Member>,
    listing_id: Uuid,
    headers: &HeaderMap,
    step: Step,
    action: &str,
) -> Answer<Response> {
    let member = caller.member_id;
    if step == Step::Submit {
        // Only a business has a review to go to.
        if let Some(business) = of_member(state, listing_id, member).await? {
            state.members.ask_the_tax_office(member, business).await;
        }
    }
    let mut tx = state.pool.begin().await?;
    let (listing, written_as) = held(&mut tx, listing_id, member, headers).await?;
    let to = allowed(&mut tx, &listing, member, step).await?;
    if step == Step::Publish {
        Reason::unless_said(state.contract.missing(&listing.body))?;
    }
    let next = listing.stepped(step, to);
    let write = by_member(action, caller, &written_as);
    commit_in(
        &mut tx,
        &state.contract,
        Some(&listing),
        &next,
        None,
        &write,
    )
    .await?;
    tx.commit().await?;
    written(state, listing_id, Some(member)).await
}

/// The organization of `listing_id`, when `member` is of it.
async fn of_member(state: &AppState, listing_id: Uuid, member: Uuid) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT l.organization_id FROM listing.listing l JOIN member.membership_current m USING (organization_id) \
         WHERE l.listing_id = $1 AND m.member_id = $2",
    )
    .bind(listing_id)
    .bind(member)
    .fetch_optional(&state.pool)
    .await
}

/// 직거래 매물의 고친 것을 심사에 맡긴다.
#[utoipa::path(
    post,
    path = "/v1/listings/{listing_id}/submit",
    operation_id = "submitListing",
    params(
        ("listing_id" = Uuid, Path, description = "매물."),
        ("If-Match" = String, Header, description = "맡기는 판의 `ETag`."),
    ),
    responses((status = 200, description = "맡긴 매물.", body = ListingView))
)]
pub(crate) async fn submit(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
) -> Answer<Response> {
    take(
        &state,
        &caller,
        listing_id,
        &headers,
        Step::Submit,
        "submit",
    )
    .await
}

/// 사무소 매물의 고친 것을 바로 공개한다. 중개 매물에 꼭 적어야 하는 것이 빠졌으면 공개하지 않고 무엇이 빠졌는지 돌려준다(`missing`).
#[utoipa::path(
    post,
    path = "/v1/listings/{listing_id}/publish",
    operation_id = "publishListing",
    params(
        ("listing_id" = Uuid, Path, description = "매물."),
        ("If-Match" = String, Header, description = "공개하는 판의 `ETag`."),
    ),
    responses((status = 200, description = "공개한 매물.", body = ListingView))
)]
pub(crate) async fn publish(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
) -> Answer<Response> {
    take(
        &state,
        &caller,
        listing_id,
        &headers,
        Step::Publish,
        "publish",
    )
    .await
}

/// 심사에 맡긴 것을 도로 가져온다. 다시 고칠 수 있다.
#[utoipa::path(
    post,
    path = "/v1/listings/{listing_id}/withdraw",
    operation_id = "withdrawListing",
    params(
        ("listing_id" = Uuid, Path, description = "매물."),
        ("If-Match" = String, Header, description = "가져오는 판의 `ETag`."),
    ),
    responses((status = 200, description = "가져온 매물.", body = ListingView))
)]
pub(crate) async fn withdraw(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
) -> Answer<Response> {
    take(
        &state,
        &caller,
        listing_id,
        &headers,
        Step::Withdraw,
        "withdraw",
    )
    .await
}

/// 고치던 것을 버린다. 공개된 판은 그대로고, 한 번도 공개한 적이 없으면 매물이 끝난다.
#[utoipa::path(
    post,
    path = "/v1/listings/{listing_id}/discard",
    operation_id = "discardListing",
    params(
        ("listing_id" = Uuid, Path, description = "매물."),
        ("If-Match" = String, Header, description = "버리는 판의 `ETag`."),
    ),
    responses((status = 200, description = "버린 뒤의 매물.", body = ListingView))
)]
pub(crate) async fn discard(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
) -> Answer<Response> {
    take(
        &state,
        &caller,
        listing_id,
        &headers,
        Step::Discard,
        "discard",
    )
    .await
}

/// 공개를 끝내는 까닭.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CloseReason {
    /// 거래했다.
    Sold,
    /// 더 내놓지 않는다.
    Withdrawn,
}

/// 매물을 내릴 때 적는 것.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Closing {
    /// 까닭.
    reason: CloseReason,
}

/// 공개된 매물을 내린다. 고치던 것이나 심사 중인 것도 같이 끝난다. 다시 고쳐서 올릴 수 있다.
#[utoipa::path(
    post,
    path = "/v1/listings/{listing_id}/close",
    operation_id = "closeListing",
    params(
        ("listing_id" = Uuid, Path, description = "매물."),
        ("If-Match" = String, Header, description = "내리는 판의 `ETag`."),
    ),
    request_body = Closing,
    responses((status = 200, description = "내린 매물.", body = ListingView))
)]
pub(crate) async fn close(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
    Json(Closing { reason }): Json<Closing>,
) -> Answer<Response> {
    let ending = match reason {
        CloseReason::Sold => Ending::Sold,
        CloseReason::Withdrawn => Ending::Withdrawn,
    };
    take(
        &state,
        &caller,
        listing_id,
        &headers,
        Step::Close(ending),
        "close",
    )
    .await
}

/// Ends `listing_id` by `step`, which the audit log calls `action`, for one of our own programs; `false` when it has
/// ended already.
///
/// # Errors
/// The store refuses a read or the write.
pub async fn ended_by_program(
    store: impl Acquire<'_, Database = Postgres>,
    contract: &Contract,
    listing_id: Uuid,
    (step, action): (Step, &str),
    actor: Actor<'_>,
) -> anyhow::Result<bool> {
    let mut tx = store.begin().await?;
    let Some(listing) = store::load_to_write(&mut tx, listing_id).await? else {
        return Ok(false);
    };
    let state = listing.state;
    let Some(to) = state::next(state.publication, state.revision, listing.way(), step) else {
        return Ok(false);
    };
    let write = Write {
        action,
        actor: Some(actor),
        member: None,
        written_as: "system",
        reason: None,
        beside: None,
    };
    let next = listing.stepped(step, to);
    commit_in(&mut tx, contract, Some(&listing), &next, None, &write).await?;
    tx.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use axum::http::{header::IF_MATCH, HeaderMap, HeaderValue};

    use super::{named, Reason};

    #[test]
    fn a_write_names_a_version_by_its_strong_tag_alone() {
        let mut headers = HeaderMap::new();
        assert_eq!(named(&headers), Err(Reason::VersionUnnamed));
        for (value, version) in [
            ("\"3\"", Ok(3)),
            ("W/\"3\"", Err(Reason::VersionChanged)),
            ("3", Err(Reason::VersionChanged)),
            ("*", Err(Reason::VersionChanged)),
        ] {
            headers.insert(IF_MATCH, HeaderValue::from_static(value));
            assert_eq!(named(&headers), version, "{value}");
        }
    }
}
