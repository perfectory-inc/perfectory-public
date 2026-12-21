//! A listing's writes (slice 4).
//!
//! Every write is one transition of the contract (`x-listing.transitions`): it appends the listing's next version of
//! the transition's status, with its outbox event and one audit event of source `listing`, in one transaction. Who may
//! make it is the transition's `by`: the listing's owner (the member the store names), a member of its office (the
//! member service's membership answers), or a reviewer (a token holding one of the contract's `reviewers` roles). A
//! write names the version it changes in `If-Match`; another version is `412`.

// A refusal is the request's answer itself, made once per request: boxing it buys nothing.
#![allow(clippy::result_large_err)]

use std::collections::BTreeSet;

use anyhow::{bail, Context};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foundation_identity_token::{
    IdentityTokenVerificationError, IdentityTokenVerifier, VerifiedMember,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    append_in, held, in_review, members_listings, published, rejection, AppState, Audience,
    Contract, Held, Mine,
};

/// The fields the service sets on every version; a write's body cannot set them. The way of the deal follows who
/// lists it: an office's listing is brokered, a business's direct.
const SERVER_FIELDS: [&str; 7] = [
    "listing_id",
    "transaction_method",
    "version",
    "status",
    "published_at",
    "updated_at",
    "place_id",
];

/// Who may make a transition.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum Party {
    /// The member the listing names its owner.
    Owner,
    /// A member of the office the listing names.
    Broker,
    /// A representative of the business the listing names (직거래).
    Business,
    /// A token holding a reviewer role.
    Reviewer,
    /// The daily erasure run (`foundation-listing-api erase-owner`), never a request.
    System,
}

/// One way a listing may change.
#[derive(Debug, Deserialize)]
pub struct Transition {
    /// Its name: the route's and the audit event's (`listing.<action>`).
    pub action: String,
    /// The status of the listing's newest version it starts from; `None` for a new listing.
    pub from: Option<String>,
    /// The status of the version it appends.
    pub to: String,
    /// Who may make it.
    pub by: Vec<Party>,
    /// The one way of the deal (`transaction_method`) it is for; any when `None`.
    #[serde(default)]
    pub method: Option<String>,
}

impl Transition {
    /// Whether a request may make it: one of `by` is a caller, not the system alone.
    #[must_use]
    pub fn routed(&self) -> bool {
        self.by.iter().any(|party| *party != Party::System)
    }
}

/// The contract's transitions and reviewer roles.
#[derive(Debug)]
pub struct Lifecycle {
    /// Every transition.
    pub transitions: Vec<Transition>,
    /// The role keys a reviewer's token holds one of.
    pub reviewers: BTreeSet<String>,
    /// What a report may say and how a reviewer decides it.
    pub report: crate::report::Reporting,
}

impl Lifecycle {
    /// The lifecycle `x-listing` of `schema` declares.
    ///
    /// # Errors
    /// It declares none, or a transition names a status the contract does not have.
    pub fn from_contract(schema: &Value) -> anyhow::Result<Self> {
        let declared = &schema["x-listing"];
        let transitions: Vec<Transition> = serde_json::from_value(declared["transitions"].clone())
            .context("config/listing.contract.json x-listing.transitions")?;
        let reviewers: BTreeSet<String> = serde_json::from_value(declared["reviewers"].clone())
            .context("config/listing.contract.json x-listing.reviewers")?;
        let statuses: Vec<&str> = schema["properties"]["status"]["enum"]
            .as_array()
            .context("the contract's status has no enum")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let methods: Vec<&str> = schema["properties"]["transaction_method"]["enum"]
            .as_array()
            .context("the contract's transaction_method has no enum")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for transition in &transitions {
            if let Some(method) = &transition.method {
                if !methods.contains(&method.as_str()) {
                    bail!(
                        "transition {} is for the way of the deal {method}, which the contract has not",
                        transition.action
                    );
                }
            }
            for status in transition.from.iter().chain([&transition.to]) {
                if !statuses.contains(&status.as_str()) {
                    bail!(
                        "transition {} names the status {status}, which the contract has not",
                        transition.action
                    );
                }
            }
        }
        if !transitions
            .iter()
            .any(|t| t.action == "create" && t.from.is_none())
        {
            bail!("the contract declares no create transition");
        }
        let report = serde_json::from_value(declared["report"].clone())
            .context("config/listing.contract.json x-listing.report")?;
        Ok(Self {
            transitions,
            reviewers,
            report,
        })
    }

    /// The transition `action` from `from` of a listing whose way of the deal is `method`, or `None`.
    #[must_use]
    pub fn find(&self, action: &str, from: Option<&str>, method: &str) -> Option<&Transition> {
        self.transitions.iter().find(|t| {
            t.action == action
                && t.from.as_deref() == from
                && t.method.as_deref().is_none_or(|only| only == method)
        })
    }

    /// Whether `action` is a transition of an existing listing (any `from`) a request may make.
    #[must_use]
    pub fn acts(&self, action: &str) -> bool {
        self.transitions
            .iter()
            .any(|t| t.action == action && t.from.is_some() && t.routed())
    }
}

pub use crate::members::{MemberError, Members};

/// What the writes need beyond the store: the contract, the lifecycle, the token verifier and the member service.
pub struct Writes {
    /// The contract that checks each version.
    pub contract: Contract,
    /// Its transitions.
    pub lifecycle: Lifecycle,
    /// Verifies a caller's sign-in token.
    pub verifier: IdentityTokenVerifier,
    /// Answers who the caller is a member as, and of which office.
    pub members: Members,
}

/// A verified caller.
pub(crate) struct Caller {
    /// The token's subject: the audit event's actor.
    pub(crate) subject: String,
    /// The member the token's person is, when one.
    pub(crate) member: Option<Uuid>,
    /// The token holds a reviewer role.
    pub(crate) reviewer: bool,
}

/// An answer that ends the write.
pub(crate) type Refusal = Response;

pub(crate) fn status(code: StatusCode, detail: &str) -> Refusal {
    (code, Json(json!({ "detail": detail }))).into_response()
}

fn unavailable(error: MemberError) -> Refusal {
    match error {
        MemberError::Unauthorized => StatusCode::UNAUTHORIZED.into_response(),
        MemberError::Unavailable => status(
            StatusCode::SERVICE_UNAVAILABLE,
            "the member service did not answer",
        ),
    }
}

/// The refusal of a business's listing when the tax office, asked now, holds the business suspended or closed: a new
/// listing or one submitted for review waits until it opens (the daily standing run's rule, asked again as it lists).
async fn tax_office_refuses(writes: &Writes, business: Option<Uuid>) -> Option<Refusal> {
    let standing = writes.members.standing(business?).await?;
    matches!(standing.as_str(), "suspended" | "closed").then(|| {
        status(
            StatusCode::FORBIDDEN,
            &format!("the tax office holds the business {standing}"),
        )
    })
}

pub(crate) fn writes(state: &AppState) -> Result<&Writes, Refusal> {
    state.writes.as_deref().ok_or_else(|| {
        status(
            StatusCode::SERVICE_UNAVAILABLE,
            "this service takes no writes",
        )
    })
}

/// The token of `Authorization: Bearer <token>`.
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

/// The bearer token of `headers` and what it verifies as.
async fn verified<'h>(
    writes: &Writes,
    headers: &'h HeaderMap,
) -> Result<(&'h str, VerifiedMember), Refusal> {
    let token = bearer(headers).ok_or_else(|| StatusCode::UNAUTHORIZED.into_response())?;
    let verified = writes
        .verifier
        .verify_member(token)
        .await
        .map_err(|error| match error {
            IdentityTokenVerificationError::Unauthorized => {
                StatusCode::UNAUTHORIZED.into_response()
            }
            IdentityTokenVerificationError::Infrastructure => {
                tracing::error!("the identity provider's keys could not be read");
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            }
        })?;
    Ok((token, verified))
}

/// The member the caller of `headers` is, when one; the answer that ends the request when the service takes no
/// writes or the caller is not verified.
pub(crate) async fn member(state: &AppState, headers: &HeaderMap) -> Result<Option<Uuid>, Refusal> {
    Ok(caller(writes(state)?, headers).await?.member)
}

pub(crate) async fn caller(writes: &Writes, headers: &HeaderMap) -> Result<Caller, Refusal> {
    let (token, verified) = verified(writes, headers).await?;
    let reviewer = !verified.roles.is_disjoint(&writes.lifecycle.reviewers);
    // The member service takes a member's token alone: a reviewer's staff token is no member there.
    let member = match writes.members.member_id(token).await {
        Err(MemberError::Unauthorized) if reviewer => None,
        member => member.map_err(unavailable)?,
    };
    Ok(Caller {
        reviewer,
        subject: verified.subject,
        member,
    })
}

/// The audience of the caller of `headers` ([`Audience`]): anyone without a token (or on a service that takes no
/// writes, so verifies none); a verified business when the token's member represents a business now. A member of an
/// office alone is anyone: a rival office would read the lots an owner sells quietly. A token that does not verify is
/// `401`; a member service that does not answer leaves the caller anyone.
pub(crate) async fn audience(state: &AppState, headers: &HeaderMap) -> Result<Audience, Refusal> {
    let (Some(writes), Some(_)) = (state.writes.as_deref(), bearer(headers)) else {
        return Ok(Audience::Anyone);
    };
    let (token, verified) = verified(writes, headers).await?;
    match writes.members.businesses(token).await {
        Ok(businesses) if businesses.is_empty() => Ok(Audience::Anyone),
        Ok(_) => Ok(Audience::VerifiedBusiness),
        Err(MemberError::Unauthorized) => {
            // A reviewer's staff token is no member's there: it reads as anyone.
            if verified.roles.is_disjoint(&writes.lifecycle.reviewers) {
                Err(StatusCode::UNAUTHORIZED.into_response())
            } else {
                Ok(Audience::Anyone)
            }
        }
        Err(MemberError::Unavailable) => Ok(Audience::Anyone),
    }
}

/// The published listing `listing_id` when the caller of `headers` sees it: its audience does ([`Audience`]), or the
/// caller is one of its parties (its owner, a member of its office, a representative of its business, a reviewer);
/// `404` for any other.
pub(crate) async fn seen(
    state: &AppState,
    headers: &HeaderMap,
    listing_id: Uuid,
) -> Result<Value, Refusal> {
    let not_found = || StatusCode::NOT_FOUND.into_response();
    let failed = |error: anyhow::Error| {
        tracing::error!(%listing_id, error = format!("{error:#}"), "a listing read failed");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    };
    let listing = published(&state.pool, listing_id)
        .await
        .map_err(failed)?
        .ok_or_else(not_found)?;
    if Audience::Anyone.sees(&listing) {
        return Ok(listing);
    }
    if audience(state, headers).await?.sees(&listing) {
        return Ok(listing);
    }
    let (Some(writes), Some(_)) = (state.writes.as_deref(), bearer(headers)) else {
        return Err(not_found());
    };
    let caller = caller(writes, headers).await?;
    let held = held(&state.pool, listing_id)
        .await
        .map_err(failed)?
        .ok_or_else(not_found)?;
    if parties(writes, &caller, held.owner, held.brokerage, held.business)
        .await?
        .is_empty()
    {
        return Err(not_found());
    }
    Ok(listing)
}

/// Signed GETs of `listing`'s photos in their order, and when they end (`None` with no photo).
async fn signed_photos(
    state: &AppState,
    listing: &Value,
) -> Result<(Vec<Value>, Option<chrono::DateTime<chrono::Utc>>), Refusal> {
    let keys: Vec<&str> = listing["photos"]
        .as_array()
        .map(|photos| photos.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if keys.is_empty() {
        return Ok((Vec::new(), None));
    }
    let Some(store) = state.photos.as_deref() else {
        return Err(status(
            StatusCode::SERVICE_UNAVAILABLE,
            "this service takes no photos",
        ));
    };
    match crate::photo::signed(store, &keys).await {
        Ok((photos, expires_at)) => Ok((photos, Some(expires_at))),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "the photo store failed");
            Err(status(
                StatusCode::SERVICE_UNAVAILABLE,
                "the photo store did not answer",
            ))
        }
    }
}

/// `GET /v1/listings/{listing_id}/photos`: signed GETs of a seen listing's photos.
///
/// Only for one the edge does not serve ([`seen`] by fewer than anyone): a listing anyone sees is `404` here, its
/// photos at the edge.
pub async fn shown_photos(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(listing_id): Path<Uuid>,
) -> Response {
    let listing = match seen(&state, &headers, listing_id).await {
        Ok(listing) if !Audience::Anyone.sees(&listing) => listing,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(refusal) => return refusal,
    };
    match signed_photos(&state, &listing).await {
        Ok((photos, expires_at)) => {
            Json(json!({ "photos": photos, "expires_at": expires_at })).into_response()
        }
        Err(refusal) => refusal,
    }
}

/// The parties `caller` is of a listing that names `owner` and `brokerage` or `business`.
///
/// The owner is a party only while they are still of the listing's office or business: the listing is the office's
/// (12-02 notifications brief 12.1), and one who left it keeps no hold on it.
async fn parties(
    writes: &Writes,
    caller: &Caller,
    owner: Option<Uuid>,
    brokerage: Option<Uuid>,
    business: Option<Uuid>,
) -> Result<BTreeSet<Party>, Refusal> {
    let mut parties = BTreeSet::new();
    if caller.reviewer {
        parties.insert(Party::Reviewer);
    }
    if let Some(member) = caller.member {
        let of = match (brokerage, business) {
            (Some(brokerage), _) => writes
                .members
                .holds(brokerage, member)
                .await
                .map_err(unavailable)?
                .map(|_| Party::Broker),
            (None, Some(business)) => writes
                .members
                .represents(business, member)
                .await
                .map_err(unavailable)?
                .map(|_| Party::Business),
            (None, None) => None,
        };
        if let Some(of) = of {
            parties.insert(of);
            if owner == Some(member) {
                parties.insert(Party::Owner);
            }
        }
    }
    Ok(parties)
}

/// The way of the deal of a listing listed by `brokerage` (brokered) or by a business (direct).
pub(crate) const fn method_of(brokerage: Option<Uuid>) -> &'static str {
    if brokerage.is_some() {
        "brokerage"
    } else {
        "direct"
    }
}

/// What a write's `If-Match` names.
#[derive(Debug, Eq, PartialEq)]
enum IfMatch {
    /// No `If-Match`.
    Absent,
    /// A version, by its strong tag `"<version>"`.
    Version(i64),
    /// Anything else (a weak tag, `*`), which never matches a write.
    Other,
}

fn if_match(headers: &HeaderMap) -> IfMatch {
    let Some(value) = headers.get(header::IF_MATCH) else {
        return IfMatch::Absent;
    };
    value
        .to_str()
        .ok()
        .and_then(|value| value.trim().strip_prefix('"'))
        .and_then(|tag| tag.strip_suffix('"'))
        .and_then(|version| version.parse().ok())
        .map_or(IfMatch::Other, IfMatch::Version)
}

/// A read for review is a reviewer's: a token holding one of the contract's `reviewers` roles. It asks the member
/// service nothing.
pub(crate) async fn reviewer(state: &AppState, headers: &HeaderMap) -> Result<String, Refusal> {
    let writes = writes(state)?;
    let (_, verified) = verified(writes, headers).await?;
    if verified.roles.is_disjoint(&writes.lifecycle.reviewers) {
        return Err(status(
            StatusCode::FORBIDDEN,
            "only a reviewer reads listings for review",
        ));
    }
    Ok(verified.subject)
}

/// The page a review list asks for.
#[derive(Debug, Deserialize)]
pub struct ReviewPage {
    pub(crate) limit: Option<i64>,
    pub(crate) cursor: Option<String>,
}

/// The most listings one review page holds, and how many it holds unasked.
pub(crate) const REVIEW_LIMIT: (i64, i64) = (200, 50);

/// The key a review page starts after, `<microseconds>.<listing id>`, as the page before gave it.
pub(crate) fn review_cursor(cursor: &str) -> Option<(i64, Uuid)> {
    let (waited, id) = cursor.split_once('.')?;
    Some((waited.parse().ok()?, id.parse().ok()?))
}

/// `GET /v1/review/listings`: the listings waiting for review, the longest waiting first. A listing's version is in its
/// document; a publish or a reject names it in `If-Match`.
pub async fn review_queue(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(page): Query<ReviewPage>,
) -> Response {
    if let Err(refusal) = reviewer(&state, &headers).await {
        return refusal;
    }
    let limit = page.limit.unwrap_or(REVIEW_LIMIT.1);
    if !(1..=REVIEW_LIMIT.0).contains(&limit) {
        return status(StatusCode::BAD_REQUEST, "limit is 1 to 200");
    }
    let after = match page.cursor.as_deref().map(review_cursor) {
        None => None,
        Some(Some(after)) => Some(after),
        Some(None) => return status(StatusCode::BAD_REQUEST, "cursor is one a page gave"),
    };
    match in_review(&state.pool, after, limit + 1).await {
        Ok(mut rows) => {
            let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            let next_cursor = more
                .then(|| rows.last().map(|(_, waited, id)| format!("{waited}.{id}")))
                .flatten();
            let listings: Vec<Value> = rows.into_iter().map(|(document, _, _)| document).collect();
            Json(json!({ "listings": listings, "next_cursor": next_cursor })).into_response()
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "the review list read failed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// `GET /v1/review/listings/{listing_id}`: a listing's newest version, whatever its status.
pub async fn review_one(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(listing_id): Path<Uuid>,
) -> Response {
    if let Err(refusal) = reviewer(&state, &headers).await {
        return refusal;
    }
    match held(&state.pool, listing_id).await {
        Ok(Some(held)) => Json(held.document).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a listing read failed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// The page a member's list asks for: whose listings (`scope`), and how many after where.
#[derive(Debug, Deserialize)]
pub struct MinePage {
    scope: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
}

/// `GET /v1/listings/mine`: a member's listings, in pages as the review queue.
///
/// Each one's newest version whatever its status, the latest written first, with the reason of a rejection not yet
/// left behind; `scope=office` reads instead those of the offices the member holds a place in and the businesses they
/// represent (a party to each, as its broker or its business).
pub async fn mine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(page): Query<MinePage>,
) -> Response {
    let writes = match writes(&state) {
        Ok(writes) => writes,
        Err(refusal) => return refusal,
    };
    let limit = page.limit.unwrap_or(REVIEW_LIMIT.1);
    if !(1..=REVIEW_LIMIT.0).contains(&limit) {
        return status(StatusCode::BAD_REQUEST, "limit is 1 to 200");
    }
    let after = match page.cursor.as_deref().map(review_cursor) {
        None => None,
        Some(Some(after)) => Some(after),
        Some(None) => return status(StatusCode::BAD_REQUEST, "cursor is one a page gave"),
    };
    let office = match page.scope.as_deref() {
        None | Some("own") => false,
        Some("office") => true,
        Some(_) => return status(StatusCode::BAD_REQUEST, "scope is own or office"),
    };
    let token = match verified(writes, &headers).await {
        Ok((token, _)) => token,
        Err(refusal) => return refusal,
    };
    let member = match writes.members.member_id(token).await {
        Ok(Some(member)) => member,
        Ok(None) => return status(StatusCode::FORBIDDEN, "only a member has listings"),
        Err(error) => return unavailable(error),
    };
    let (offices, businesses) = if office {
        match (
            writes.members.offices(token).await,
            writes.members.businesses(token).await,
        ) {
            (Ok(offices), Ok(businesses)) => (offices, businesses),
            (Err(error), _) | (_, Err(error)) => return unavailable(error),
        }
    } else {
        (Vec::new(), Vec::new())
    };
    let mine = if office {
        Mine::ByOffices(&offices, &businesses)
    } else {
        Mine::Owned(member)
    };
    match members_listings(&state.pool, mine, after, limit + 1).await {
        Ok(mut rows) => {
            let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            let next_cursor = more
                .then(|| rows.last().map(|(_, _, stamp, id)| format!("{stamp}.{id}")))
                .flatten();
            let listings: Vec<Value> = rows
                .into_iter()
                .map(|(listing, reason, _, _)| json!({ "listing": listing, "rejection_reason": reason }))
                .collect();
            Json(json!({ "listings": listings, "next_cursor": next_cursor })).into_response()
        }
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "a member's listings read failed"
            );
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// `GET /v1/listings/{listing_id}/newest`: a listing's newest version for its parties, with its photos' signed GETs.
///
/// Whatever its status; the parties are its owner, a member of its office and a reviewer, and anyone else is `404`.
pub async fn newest_one(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(listing_id): Path<Uuid>,
) -> Response {
    let writes = match writes(&state) {
        Ok(writes) => writes,
        Err(refusal) => return refusal,
    };
    let caller = match caller(writes, &headers).await {
        Ok(caller) => caller,
        Err(refusal) => return refusal,
    };
    let held = match held(&state.pool, listing_id).await {
        Ok(Some(held)) => held,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a listing read failed");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    match parties(writes, &caller, held.owner, held.brokerage, held.business).await {
        Ok(parties) if parties.is_empty() => return StatusCode::NOT_FOUND.into_response(),
        Ok(_) => {}
        Err(refusal) => return refusal,
    }
    let (photos, expires_at) = match signed_photos(&state, &held.document).await {
        Ok(signed) => signed,
        Err(refusal) => return refusal,
    };
    let rejection_reason = match rejection(&state.pool, listing_id).await {
        Ok(reason) => reason,
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a rejection's reason read failed");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    Json(json!({
        "listing": held.document,
        "photos": photos,
        "expires_at": expires_at,
        "rejection_reason": rejection_reason,
    }))
    .into_response()
}

/// The tag of `version`.
fn etag(version: i64) -> HeaderValue {
    HeaderValue::from_str(&format!("\"{version}\"")).unwrap_or(HeaderValue::from_static("\"\""))
}

/// A body's fields, the server's left out; `422` for a body that is no JSON object.
fn fields(body: &[u8]) -> Result<serde_json::Map<String, Value>, Refusal> {
    match serde_json::from_slice(body) {
        Ok(Value::Object(mut fields)) => {
            for field in SERVER_FIELDS {
                fields.remove(field);
            }
            Ok(fields)
        }
        _ => Err(status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the body is a JSON object of the listing's fields",
        )),
    }
}

/// Who makes a write, as its audit event names it.
#[derive(Clone, Copy)]
pub(crate) enum Actor<'a> {
    /// A member, by the token's subject: source `listing`, the actor verified.
    Member(&'a str),
    /// The erasure run: source `erasure`, its own, so it never writes an event that reads as the listing service's.
    Erasure,
    /// The daily standing run (`hold`): source `listing`, a system's change, no person's.
    Standing,
}

/// One audit event of `actor`'s source in `tx` for the listing `listing_id`, its action `listing.<action>`.
#[allow(clippy::too_many_arguments)]
async fn audit(
    tx: &mut PgConnection,
    action: &str,
    actor: Actor<'_>,
    listing_id: Uuid,
    before: Option<&Value>,
    after: &Value,
    reason: Option<&str>,
) -> Result<(), sqlx::Error> {
    audit_object(
        tx,
        "listing",
        &format!("listing.{action}"),
        actor,
        &listing_id.to_string(),
        before,
        after,
        reason,
    )
    .await
}

/// One audit event of `actor`'s source in `tx`: `action` on the object `object_type` `object_id`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn audit_object(
    tx: &mut PgConnection,
    object_type: &str,
    action: &str,
    actor: Actor<'_>,
    object_id: &str,
    before: Option<&Value>,
    after: &Value,
    reason: Option<&str>,
) -> Result<(), sqlx::Error> {
    let event_id = Uuid::now_v7();
    let operation = if before.is_none() { "create" } else { "modify" };
    let (source, kind, subject, verified) = match actor {
        Actor::Member(subject) => ("listing", "unlinked", subject, true),
        Actor::Erasure => ("erasure", "system", "erase-owner", false),
        Actor::Standing => ("listing", "system", "hold", false),
    };
    sqlx::query(
        "SELECT listing.audit($1, now(), $10, $2, $3, $4, $11, NULL, $5, NULL, \
         $12, NULL, $13, $6, $7, $8, $9, NULL, NULL, 'succeeded', NULL, NULL)",
    )
    .bind(event_id)
    .bind(event_id.to_string())
    .bind(action)
    .bind(operation)
    .bind(subject)
    .bind(object_id)
    .bind(before)
    .bind(after)
    .bind(reason)
    .bind(source)
    .bind(kind)
    .bind(verified)
    .bind(object_type)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}

/// What one write appends.
pub(crate) struct Write<'a> {
    pub(crate) action: &'a str,
    pub(crate) actor: Actor<'a>,
    pub(crate) document: Value,
    pub(crate) owner: Option<Uuid>,
    pub(crate) brokerage: Option<Uuid>,
    pub(crate) business: Option<Uuid>,
    pub(crate) before: Option<Value>,
    pub(crate) reason: Option<&'a str>,
    /// The contract `$id` the version records; this contract's when `None`.
    pub(crate) recorded: Option<&'a str>,
}

/// Appends `write`'s version with its outbox and audit events in one transaction; `false` when another write took its
/// version first.
pub(crate) async fn commit(
    pool: &PgPool,
    contract: &Contract,
    write: &Write<'_>,
) -> anyhow::Result<bool> {
    let mut tx = pool.begin().await?;
    if !append_in(
        &mut tx,
        contract,
        &write.document,
        write.owner,
        write.brokerage,
        write.business,
        write.recorded,
    )
    .await?
    {
        return Ok(false);
    }
    let after = json!({
        "version": write.document["version"],
        "status": write.document["status"],
        "brokerage_id": write.brokerage,
        "business_id": write.business,
    });
    let listing_id: Uuid = serde_json::from_value(write.document["listing_id"].clone())?;
    audit(
        &mut tx,
        write.action,
        write.actor,
        listing_id,
        write.before.as_ref(),
        &after,
        write.reason,
    )
    .await
    .context("the write's audit event could not be written")?;
    tx.commit().await?;
    Ok(true)
}

/// The answer to a write: the version, with its tag; `412` when its version was taken.
async fn written(
    state: &AppState,
    writes: &Writes,
    write: Write<'_>,
    created: StatusCode,
) -> Response {
    let violations = writes.contract.violations(&write.document);
    if !violations.is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "detail": "the listing breaks its contract", "violations": violations })),
        )
            .into_response();
    }
    match commit(&state.pool, &writes.contract, &write).await {
        Ok(true) => {
            if let Ok(listing_id) = serde_json::from_value(write.document["listing_id"].clone()) {
                crate::photo::marked_after(
                    state,
                    listing_id,
                    write.document["status"].as_str().unwrap_or_default(),
                )
                .await;
            }
            let version = write.document["version"].as_i64().unwrap_or_default();
            let mut response = (created, Json(write.document)).into_response();
            response.headers_mut().insert(header::ETAG, etag(version));
            response
        }
        Ok(false) => status(
            StatusCode::PRECONDITION_FAILED,
            "another write changed the listing first",
        ),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "a listing write failed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// `POST /v1/listings`'s query.
#[derive(Debug, Deserialize)]
pub struct CreateParams {
    /// The office the listing is listed by; the caller must be its member.
    pub brokerage_id: Option<Uuid>,
    /// The business that lists its own property (직거래); the caller must represent it.
    pub business_id: Option<Uuid>,
}

/// `POST /v1/listings`: a new listing, its first version a draft, owned by the caller.
///
/// One office or one business the caller is of lists it: a member lists as a broker or as a business whose 대표 the
/// tax office confirmed.
pub async fn create(
    State(state): State<AppState>,
    Query(params): Query<CreateParams>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let writes = match writes(&state) {
        Ok(writes) => writes,
        Err(refusal) => return refusal,
    };
    let caller = match caller(writes, &headers).await {
        Ok(caller) => caller,
        Err(refusal) => return refusal,
    };
    let Some(member) = caller.member else {
        return status(StatusCode::FORBIDDEN, "only a member lists");
    };
    let Some(transition) = writes
        .lifecycle
        .find("create", None, method_of(params.brokerage_id))
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let (held, refused) =
        match (params.brokerage_id, params.business_id) {
            (Some(brokerage), None) => (
                writes.members.holds(brokerage, member).await,
                "the caller is no member of the office",
            ),
            (None, Some(business)) => (
                writes.members.represents(business, member).await,
                "the caller does not represent the business",
            ),
            _ => return status(
                StatusCode::UNPROCESSABLE_ENTITY,
                "a listing is listed by one office (brokerage_id) or one business (business_id)",
            ),
        };
    match held {
        Ok(Some(false)) => {}
        // A suspended (휴업) office or business keeps its listings and lists nothing new until it opens again.
        Ok(Some(true)) => {
            return status(StatusCode::FORBIDDEN, "the office or business is suspended")
        }
        Ok(None) => return status(StatusCode::FORBIDDEN, refused),
        Err(error) => return unavailable(error),
    }
    if let Some(refusal) = tax_office_refuses(writes, params.business_id).await {
        return refusal;
    }
    // Only after the tie is known: a stranger learns nothing of an office's or a business's restriction.
    match crate::report::restricted(&state.pool, member, params.brokerage_id, params.business_id)
        .await
    {
        Ok(None) => {}
        Ok(Some(until)) => return crate::report::refused_until(until),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "a restriction read failed");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    }
    let mut document = match fields(&body) {
        Ok(fields) => fields,
        Err(refusal) => return refusal,
    };
    document.insert(
        "transaction_method".to_owned(),
        json!(method_of(params.brokerage_id)),
    );
    let listing_id = Uuid::now_v7();
    document.insert("listing_id".to_owned(), json!(listing_id));
    document.insert("version".to_owned(), json!(1));
    document.insert("status".to_owned(), json!(transition.to));
    document.insert("updated_at".to_owned(), json!(chrono::Utc::now()));
    document.insert("published_at".to_owned(), Value::Null);
    document.insert("place_id".to_owned(), Value::Null);
    let mut response = written(
        &state,
        writes,
        Write {
            action: &transition.action,
            actor: Actor::Member(&caller.subject),
            document: Value::Object(document),
            owner: Some(member),
            brokerage: params.brokerage_id,
            business: params.business_id,
            before: None,
            reason: None,
            recorded: None,
        },
        StatusCode::CREATED,
    )
    .await;
    if response.status() == StatusCode::CREATED {
        if let Ok(location) = HeaderValue::from_str(&format!("/v1/listings/{listing_id}")) {
            response.headers_mut().insert(header::LOCATION, location);
        }
    }
    response
}

/// `PUT /v1/listings/{listing_id}`: a new draft of the listing with the body's fields.
pub async fn edit(
    State(state): State<AppState>,
    Path(listing_id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let fields = match fields(&body) {
        Ok(fields) => fields,
        Err(refusal) => return refusal,
    };
    transition(&state, listing_id, "edit", &headers, Change::Fields(fields)).await
}

/// A transition's body: `reason`, which a rejection needs.
#[derive(Debug, Default, Deserialize)]
struct Reason {
    reason: Option<String>,
}

/// `POST /v1/listings/{listing_id}:{action}`: the transition `action` (submit, publish, reject, close).
pub async fn act(
    State(state): State<AppState>,
    Path(target): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some((listing_id, action)) = target
        .split_once(':')
        .and_then(|(id, action)| Some((Uuid::parse_str(id).ok()?, action)))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(writes) = writes(&state) else {
        return status(
            StatusCode::SERVICE_UNAVAILABLE,
            "this service takes no writes",
        );
    };
    if action == "edit" || !writes.lifecycle.acts(action) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let reason = if body.is_empty() {
        Reason::default()
    } else {
        match serde_json::from_slice::<Reason>(&body) {
            Ok(reason) => reason,
            Err(_) => {
                return status(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "the body is { \"reason\": \"…\" }",
                )
            }
        }
    };
    let reason = reason.reason.filter(|reason| !reason.trim().is_empty());
    if action == "reject" && reason.is_none() {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "a rejection gives its reason",
        );
    }
    transition(&state, listing_id, action, &headers, Change::Status(reason)).await
}

/// What a transition changes beyond the status: the fields (an edit) or nothing but its reason.
enum Change {
    Fields(serde_json::Map<String, Value>),
    Status(Option<String>),
}

/// Makes the transition `action` of `listing_id`.
///
/// `404` when there is no such listing or the caller is none of its parties, `428` without `If-Match`, `412` when it
/// names another version, `409` when its status allows no such transition, `403` when the caller is not one who may
/// make it.
#[allow(clippy::too_many_lines)] // one request's checks in the order its refusals are answered
async fn transition(
    state: &AppState,
    listing_id: Uuid,
    action: &str,
    headers: &HeaderMap,
    change: Change,
) -> Response {
    let writes = match writes(state) {
        Ok(writes) => writes,
        Err(refusal) => return refusal,
    };
    let caller = match caller(writes, headers).await {
        Ok(caller) => caller,
        Err(refusal) => return refusal,
    };
    let Held {
        document: current,
        owner,
        brokerage,
        business,
        ..
    } = match held(&state.pool, listing_id).await {
        Ok(Some(held)) => held,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a listing read failed");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let parties = match parties(writes, &caller, owner, brokerage, business).await {
        Ok(parties) if parties.is_empty() => return StatusCode::NOT_FOUND.into_response(),
        Ok(parties) => parties,
        Err(refusal) => return refusal,
    };
    let version = current["version"].as_i64().unwrap_or_default();
    match if_match(headers) {
        IfMatch::Absent => {
            return status(
                StatusCode::PRECONDITION_REQUIRED,
                "a write names the version it changes in If-Match",
            )
        }
        IfMatch::Version(named) if named == version => {}
        IfMatch::Version(_) | IfMatch::Other => {
            let mut refusal = status(
                StatusCode::PRECONDITION_FAILED,
                "the listing has a newer version",
            );
            refusal.headers_mut().insert(header::ETAG, etag(version));
            return refusal;
        }
    }
    let from = current["status"].as_str().unwrap_or_default();
    let Some(transition) = writes
        .lifecycle
        .find(action, Some(from), method_of(brokerage))
    else {
        return status(
            StatusCode::CONFLICT,
            &format!("a {from} listing has no {action}"),
        );
    };
    if !transition.by.iter().any(|party| parties.contains(party)) {
        return status(
            StatusCode::FORBIDDEN,
            &format!("the caller may not {action} this listing"),
        );
    }
    // A draft a member takes out (to review, or an office's straight to the public) is refused for a restricted owner,
    // office or business, a suspended (휴업) office and a business the tax office does not hold open.
    if from == "draft" && matches!(transition.to.as_str(), "in_review" | "published") {
        if let Some(refusal) = tax_office_refuses(writes, business).await {
            return refusal;
        }
        if let Some(member) = caller.member {
            if let Some(brokerage) = brokerage {
                match writes.members.holds(brokerage, member).await {
                    Ok(Some(true)) => {
                        return status(StatusCode::FORBIDDEN, "the office is suspended")
                    }
                    Ok(_) => {}
                    Err(error) => return unavailable(error),
                }
            }
            match crate::report::restricted(&state.pool, member, brokerage, business).await {
                Ok(None) => {}
                Ok(Some(until)) => return crate::report::refused_until(until),
                Err(error) => {
                    tracing::error!(%listing_id, error = format!("{error:#}"), "a restriction read failed");
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
            }
        }
    }
    let (mut document, reason) = match change {
        Change::Fields(fields) => {
            let mut document = fields;
            // A place resolved for a code stays only while the code is the same.
            let place = if document.get("primary_pnu") == current.get("primary_pnu") {
                current["place_id"].clone()
            } else {
                Value::Null
            };
            document.insert("place_id".to_owned(), place);
            document.insert("transaction_method".to_owned(), json!(method_of(brokerage)));
            (document, None)
        }
        Change::Status(reason) => match current.clone() {
            Value::Object(document) => (document, reason),
            _ => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        },
    };
    let now = json!(chrono::Utc::now());
    document.insert("listing_id".to_owned(), json!(listing_id));
    document.insert("version".to_owned(), json!(version + 1));
    document.insert("status".to_owned(), json!(transition.to));
    document.insert("updated_at".to_owned(), now.clone());
    let published_at = if transition.to == "published" {
        now
    } else {
        current["published_at"].clone()
    };
    document.insert("published_at".to_owned(), published_at);
    written(
        state,
        writes,
        Write {
            action,
            actor: Actor::Member(&caller.subject),
            document: Value::Object(document),
            owner,
            brokerage,
            business,
            before: Some(json!({ "version": version, "status": from })),
            reason: reason.as_deref(),
            recorded: None,
        },
        StatusCode::OK,
    )
    .await
}

/// A write's body: the listing's schema without the fields the service sets.
#[must_use]
pub fn fields_schema(listing: &serde_json::Map<String, Value>) -> Value {
    let mut fields = listing.clone();
    if let Some(Value::Object(properties)) = fields.get_mut("properties") {
        for field in SERVER_FIELDS {
            properties.remove(field);
        }
    }
    if let Some(Value::Array(required)) = fields.get_mut("required") {
        required.retain(|name| {
            !name
                .as_str()
                .is_some_and(|name| SERVER_FIELDS.contains(&name))
        });
    }
    fields.insert(
        "description".to_owned(),
        json!("쓰기의 본문: 매물의 필드. listing_id·version·status·published_at·updated_at·place_id 는 서비스가 정하고, transaction_method 는 내는 쪽을 따른다(사무소면 brokerage, 사업자면 direct)."),
    );
    Value::Object(fields)
}

/// The write operations of `document`: create and edit, and one `{listing_id}:{action}` per other transition.
pub fn operations(document: &mut Value, lifecycle: &Lifecycle) {
    let version = json!({ "name": "If-Match", "in": "header", "required": true, "description": "바꾸는 판의 ETag (\"<판>\").", "schema": { "type": "string" } });
    let id = json!({ "name": "listing_id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } });
    let listing =
        json!({ "application/json": { "schema": { "$ref": "#/components/schemas/Listing" } } });
    let refused = |extra: Value| {
        let mut answers = json!({
            "401": { "description": "로그인 토큰이 없거나 맞지 않다." },
            "422": { "description": "본문이 계약에 맞지 않다." },
            "503": { "description": "토큰 발급자·회원 서비스·저장소가 답하지 않았다." }
        });
        if let (Value::Object(answers), Value::Object(extra)) = (&mut answers, extra) {
            answers.extend(extra);
        }
        answers
    };
    let paths = &mut document["paths"];
    paths["/v1/listings"]["post"] = json!({
        "operationId": "createListing",
        "summary": "새 매물: 첫 판은 초안, 부른 회원이 소유자. 사무소(brokerage_id) 하나나 사업자(business_id, 직거래) 하나가 낸다.",
        "security": [{ "member": [] }],
        "parameters": [
            { "name": "brokerage_id", "in": "query", "description": "매물을 내는 사무소. 부른 회원이 그 소속이어야 한다.", "schema": { "type": "string", "format": "uuid" } },
            { "name": "business_id", "in": "query", "description": "자기 매물을 직접 내는 사업자. 부른 회원이 국세청으로 확인된 그 대표여야 한다.", "schema": { "type": "string", "format": "uuid" } }
        ],
        "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/ListingFields" } } } },
        "responses": refused(json!({
            "201": { "description": "첫 판. ETag 가 그 판이다.", "content": listing },
            "403": { "description": "회원이 아니거나 그 사무소의 소속·그 사업자의 대표가 아니다." },
            "422": { "description": "본문이 계약에 맞지 않거나, 사무소와 사업자 중 하나만 이름 대지 않았다." }
        }))
    });
    let transition = |summary: &str, body: Value| {
        let mut operation = json!({
            "summary": summary,
            "security": [{ "member": [] }],
            "parameters": [id, version],
            "responses": refused(json!({
                "200": { "description": "새 판. ETag 가 그 판이다.", "content": listing },
                "403": { "description": "부른 이가 이 전이를 할 수 없다." },
                "404": { "description": "그런 매물이 없거나 부른 이의 매물이 아니다." },
                "409": { "description": "지금 상태에서는 이 전이가 없다." },
                "412": { "description": "If-Match 의 판이 가장 새 판이 아니다." },
                "428": { "description": "If-Match 가 없다." }
            }))
        });
        if !body.is_null() {
            operation["requestBody"] = body;
        }
        operation
    };
    let mut edit = transition(
        "매물을 고친 새 초안.",
        json!({ "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/ListingFields" } } } }),
    );
    edit["operationId"] = json!("editListing");
    paths["/v1/listings/{listing_id}"]["put"] = edit;
    let mut actions: Vec<&str> = lifecycle
        .transitions
        .iter()
        .filter(|t| t.from.is_some() && t.action != "edit" && t.routed())
        .map(|t| t.action.as_str())
        .collect();
    actions.dedup();
    for action in actions {
        let to = lifecycle
            .transitions
            .iter()
            .find(|t| t.action == action)
            .map_or("", |t| t.to.as_str());
        let reason = json!({ "required": action == "reject", "content": { "application/json": { "schema": {
            "type": "object", "properties": { "reason": { "type": "string", "description": "사유 (감사 기록에 남는다)." } },
            "required": if action == "reject" { json!(["reason"]) } else { json!([]) }
        } } } });
        let mut operation = transition(&format!("{action}: 상태 {to} 인 새 판."), reason);
        operation["operationId"] = json!(format!("{action}Listing"));
        paths[format!("/v1/listings/{{listing_id}}:{action}")]["post"] = operation;
    }
    member_reads(paths, &refused, &id);
    review_operations(paths);
    crate::report::operations(paths, &lifecycle.report);
}

/// The reads of a member's own listings, for `operations`.
fn member_reads(paths: &mut Value, refused: &impl Fn(Value) -> Value, id: &Value) {
    let reason = json!({ "type": ["string", "null"], "description": "가장 최근 반려 뒤 아직 다시 검토를 요청하지 않았으면(반려된 판이나 그것을 고친 초안) 검토자가 적은 사유, 아니면 null." });
    paths["/v1/listings/{listing_id}/newest"]["get"] = json!({
        "operationId": "newestListing",
        "summary": "매물 하나의 가장 새 판(상태와 상관없이)과 그 사진마다 짧은 수명의 서명된 GET: 소유자·사무소 소속·검토자만. 고치기는 listing.version 을 If-Match 에 \"<판>\" 으로 적는다.",
        "security": [{ "member": [] }],
        "parameters": [id],
        "responses": refused(json!({
            "200": { "description": "가장 새 판과 사진 주소.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["listing", "photos", "expires_at", "rejection_reason"], "additionalProperties": false,
                "properties": {
                    "listing": { "$ref": "#/components/schemas/Listing" },
                    "photos": { "type": "array", "description": "listing.photos 의 순서대로.", "items": {
                        "type": "object", "required": ["key", "url"], "additionalProperties": false,
                        "properties": { "key": { "type": "string" }, "url": { "type": "string", "format": "uri", "description": "서명된 GET." } }
                    } },
                    "expires_at": { "type": ["string", "null"], "format": "date-time", "description": "url 들이 끝나는 때. 사진이 없으면 null." },
                    "rejection_reason": reason
                }
            } } } },
            "404": { "description": "그런 매물이 없거나, 부른 이가 그 매물의 소유자·사무소 소속·검토자가 아니다." }
        }))
    });
    paths["/v1/listings/{listing_id}/photos"]["get"] = json!({
        "operationId": "shownListingPhotos",
        "summary": "게시된 매물 중 부른 이는 보지만 엣지가 내지 않는 것(visibility 가 public 이 아닌 것)의 사진마다 짧은 수명의 서명된 GET. public 매물의 사진은 엣지에 있다.",
        "security": [{ "member": [] }],
        "parameters": [id],
        "responses": refused(json!({
            "200": { "description": "사진 주소.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["photos", "expires_at"], "additionalProperties": false,
                "properties": {
                    "photos": { "type": "array", "description": "매물 photos 의 순서대로.", "items": {
                        "type": "object", "required": ["key", "url"], "additionalProperties": false,
                        "properties": { "key": { "type": "string" }, "url": { "type": "string", "format": "uri", "description": "서명된 GET." } }
                    } },
                    "expires_at": { "type": ["string", "null"], "format": "date-time", "description": "url 들이 끝나는 때. 사진이 없으면 null." }
                }
            } } } },
            "404": { "description": "그런 매물이 없거나, 게시되지 않았거나, 부른 이가 볼 수 없거나, public 이다." }
        }))
    });
    paths["/v1/listings/mine"]["get"] = json!({
        "operationId": "myListings",
        "summary": "부른 회원의 매물마다 가장 새 판(상태와 상관없이), 가장 최근에 쓴 것부터 쪽으로, 아직 다시 검토를 요청하지 않은 반려면 그 사유와 함께. scope=office 면 부른 회원이 소속된 사무소들과 대표인 사업자들의 매물.",
        "security": [{ "member": [] }],
        "parameters": [
            { "name": "scope", "in": "query", "description": "own(기본): 소유한 매물. office: 소속 사무소들과 대표인 사업자들이 낸 매물(그 소속·대표는 매물의 당사자).", "schema": { "type": "string", "enum": ["own", "office"] } },
            { "name": "limit", "in": "query", "description": "한 쪽의 매물 수, 1~200(기본 50).", "schema": { "type": "integer", "minimum": 1, "maximum": 200 } },
            { "name": "cursor", "in": "query", "description": "앞 쪽이 준 next_cursor.", "schema": { "type": "string" } }
        ],
        "responses": refused(json!({
            "200": { "description": "내 매물.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["listings", "next_cursor"], "additionalProperties": false,
                "properties": {
                    "listings": { "type": "array", "items": {
                        "type": "object", "required": ["listing", "rejection_reason"], "additionalProperties": false,
                        "properties": {
                            "listing": { "$ref": "#/components/schemas/Listing" },
                            "rejection_reason": reason
                        }
                    } },
                    "next_cursor": { "type": ["string", "null"], "description": "다음 쪽의 cursor. 마지막 쪽이면 null." }
                }
            } } } },
            "400": { "description": "scope·limit·cursor 가 맞지 않다." },
            "403": { "description": "회원 토큰이 아니다(검토자의 직원 토큰)." }
        }))
    });
}

/// The reviewer's reads, for `operations`.
fn review_operations(paths: &mut Value) {
    let id = json!({ "name": "listing_id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } });
    let listing =
        json!({ "application/json": { "schema": { "$ref": "#/components/schemas/Listing" } } });
    let review = |extra: Value| {
        let mut answers = json!({
            "401": { "description": "로그인 토큰이 없거나 맞지 않다." },
            "403": { "description": "검토자(역할 claim 의 Operator·Admin)가 아니다." },
            "503": { "description": "토큰 발급자·저장소가 답하지 않았다." }
        });
        if let (Value::Object(answers), Value::Object(extra)) = (&mut answers, extra) {
            answers.extend(extra);
        }
        answers
    };
    paths["/v1/review/listings"]["get"] = json!({
        "operationId": "reviewListings",
        "summary": "검토를 기다리는 매물: 매물마다 가장 새 판(검토 중), 오래 기다린 것부터. 게시·반려는 문서의 version 을 If-Match 에 \"<판>\" 으로 적는다.",
        "security": [{ "member": [] }],
        "parameters": [
            { "name": "limit", "in": "query", "description": "한 쪽의 매물 수 (1~200, 기본 50).", "schema": { "type": "integer", "minimum": 1, "maximum": 200 } },
            { "name": "cursor", "in": "query", "description": "앞 쪽이 준 next_cursor.", "schema": { "type": "string" } }
        ],
        "responses": review(json!({
            "200": { "description": "한 쪽.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["listings", "next_cursor"], "additionalProperties": false,
                "properties": {
                    "listings": { "type": "array", "items": { "$ref": "#/components/schemas/Listing" } },
                    "next_cursor": { "type": ["string", "null"], "description": "다음 쪽의 cursor. 마지막 쪽이면 null." }
                }
            } } } },
            "400": { "description": "limit 이나 cursor 가 맞지 않다." }
        }))
    });
    paths["/v1/review/listings/{listing_id}"]["get"] = json!({
        "operationId": "reviewListing",
        "summary": "매물 하나의 가장 새 판, 상태와 상관없이.",
        "security": [{ "member": [] }],
        "parameters": [id],
        "responses": review(json!({
            "200": { "description": "가장 새 판.", "content": listing },
            "404": { "description": "그런 매물이 없다." }
        }))
    });
}

#[cfg(test)]
mod tests {
    use axum::http::{header, HeaderMap, HeaderValue};

    use super::{if_match, IfMatch, Lifecycle, Party};

    #[test]
    fn the_contract_declares_every_transition_of_the_adr() -> anyhow::Result<()> {
        let lifecycle = Lifecycle::from_contract(&crate::schema()?)?;
        let create = lifecycle
            .find("create", None, "brokerage")
            .ok_or_else(|| anyhow::anyhow!("no create"))?;
        assert_eq!(
            (create.to.as_str(), create.by.as_slice()),
            ("draft", [Party::Owner].as_slice())
        );
        let publish = lifecycle
            .find("publish", Some("in_review"), "direct")
            .ok_or_else(|| anyhow::anyhow!("no publish"))?;
        assert_eq!(publish.by, [Party::Reviewer]);
        // An office's broker publishes at once; a direct listing goes to review first.
        let at_once = lifecycle
            .find("publish", Some("draft"), "brokerage")
            .ok_or_else(|| anyhow::anyhow!("no publish of an office's draft"))?;
        assert_eq!(at_once.by, [Party::Owner, Party::Broker]);
        assert!(lifecycle.find("publish", Some("draft"), "direct").is_none());
        assert!(lifecycle
            .find("submit", Some("draft"), "brokerage")
            .is_none());
        assert!(lifecycle.find("submit", Some("draft"), "direct").is_some());
        for (action, from, to) in [
            ("pause", "published", "paused"),
            ("resume", "paused", "published"),
        ] {
            let made = lifecycle
                .find(action, Some(from), "direct")
                .ok_or_else(|| anyhow::anyhow!("no {action}"))?;
            assert_eq!(
                (made.to.as_str(), made.by.as_slice()),
                (to, [Party::System].as_slice())
            );
        }
        assert!(lifecycle
            .find("hand_over", Some("published"), "direct")
            .is_none());
        assert!(lifecycle.acts("close") && !lifecycle.acts("create") && !lifecycle.acts("erase"));
        for from in ["draft", "in_review", "rejected", "published", "paused"] {
            let erase = lifecycle
                .find("erase", Some(from), "brokerage")
                .ok_or_else(|| anyhow::anyhow!("no erase from {from}"))?;
            assert_eq!(
                (erase.to.as_str(), erase.by.as_slice()),
                ("closed", [Party::System].as_slice())
            );
        }
        assert!(lifecycle
            .find("erase", Some("closed"), "brokerage")
            .is_none());
        for from in [
            "draft",
            "in_review",
            "rejected",
            "published",
            "paused",
            "closed",
        ] {
            let hand_over = lifecycle
                .find("hand_over", Some(from), "brokerage")
                .ok_or_else(|| anyhow::anyhow!("no hand_over from {from}"))?;
            assert_eq!(
                (hand_over.to.as_str(), hand_over.by.as_slice()),
                (from, [Party::System].as_slice())
            );
        }
        assert!(lifecycle.reviewers.contains("Operator"));
        Ok(())
    }

    #[test]
    fn if_match_names_a_version_by_its_strong_tag_alone() {
        let mut headers = HeaderMap::new();
        assert_eq!(if_match(&headers), IfMatch::Absent);
        for (value, named) in [
            ("\"3\"", IfMatch::Version(3)),
            ("W/\"3\"", IfMatch::Other),
            ("3", IfMatch::Other),
            ("*", IfMatch::Other),
        ] {
            headers.insert(header::IF_MATCH, HeaderValue::from_static(value));
            assert_eq!(if_match(&headers), named, "{value}");
        }
    }
}
