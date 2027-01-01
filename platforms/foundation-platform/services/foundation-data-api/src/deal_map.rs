//! What a map draws of the deals: `GET /v1/deals/regions` from afar, every 시군구 or 읍면동 with its last year's count
//! and price, and `GET /v1/deals/cells/14/{x}/{y}` near, the deals on their own parcels, a square of the map at a time.
//! The lane that reads the deals finishes both.
//!
//! A deal whose parcel is not known counts in its region and is on no parcel: `placed_deal_count` tells how many are.
//! The addresses are few and name no filter: the screen filters.

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query,
    },
    http::StatusCode,
    response::{Redirect, Response},
};
use foundation_contracts::deals::{
    regions_key, DealCell, DealKind, DealRegionLevel, DealRegionsResponse,
};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::{
    answers::lies_at,
    refusal::Refusal,
    routes::told,
    serving::{Reading, DEAL_CELL, DEAL_REGIONS},
};

/// The query of the regions.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DealRegionsParams {
    /// What was sold.
    pub kind: DealKind,
    /// How far from the ground.
    pub level: DealRegionLevel,
}

/// What each 시군구 or 읍면동 of the country sold for in the last year held.
///
/// # Errors
/// Not a kind and a level (400), or the edition has no such answer yet (503).
#[utoipa::path(
    get,
    path = "/v1/deals/regions",
    security(()),
    params(DealRegionsParams),
    responses(
        (status = 200, description = "Every region with a deal of the kind; the same answer to everyone until the deals change", body = DealRegionsResponse),
        (status = 307, description = "Where that answer lies"),
        (status = 400, description = "Not a kind and a level"),
        (status = 503, description = "The answer is not there yet")
    )
)]
pub async fn deal_regions(
    reading: Reading,
    params: Result<Query<DealRegionsParams>, QueryRejection>,
) -> Result<Redirect, Refusal> {
    let Query(DealRegionsParams { kind, level }) =
        params.map_err(|refused| Refusal(StatusCode::BAD_REQUEST, refused.body_text()))?;
    lies_at(&reading, DEAL_REGIONS, &regions_key(kind, level))
}

/// The deals on the parcels of one square of the map: `x` and `y` are a web map tile's at zoom 14, about 2 km a side.
///
/// # Errors
/// Not a tile's numbers (400), or the deals' files are missing or did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/deals/cells/14/{x}/{y}",
    security(()),
    params(
        ("x" = u16, Path, description = "The tile's column, from the west"),
        ("y" = u16, Path, description = "The tile's row, from the north")
    ),
    responses(
        (status = 200, description = "The deals of the square; empty lists when it has none", body = DealCell),
        (status = 400, description = "Not a tile's numbers"),
        (status = 503, description = "The deals' files are missing or did not answer")
    )
)]
pub async fn deal_cell(
    reading: Reading,
    square: Result<Path<(u16, u16)>, PathRejection>,
) -> Result<Response, Refusal> {
    let Path((x, y)) =
        square.map_err(|refused| Refusal(StatusCode::BAD_REQUEST, refused.body_text()))?;
    let answer = reading
        .json(DEAL_CELL, &format!("{x:05}{y:05}"), "answer")
        .await
        .map_err(|error| Refusal::unread(&error))?;
    Ok(answer.map_or_else(|| told(DealCell::default()), told))
}
