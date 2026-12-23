//! The routes our own services ask inside the VPC (contract `member_api.internal`), beside the public ones.
//!
//! The listing service asks who holds a place where, a business's standing and whether staff opened a listing's title
//! deed, before it writes a listing. They ask no token: the listener they are on takes the contract's callers alone
//! (infra/aws `member-internal.tf`), so they are in no public document.

use axum::{
    extract::{Path, State},
    response::Response,
    routing::get,
    Router,
};
use uuid::Uuid;

use crate::{business, found, standing, title_deed, AppState};

/// Every route a caller inside asks: the public ones (a member's own, with their token) and the internal.
pub fn router(state: AppState) -> Router {
    crate::routes().merge(routes()).with_state(state)
}

fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/brokerages/{brokerage_id}/members/{member_id}",
            get(membership),
        )
        .route(
            "/v1/businesses/{business_id}/members/{member_id}",
            get(business::membership),
        )
        .route(
            "/v1/businesses/{business_id}/standing",
            get(standing::business_standing),
        )
        .route(
            "/v1/listings/{listing_id}/ownership/opened",
            get(title_deed::opened),
        )
}

/// `GET /v1/brokerages/{brokerage_id}/members/{member_id}`: `200` when the member holds a place in the office now, with
/// whether the office is suspended and its representative; `404` when not.
async fn membership(
    State(state): State<AppState>,
    Path((brokerage_id, member_id)): Path<(Uuid, Uuid)>,
) -> Response {
    found(
        state
            .queries
            .membership(&state.pool, brokerage_id, member_id)
            .await,
        "membership",
    )
}

#[cfg(test)]
mod tests {
    /// Axum refuses to merge two routers that answer one route.
    #[test]
    fn no_internal_route_is_a_public_one() {
        let _ = crate::routes().merge(super::routes());
    }
}
