//! The service's routes, each behind its door, and their document.

use std::{sync::Arc, time::Duration};

use anyhow::Context as _;
use axum::{
    extract::{FromRef, Request},
    http::{
        header::{AUTHORIZATION, CACHE_CONTROL},
        HeaderValue,
    },
    middleware::{from_fn, Next},
    response::Response,
    Router,
};
use serde_json::Value;
use service_shell::{routes, Api, Behind, GuestOrMember, Identities, Limits, Member, Staff};

use crate::{
    charge, co_brokerage, entrust,
    fields::{schema, Contract},
    list,
    listing::{view, write},
    openapi, photo, report, review, staff_waiting, validity, AppState,
};

/// For a hand-over of all the listings one member has, and an answer for all an office has.
const MANY_WRITES: Duration = Duration::from_secs(30);

/// For work that waits on others: the tax office, the member service, the photo store.
const ASKS_OTHERS: Duration = Duration::from_secs(30);

impl<D> FromRef<Behind<D, Self>> for AppState {
    fn from_ref(behind: &Behind<D, Self>) -> Self {
        behind.state.clone()
    }
}

/// Every route of the service.
fn api(contract: &Contract) -> Api<AppState> {
    let reviewer = Staff::any_of(contract.reviewers.iter().cloned());
    let agent = Staff::any_of(contract.deal_agents.iter().cloned());
    Api::new()
        // Anyone, and a member what is theirs.
        .route(GuestOrMember, routes!(list::list))
        .route(GuestOrMember, routes!(list::count::count))
        .route(GuestOrMember, routes!(list::count::by_complex))
        .route(GuestOrMember, routes!(list::tile::tile))
        .route(GuestOrMember, routes!(view::one))
        // A member who may act.
        .route_within(ASKS_OTHERS, Member, routes!(write::create))
        .route_within(ASKS_OTHERS, Member, routes!(write::edit))
        .route_within(ASKS_OTHERS, Member, routes!(write::submit))
        .route_within(ASKS_OTHERS, Member, routes!(write::publish))
        .route(Member, routes!(write::restriction))
        .route(Member, routes!(write::withdraw))
        .route(Member, routes!(write::discard))
        .route(Member, routes!(write::close))
        .route(Member, routes!(report::file::file))
        .route(Member, routes!(photo::upload))
        .route_within(ASKS_OTHERS, Member, routes!(photo::confirm))
        .route(Member, routes!(charge::in_charge))
        .route_within(MANY_WRITES, Member, routes!(charge::hand_over))
        .route(Member, routes!(co_brokerage::agree))
        .route(Member, routes!(co_brokerage::propose))
        .route(Member, routes!(validity::still))
        .route_within(MANY_WRITES, Member, routes!(validity::all_still))
        // Staff.
        .route(Staff::any(), routes!(staff_waiting::count))
        .route(reviewer.clone(), routes!(review::waiting_listings))
        .route(reviewer.clone(), routes!(review::waiting_reports))
        .route_within(ASKS_OTHERS, reviewer, routes!(review::case, review::decide))
        // The platform brokerage's agents.
        .route(agent.clone(), routes!(entrust::entrust))
        .route(agent, routes!(entrust::release))
}

/// The service, its callers known by `identities`.
///
/// # Errors
/// `identities` lack what a door asks.
pub fn router(state: &AppState, identities: Identities) -> anyhow::Result<Router> {
    let contract = Arc::clone(&state.contract);
    Ok(api(&contract)
        .router(state, identities, Limits::default())?
        .layer(from_fn(cached)))
}

/// What the edge may keep: an answer to no one in particular, which it asks for again with its tag. One to a caller who
/// said who they are is theirs alone.
async fn cached(request: Request, next: Next) -> Response {
    if !request.headers().contains_key(AUTHORIZATION) {
        return foundation_http_validators::validate(request, next).await;
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response
}

/// The listing API's `OpenAPI` 3.1 document (`generated/openapi/listing.v1.json`).
///
/// # Errors
/// The contract is not one, or defines no resource a route names.
pub fn openapi_document() -> anyhow::Result<Value> {
    let document = serde_json::to_value(api(&Contract::load()?).openapi())
        .context("the routes' document is not JSON")?;
    openapi::document(document, &schema()?)
}
