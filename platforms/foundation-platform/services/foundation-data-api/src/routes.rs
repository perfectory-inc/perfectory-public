//! The routes that answer from the serving files, and what each of their answers says of itself.

use std::{
    future::{ready, Future},
    sync::{Arc, OnceLock},
    time::Duration,
};

use anyhow::anyhow;
use axum::{
    extract::{FromRef, FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderName, HeaderValue},
    middleware::{from_fn, from_fn_with_state, Next},
    response::{IntoResponse, Response},
    Json, Router,
};
use serde::Serialize;
use service_shell::{routes, Api, Behind, Identities, Limits, Problem, Public};
use utoipa::openapi::{Info, OpenApi};

use crate::{
    answers, building_sites, complexes, deal_map,
    deals::{self, DealZones},
    edition, factory_points, industries, nearby,
    parcel::{by_place, route as parcel},
    queryables,
    refusal::Reason,
    regions, search,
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

/// What the handlers answer from.
#[derive(Clone)]
pub struct App {
    /// The editions of the serving files.
    pub serving: Serving,
    /// The headers that tell of them.
    pub named: Named,
    /// The search engine of the task.
    pub engine: search::Engine,
    /// What the land of a building is worked out from.
    pub sites: building_sites::Sites,
    /// The words of the zonings.
    pub zones: Arc<DealZones>,
}

impl<D> FromRef<Behind<D, Self>> for App {
    fn from_ref(behind: &Behind<D, Self>) -> Self {
        behind.state.clone()
    }
}

/// The longest a request takes, its wait for a turn included; what it reads then is let go.
const REQUEST_LIMIT: Duration = Duration::from_secs(3);

/// Every route of the service.
fn api() -> Api<App> {
    let anyone = Public {
        because: "공개 자료라 누구나 읽는다",
    };
    Api::new()
        .route(anyone, routes!(search::search))
        .route(anyone, routes!(parcel::parcel))
        .route(anyone, routes!(parcel::units))
        .route(anyone, routes!(parcel::unit_prices))
        .route(anyone, routes!(nearby::nearby))
        .route(anyone, routes!(by_place::place))
        .route(anyone, routes!(by_place::place_nearby))
        .route(anyone, routes!(by_place::lookup))
        .route(anyone, routes!(building_sites::building_sites))
        .route(anyone, routes!(complexes::route::complexes))
        .route(anyone, routes!(complexes::route::complex))
        .route(anyone, routes!(regions::regions))
        .route(anyone, routes!(regions::region_lookup))
        .route(anyone, routes!(industries::industries))
        .route(anyone, routes!(industries::industry_regions))
        .route(anyone, routes!(factory_points::factory_points))
        .route(anyone, routes!(deals::deals))
        .route(anyone, routes!(deal_map::deal_regions))
        .route(anyone, routes!(deal_map::deal_cell))
        .route(anyone, routes!(answers::answer))
        .route(anyone, routes!(edition::edition))
        .route(anyone, routes!(queryables::queryables))
}

/// The service over `app`.
///
/// # Errors
/// The shell refuses a route.
pub fn router(app: &App) -> anyhow::Result<Router> {
    let limits = Limits {
        answer_within: REQUEST_LIMIT,
        ..Limits::default()
    };
    let served = app.named.served.clone();
    Ok(api()
        .router(app, Identities::default(), limits)?
        .layer(from_fn_with_state(served, name_edition))
        // The tag is the body's own: what nothing changed for keeps it in the next edition.
        .layer(from_fn(foundation_http_validators::validate)))
}

/// The data API's `OpenAPI` 3.1 document (`generated/openapi/data.v1.json`).
#[must_use]
pub fn openapi_document() -> OpenApi {
    let mut document = api().openapi();
    document.info = Info::new("Perfectory data API", "1");
    document
}

/// The name of the edition a request was answered from, left by the [`Reading`] its handler took.
#[derive(Clone, Default)]
struct ReadFrom(Arc<OnceLock<HeaderValue>>);

/// Gives an answer read from an edition that edition's name. One that found nothing says it too: whoever writes that
/// down asks again in the next.
async fn name_edition(
    State(served): State<HeaderName>,
    mut request: Request,
    next: Next,
) -> Response {
    let read = ReadFrom::default();
    request.extensions_mut().insert(read.clone());
    let mut answer = next.run(request).await;
    if let Some(edition) = read.0.get() {
        answer.headers_mut().insert(served, edition.clone());
    }
    answer
}

/// The one edition a request reads from its start to its end: that in service, or the one a run names.
impl<S: Sync> FromRequestParts<S> for Reading
where
    App: FromRef<S>,
{
    type Rejection = Problem;

    fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> impl Future<Output = Result<Self, Problem>> + Send {
        let App { serving, named, .. } = App::from_ref(state);
        let reading = parts.headers.get(&named.coming).map_or_else(
            || {
                let reading = serving.reading();
                reading.ok_or_else(|| Problem::unavailable(anyhow!("no edition was read yet")))
            },
            |state| {
                let reading = serving.reading_in(state.to_str().unwrap_or_default());
                reading.ok_or_else(|| Reason::NotOpenYet.into())
            },
        );
        if let (Ok(reading), Some(read)) = (&reading, parts.extensions.get::<ReadFrom>()) {
            // A handler takes one: a second would be of the same request.
            let _ = read.0.set(reading.open().named.clone());
        }
        ready(reading)
    }
}

/// `answer`, with where its sources are told.
pub fn told(answer: impl Serialize) -> Response {
    let headers = [(header::LINK, DESCRIBED_BY), (header::CACHE_CONTROL, KEPT)];
    (headers, Json(answer)).into_response()
}
