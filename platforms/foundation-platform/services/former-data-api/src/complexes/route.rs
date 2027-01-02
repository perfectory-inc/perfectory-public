//! `GET /v1/complexes` and `/v1/complexes/{complex_id}`: the industrial complexes, read from the serving files.

use axum::{extract::Path, http::StatusCode, response::Response, Extension};
use foundation_contracts::complexes::{Complex, ComplexLine};
use serde::Serialize;
use serde_json::value::RawValue;
use utoipa::ToSchema;

use crate::{
    refusal::Refusal,
    routes::{told, Named},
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
    security(()),
    responses(
        (status = 200, description = "Every industrial complex", body = ComplexList<'static>),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn complexes(reading: Reading, Extension(named): Extension<Named>) -> Response {
    let complexes = &reading.open().listed_complexes;
    told(&reading, named, ComplexList { complexes })
}

/// One industrial complex, with all that is known of it.
///
/// # Errors
/// None has the id (404), or the files cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/complexes/{complex_id}",
    security(()),
    params(("complex_id" = String, Path, description = "The complex's id, as the list and a parcel's answer have it")),
    responses(
        (status = 200, description = "The industrial complex", body = Complex),
        (status = 404, description = "No industrial complex has the id"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn complex(
    reading: Reading,
    Extension(named): Extension<Named>,
    Path(complex_id): Path<String>,
) -> Result<Response, Refusal> {
    let document = reading
        .json(COMPLEX, &complex_id, "document")
        .await
        .map_err(|error| Refusal::unread(&error))?;
    document.map_or_else(
        || {
            Err(Refusal(
                StatusCode::NOT_FOUND,
                "no such industrial complex".to_owned(),
            ))
        },
        |document| Ok(told(&reading, named, document)),
    )
}
