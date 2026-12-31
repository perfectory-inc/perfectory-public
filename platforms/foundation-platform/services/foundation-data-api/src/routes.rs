//! The routes that answer from the serving files, and what each of their answers says of itself.

use axum::{
    http::{header, HeaderName, HeaderValue},
    middleware::from_fn,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use serde::Serialize;

use crate::{
    complexes::route::{complex, complexes},
    edition,
    limits::within_limits,
    maps,
    parcel::route::{parcel, unit_prices, units},
    serving::{Reading, Serving},
};

#[cfg(test)]
mod tests;

/// Where the sources of an answer and their dates are told.
const DESCRIBED_BY: HeaderValue = HeaderValue::from_static(r#"</v1/edition>; rel="describedby""#);

/// Its reader may keep an answer and asks with its tag before each use. A cache on the way keeps none: told that the
/// body is the same, it would give the headers it has, another edition's name among them.
const KEPT: HeaderValue = HeaderValue::from_static("private, no-cache");

/// The header an answer names its edition in.
#[derive(Clone, Debug)]
pub struct Named(HeaderName);

/// The routes, read from `serving`. Each answer says in the header `named` which edition it was read from: whoever keeps
/// what it read must know when to read again.
pub fn router(serving: Serving, named: HeaderName) -> Router {
    let routes = Router::new()
        .route("/v1/parcels/{asked}", get(parcel))
        .route("/v1/parcels/{asked}/units", get(units))
        .route("/v1/parcels/{asked}/unit-prices", get(unit_prices))
        .route("/v1/complexes", get(complexes))
        .route("/v1/complexes/{complex_id}", get(complex))
        .route("/v1/edition", get(edition::edition))
        .route("/v1/maps", get(maps::maps))
        .route("/v1/maps/{map}/{list}/{z}/{x}/{y}", get(maps::tile))
        .with_state(serving);
    within_limits(routes)
        .layer(Extension(Named(named)))
        // The tag is the body's own: what nothing changed for keeps it in the next edition.
        .layer(from_fn(foundation_http_validators::validate))
}

/// `answer`, with the edition it was read from and where its sources are told.
pub fn told(reading: &Reading, Named(name): Named, answer: impl Serialize) -> Response {
    let headers = [
        (name, reading.open().named.clone()),
        (header::LINK, DESCRIBED_BY),
        (header::CACHE_CONTROL, KEPT),
    ];
    (headers, Json(answer)).into_response()
}
