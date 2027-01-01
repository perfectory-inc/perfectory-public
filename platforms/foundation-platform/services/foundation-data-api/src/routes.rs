//! The routes that answer from the serving files, and what each of their answers says of itself.

use std::future::{ready, Future};

use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts, HeaderName, HeaderValue},
    middleware::from_fn,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use serde::Serialize;

use crate::{
    answers::answer,
    complexes::route::{complex, complexes},
    edition,
    factory_points::factory_points,
    industries::{industries, industry_regions},
    limits::within_limits,
    maps,
    nearby::nearby,
    parcel::route::{parcel, unit_prices, units},
    refusal::Refusal,
    regions::{region_lookup, regions},
    serving::{Reading, Serving},
};

#[cfg(test)]
mod tests;

/// Where the sources of an answer and their dates are told.
const DESCRIBED_BY: HeaderValue = HeaderValue::from_static(r#"</v1/edition>; rel="describedby""#);

/// Its reader may keep an answer and asks with its tag before each use. A cache on the way keeps none: told that the
/// body is the same, it would give the headers it has, another edition's name among them.
pub const KEPT: HeaderValue = HeaderValue::from_static("private, no-cache");

/// The headers that tell of editions.
#[derive(Clone, Debug)]
pub struct Named {
    /// Where an answer says which edition it was read from: whoever keeps what it read must know when to read again.
    pub served: HeaderName,
    /// Where a run says which edition it asks for, by its state, before that one is in service.
    pub coming: HeaderName,
}

/// The routes, read from `serving`.
pub fn router(serving: Serving, named: Named) -> Router {
    let routes = Router::new()
        .route("/v1/parcels/{asked}", get(parcel))
        .route("/v1/parcels/{asked}/units", get(units))
        .route("/v1/parcels/{asked}/unit-prices", get(unit_prices))
        .route("/v1/parcels/{asked}/nearby", get(nearby))
        .route("/v1/complexes", get(complexes))
        .route("/v1/complexes/{complex_id}", get(complex))
        .route("/v1/regions", get(regions))
        .route("/v1/regions:lookup", get(region_lookup))
        .route("/v1/industries", get(industries))
        .route("/v1/industries/regions", get(industry_regions))
        .route("/v1/factories/points", get(factory_points))
        .route("/v1/answers/{dataset}/{name}", get(answer))
        .route("/v1/edition", get(edition::edition))
        .route("/v1/maps", get(maps::maps))
        .route("/v1/maps/{map}/{list}/{z}/{x}/{y}", get(maps::tile))
        .with_state(serving);
    within_limits(routes)
        .layer(Extension(named))
        // The tag is the body's own: what nothing changed for keeps it in the next edition.
        .layer(from_fn(foundation_http_validators::validate))
}

/// What a request reads: the edition in service, or the one a run names.
impl FromRequestParts<Serving> for Reading {
    type Rejection = Refusal;

    fn from_request_parts(
        parts: &mut Parts,
        serving: &Serving,
    ) -> impl Future<Output = Result<Self, Refusal>> + Send {
        let named = parts.extensions.get::<Named>();
        let state = named.and_then(|named| parts.headers.get(&named.coming));
        let reading = state.map_or_else(
            || serving.reading(),
            |state| serving.reading_in(state.to_str().unwrap_or_default()),
        );
        ready(reading.ok_or_else(Refusal::opening))
    }
}

/// `answer`, with the edition it was read from and where its sources are told.
pub fn told(reading: &Reading, named: Named, answer: impl Serialize) -> Response {
    let headers = [
        (named.served, reading.open().named.clone()),
        (header::LINK, DESCRIBED_BY),
        (header::CACHE_CONTROL, KEPT),
    ];
    (headers, Json(answer)).into_response()
}
