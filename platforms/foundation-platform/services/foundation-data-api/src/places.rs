//! `GET /v1/places/{place_id}` and `GET /v1/places:lookup?pnu=`: a place's identity and code history
//! from the registry copy, and the PNU as the way in (root ADR-0655 decisions 1 and 2).
//!
//! The copy (`config/search-index.contract.json`'s `places`) holds the registry's current row of every
//! place of the task's 시도, made by the registry contract's current-rows rule, and every version the
//! registry appended: the service reads both and decides nothing about which row is current.

use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foundation_shared_kernel::pnu::is_pnu;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{search::Refusal, AppState};

/// The longest place id taken, in bytes.
const MAX_PLACE_ID: usize = 128;

/// A place: what it is now and every version the registry appended.
#[derive(Debug, Serialize, ToSchema)]
pub struct Place {
    /// The place's id.
    pub place_id: String,
    /// What kind of place it is (`parcel`, `building`, …).
    pub unit: String,
    /// The 시도 the registry keeps it under.
    pub scope: String,
    /// `current`, `historic` or `redirected`.
    pub status: String,
    /// Its code now (a parcel's PNU), when it has one.
    pub current_code: Option<String>,
    /// The place it became, when redirected.
    pub redirect_to: Option<String>,
    /// The baked document of a current parcel (root ADR-0147), on the parcel edge.
    pub document: Option<String>,
    /// Every version the registry appended, oldest first: its code history.
    pub history: Vec<PlaceVersion>,
}

/// One version of a place as the registry appended it.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlaceVersion {
    /// The registry's order of versions.
    pub version_seq: i64,
    /// `current`, `historic` or `redirected`; null for a removal.
    pub status: Option<String>,
    /// The code the place had in this version.
    pub code: Option<String>,
    /// The place it became, when redirected.
    pub redirect_to: Option<String>,
    /// The release that appended it.
    pub release_id: Option<String>,
    /// When it was published (UTC, RFC 3339).
    pub published_at: Option<String>,
    /// The place was removed in this version.
    pub removed: bool,
}

/// The query of a lookup.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LookupParams {
    /// A parcel's PNU (19 digits), today's or an earlier one.
    pub pnu: String,
}

/// A place's identity and code history.
///
/// # Errors
/// No such place (404), or the registry copy is missing or did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/places/{place_id}",
    params(("place_id" = String, Path, description = "The place's id")),
    responses(
        (status = 200, description = "The place now and every version of it", body = Place),
        (status = 404, description = "No such place in the task's 시도"),
        (status = 503, description = "The registry copy is missing or did not answer")
    )
)]
pub async fn place(
    State(state): State<AppState>,
    Path(place_id): Path<String>,
) -> Result<Json<Place>, Refusal> {
    if place_id.is_empty() || place_id.len() > MAX_PLACE_ID {
        return Err(Refusal(StatusCode::NOT_FOUND, "no such place".to_owned()));
    }
    let found = with_copy(&state, move |state, connection| {
        place_of(connection, state, &place_id)
    })
    .await?;
    found
        .map(Json)
        .ok_or_else(|| Refusal(StatusCode::NOT_FOUND, "no such place".to_owned()))
}

/// The place a PNU names: `303` to it, or `301` to the place a renumbered one became.
///
/// # Errors
/// Not a PNU (400), no place had it (404), or the registry copy did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/places:lookup",
    params(LookupParams),
    responses(
        (status = 303, description = "The place whose code the PNU is or was (Location)"),
        (status = 301, description = "The PNU's place was redirected: the place it became (Location)"),
        (status = 400, description = "Not a PNU"),
        (status = 404, description = "No place in the task's 시도 ever had this PNU"),
        (status = 503, description = "The registry copy is missing or did not answer")
    )
)]
pub async fn lookup(
    State(state): State<AppState>,
    Query(params): Query<LookupParams>,
) -> Result<Response, Refusal> {
    let pnu = params.pnu.trim().to_owned();
    if !is_pnu(&pnu) {
        return Err(Refusal(
            StatusCode::BAD_REQUEST,
            "pnu must be a PNU (19 digits)".to_owned(),
        ));
    }
    let found = with_copy(&state, move |state, connection| {
        lookup_of(connection, state, &pnu)
    })
    .await?;
    let (status, place_id) = match found {
        Some(Found::Place(place_id)) => (StatusCode::SEE_OTHER, place_id),
        Some(Found::Redirected(place_id)) => (StatusCode::MOVED_PERMANENTLY, place_id),
        None => {
            return Err(Refusal(
                StatusCode::NOT_FOUND,
                "no place had this PNU".to_owned(),
            ))
        }
    };
    Ok((
        status,
        [(header::LOCATION, format!("/v1/places/{place_id}"))],
    )
        .into_response())
}

/// Runs `read` on the registry copy off the request thread.
pub(crate) async fn with_copy<T: Send + 'static>(
    state: &AppState,
    read: impl FnOnce(&AppState, &duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, Refusal> {
    let unavailable = || {
        Refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "the registry copy is unavailable".to_owned(),
        )
    };
    let copy = state.parcels.clone().ok_or_else(unavailable)?;
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let connection = copy
            .lock()
            .map_err(|_| anyhow::anyhow!("the registry copy's lock is poisoned"))?;
        read(&state, &connection)
    })
    .await
    .map_err(|error| Refusal(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
    .map_err(|error| {
        tracing::warn!(%error, "the registry copy did not answer");
        unavailable()
    })
}

/// The place `place_id` in the copy, if it has a current row.
///
/// # Errors
/// The copy cannot be read.
pub fn place_of(
    connection: &duckdb::Connection,
    state: &AppState,
    place_id: &str,
) -> anyhow::Result<Option<Place>> {
    let current = {
        let mut statement = connection.prepare(&format!(
            "SELECT unit, scope, status, current_code, redirect_to FROM {} \
             WHERE place_id = ? ORDER BY unit, scope LIMIT 1",
            state.places.current_table
        ))?;
        let mut rows = statement.query_map([place_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        match rows.next() {
            Some(row) => row?,
            None => return Ok(None),
        }
    };
    let (unit, scope, status, current_code, redirect_to) = current;
    let mut statement = connection.prepare(&format!(
        "SELECT version_seq, status, current_code, redirect_to, release_id, published_at, removed \
         FROM {} WHERE place_id = ? AND unit = ? AND scope = ? ORDER BY version_seq",
        state.places.versions_table
    ))?;
    let history = statement
        .query_map(duckdb::params![place_id, unit, scope], |row| {
            Ok(PlaceVersion {
                version_seq: row.get(0)?,
                status: row.get(1)?,
                code: row.get(2)?,
                redirect_to: row.get(3)?,
                release_id: row.get(4)?,
                published_at: row.get(5)?,
                removed: row.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let document = (unit == state.parcel_unit.as_ref() && status == state.parcel_status.as_ref())
        .then(|| {
            current_code
                .as_ref()
                .map(|pnu| format!("{}{pnu}", state.document_base))
        })
        .flatten();
    Ok(Some(Place {
        place_id: place_id.to_owned(),
        unit,
        scope,
        status,
        current_code,
        redirect_to,
        document,
        history,
    }))
}

/// Where a PNU leads.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    /// The place whose code it is, or the newest place whose code it was.
    Place(String),
    /// That place was redirected: the place it became.
    Redirected(String),
}

/// The place `pnu` names: the current parcel with that code, else the newest parcel that had it.
///
/// # Errors
/// The copy cannot be read.
pub fn lookup_of(
    connection: &duckdb::Connection,
    state: &AppState,
    pnu: &str,
) -> anyhow::Result<Option<Found>> {
    let now: Option<String> = connection
        .prepare(&format!(
            "SELECT place_id FROM {} WHERE pnu = ? LIMIT 1",
            state.parcel_table
        ))?
        .query_map([pnu], |row| row.get(0))?
        .next()
        .transpose()?;
    if let Some(place_id) = now {
        return Ok(Some(Found::Place(place_id)));
    }
    let mut statement = connection.prepare(&format!(
        "SELECT place_id, status, redirect_to FROM {current} WHERE unit = ? \
           AND place_id IN (SELECT place_id FROM {versions} WHERE unit = ? AND current_code = ?) \
         ORDER BY version_seq DESC, place_id LIMIT 1",
        current = state.places.current_table,
        versions = state.places.versions_table,
    ))?;
    let unit = state.parcel_unit.as_ref();
    let earlier = statement
        .query_map(duckdb::params![unit, unit, pnu], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .next()
        .transpose()?;
    Ok(earlier.map(|(place_id, status, redirect_to)| {
        match (status == state.places.redirected_status, redirect_to) {
            (true, Some(target)) => Found::Redirected(target),
            _ => Found::Place(place_id),
        }
    }))
}
