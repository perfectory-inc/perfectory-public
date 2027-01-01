//! `GET /v1/complexes` and `/v1/complexes/{complex_id}`: the industrial complexes, read from the serving files.

use axum::response::Response;
use foundation_contracts::complexes::{Complex, ComplexLine};
use serde::Serialize;
use serde_json::value::RawValue;
use service_shell::{Path, Problem};
use utoipa::ToSchema;

use crate::{
    refusal::Reason,
    routes::told,
    serving::{Reading, COMPLEX},
};

/// Every industrial complex.
#[derive(Debug, Serialize, ToSchema)]
pub struct ComplexList<'a> {
    /// A line each, by its id.
    #[schema(value_type = Vec<ComplexLine>)]
    complexes: &'a RawValue,
}

/// Every industrial complex of the country, a line each.
///
/// # Errors
/// No edition was read yet (503).
#[utoipa::path(
    get,
    path = "/v1/complexes",
    responses(
        (status = 200, description = "Every industrial complex", body = ComplexList<'static>),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn complexes(reading: Reading) -> Response {
    let complexes = &reading.open().complex_lines.0;
    told(ComplexList { complexes })
}

/// One industrial complex, with all that is known of it.
///
/// # Errors
/// None has the id (404), or the files cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/complexes/{complex_id}",
    params(("complex_id" = String, Path, description = "The complex's id, as the list and a parcel's answer have it")),
    responses(
        (status = 200, description = "The industrial complex", body = Complex),
        (status = 404, description = "No industrial complex has the id"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn complex(
    reading: Reading,
    Path(complex_id): Path<String>,
) -> Result<Response, Problem> {
    let document = reading
        .json(COMPLEX, &complex_id, "document")
        .await
        .map_err(Problem::unavailable)?;
    document
        .map(told)
        .ok_or_else(|| Reason::NoSuchComplex.into())
}
