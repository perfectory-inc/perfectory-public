//! `GET /v1/factories/points`: every registered factory as a point of its parcel with the industry it reports, one
//! answer the map's industry layer filters by itself. Its lane finishes it (`sync-factory-points`).

use axum::response::Redirect;

use crate::{
    answers::lies_at,
    refusal::Refusal,
    serving::{Reading, FACTORY_POINTS},
};

/// Every registered factory on the map, with the industry its company reports to the employment and accident insurance.
///
/// # Errors
/// The factory points are not there yet (503).
#[utoipa::path(
    get,
    path = "/v1/factories/points",
    security(()),
    responses(
        (status = 200, description = "Every registered factory that stands at a point, column by column; the same answer to everyone until the factories change", body = foundation_contracts::factories::FactoryPoints),
        (status = 307, description = "Where that answer lies"),
        (status = 503, description = "The factory points are not there yet")
    )
)]
pub async fn factory_points(reading: Reading) -> Result<Redirect, Refusal> {
    lies_at(&reading, FACTORY_POINTS, "all")
}
