//! The routes that answer from the serving files, and what each of their answers says of itself.

use std::future::{ready, Future};

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderName, HeaderValue},
    middleware::{from_fn, from_fn_with_state, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Serialize;

use crate::{
    answers::answer,
    complexes::route::{complex, complexes},
    deal_map::{deal_cell, deal_regions},
    edition,
    factory_points::factory_points,
    industries::{industries, industry_regions},
    limits::within_limits,
    maps,
    nearby::nearby,
    parcel::{
        by_place::{lookup, place, place_nearby},
        route::{parcel, unit_prices, units},
    },
    queryables::queryables,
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

/// The routes, read from `serving`, and those `beside` them that ask something else too.
pub fn router(serving: Serving, beside: Router, named: Named) -> Router {
    let of_one_edition = Router::new()
        .route("/v1/parcels/{asked}", get(parcel))
        .route("/v1/parcels/{asked}/units", get(units))
        .route("/v1/parcels/{asked}/unit-prices", get(unit_prices))
        .route("/v1/parcels/{asked}/nearby", get(nearby))
        .route("/v1/places/{place_id}", get(place))
        .route("/v1/places/{place_id}/nearby", get(place_nearby))
        .route("/v1/places:lookup", get(lookup))
        .route("/v1/complexes", get(complexes))
        .route("/v1/complexes/{complex_id}", get(complex))
        .route("/v1/regions", get(regions))
        .route("/v1/regions:lookup", get(region_lookup))
        .route("/v1/industries/regions", get(industry_regions))
        .route("/v1/factories/points", get(factory_points))
        .route("/v1/deals/regions", get(deal_regions))
        .route("/v1/deals/cells/14/{x}/{y}", get(deal_cell))
        .route("/v1/edition", get(edition::edition))
        .route("/v1/maps", get(maps::maps).with_state(serving.clone()))
        // Ready once an edition is open, which is what most answers are of.
        .route("/healthz", get(|| async { "ok" }))
        .merge(beside)
        .layer(from_fn_with_state((serving.clone(), named), read_one));
    let routes = Router::new()
        .route("/v1/answers/{dataset}/{name}", get(answer))
        .route("/v1/maps/{map}/{list}/{z}/{x}/{y}", get(maps::tile))
        .with_state(serving)
        .route("/v1/industries", get(industries))
        .route("/v1/queryables", get(queryables))
        .merge(of_one_edition);
    within_limits(routes)
        // The tag is the body's own: what nothing changed for keeps it in the next edition.
        .layer(from_fn(foundation_http_validators::validate))
}

/// Gives a request the one edition it reads, in service or the one a run names, and its answer that edition's name. One
/// that found nothing says it too: whoever writes that down asks again in the next.
async fn read_one(
    State((serving, named)): State<(Serving, Named)>,
    mut request: Request,
    next: Next,
) -> Response {
    let state = request.headers().get(&named.coming);
    let reading = state.map_or_else(
        || serving.reading(),
        |state| serving.reading_in(state.to_str().unwrap_or_default()),
    );
    let Some(reading) = reading else {
        return Refusal::opening().into_response();
    };
    let edition = reading.open().named.clone();
    request.extensions_mut().insert(reading);
    let mut answer = next.run(request).await;
    answer.headers_mut().insert(named.served, edition);
    answer
}

impl<S: Sync> FromRequestParts<S> for Reading {
    type Rejection = Refusal;

    fn from_request_parts(
        parts: &mut Parts,
        _: &S,
    ) -> impl Future<Output = Result<Self, Refusal>> + Send {
        let reading = parts.extensions.get::<Self>().cloned();
        ready(reading.ok_or_else(Refusal::opening))
    }
}

/// `answer`, with where its sources are told.
pub fn told(answer: impl Serialize) -> Response {
    let headers = [(header::LINK, DESCRIBED_BY), (header::CACHE_CONTROL, KEPT)];
    (headers, Json(answer)).into_response()
}
