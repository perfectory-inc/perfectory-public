//! `GET /v1/places/{place_id}` and `GET /v1/places:lookup?pnu=`: a place's identity and code history
//! from the registry copy, and the PNU as the way in.
//!
//! The copy (`config/search-index.contract.json`'s `places`) holds the registry's current row of every
//! place of the task's 시도, made by the registry contract's current-rows rule, and every version the
//! registry appended: the service reads both and decides nothing about which row is current.

use std::collections::{BTreeSet, HashMap};

use anyhow::Context as _;
use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foundation_shared_kernel::pnu::{is_pnu, sido_range};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{copy::Copy, search::Refusal, AppState};

/// Why a lookup found no place: the one reason every reader of the rule records.
pub const NO_PLACE_ID: &str = "no_place_id";
/// Why a lookup cannot say yet: the copy answering holds no code of the PNU's 시도.
pub const SIDO_NOT_COVERED: &str = "sido_not_covered";
/// The digits of a PNU that name its 동.
const LEGAL_DONG_DIGITS: usize = 10;
/// The longest place id taken, in bytes.
const MAX_PLACE_ID: usize = 128;

/// A place: what it is now and every version the registry appended.
#[derive(Debug, Serialize, ToSchema)]
pub struct Place {
    /// The place's id.
    pub place_id: String,
    /// What kind of place it is (`parcel`, `building`, …).
    pub unit: String,
    /// The 시도 the registry keeps it under, or `national` (a 읍면동's).
    pub scope: String,
    /// `current`, `historic` or `redirected`.
    pub status: String,
    /// Its code now (a parcel's PNU), when it has one.
    pub current_code: Option<String>,
    /// The place it became, when redirected.
    pub redirect_to: Option<String>,
    /// The parcel standing on its spot today: itself while it stands; for one that ended by a split or a merger the
    /// one the map draws there now, which is where to look and not the same land (no price, area or history of the one
    /// is the other's). None when the map draws no parcel there now, and for a place that is no parcel.
    pub now_at: Option<String>,
    /// The baked document of a current parcel, on the parcel edge.
    pub document: Option<String>,
    /// A current parcel's latitude (WGS 84): the point inside it a map marker stands on; none when it has none.
    pub lat: Option<f64>,
    /// The longitude of that point.
    pub lon: Option<f64>,
    /// The industrial complex whose boundary that point lies in, by its id, or the part of one drawn by its parts:
    /// where the parcel stands, not a record that it belongs to the complex. None when the point lies in none or in
    /// more than one.
    pub enclosing_complex_id: Option<String>,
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
    security(()),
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

/// The place a PNU names, today's or an earlier one: `303` to it (a split parcel's old PNU, its closed place).
///
/// # Errors
/// Not a PNU (400), no place had it (404), or the registry copy did not answer or does not cover its 시도 (503).
#[utoipa::path(
    get,
    path = "/v1/places:lookup",
    security(()),
    params(LookupParams),
    responses(
        (status = 303, description = "The place whose code the PNU is or was (Location)"),
        (status = 400, description = "Not a PNU"),
        (status = 404, description = "no_place_id: no place ever had this PNU"),
        (status = 503, description = "sido_not_covered: the copy answering does not hold the PNU's 시도 yet, so whether a place has it is not known; or the registry copy is missing or did not answer")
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
    let (found, covered) = with_copy(&state, move |state, connection| {
        let found = lookup_of(connection, state, &pnu)?;
        let covered = found.is_some() || covers(connection, state, &pnu)?;
        Ok((found, covered))
    })
    .await?;
    if !covered {
        return Err(Refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            SIDO_NOT_COVERED.to_owned(),
        ));
    }
    let place_id = found.ok_or_else(|| Refusal(StatusCode::NOT_FOUND, NO_PLACE_ID.to_owned()))?;
    Ok((
        StatusCode::SEE_OTHER,
        [(header::LOCATION, format!("/v1/places/{place_id}"))],
    )
        .into_response())
}

/// Runs `read` on the registry copy, on a connection of its own, off the request thread.
pub(crate) async fn with_copy<T: Send + 'static>(
    state: &AppState,
    read: impl FnOnce(&AppState, &duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, Refusal> {
    with(state, &state.copy, read).await
}

/// Runs `read` on the `copy` in service, as [`with_copy`] does on the registry's.
pub(crate) async fn with<T: Send + 'static>(
    state: &AppState,
    copy: &Copy,
    read: impl FnOnce(&AppState, &duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, Refusal> {
    let unavailable = || {
        Refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "the copy is unavailable".to_owned(),
        )
    };
    let turn = copy.turn().await.map_err(|_| unavailable())?;
    let copy = copy.now().ok_or_else(unavailable)?;
    let state = state.clone();
    copy.read(turn, move |connection| read(&state, connection))
        .await
        .map_err(|error| {
            tracing::warn!(%error, "the copy did not answer");
            unavailable()
        })
}

/// A place's current row: its unit, scope, status, current code and the place it became.
type CurrentRow = (String, String, String, Option<String>, Option<String>);

/// The current row of `place_id`, if it has one.
fn current_row(
    connection: &duckdb::Connection,
    state: &AppState,
    place_id: &str,
) -> anyhow::Result<Option<CurrentRow>> {
    Ok(connection
        .prepare(&format!(
            "SELECT unit, scope, status, current_code, redirect_to FROM {} \
             WHERE place_id = ? ORDER BY unit, scope LIMIT 1",
            state.places.current_table
        ))?
        .query_map([place_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .next()
        .transpose()?)
}

/// The parcel standing today on the spot of the parcel place `place_id` ([`Place::now_at`]), read from `places`, the
/// places' current rows, whose standing parcels are of `unit` and `status`: the one rule the place, the lookup by
/// number and the search answer by.
///
/// # Errors
/// The copy cannot be read.
pub(crate) fn now_at(
    connection: &duckdb::Connection,
    places: &str,
    (unit, status): (&str, &str),
    place_id: &str,
) -> anyhow::Result<Option<String>> {
    // The service is deployed before the lane writes a copy with the column: until then only a standing one answers.
    let ended = if holds_column(connection, places, "now_at")? {
        "now_at"
    } else {
        "NULL::VARCHAR"
    };
    let mut statement = connection.prepare(&format!(
        "SELECT status, redirect_to, {ended} FROM {places} WHERE place_id = ? AND unit = ?"
    ))?;
    let mut asked = place_id.to_owned();
    // A redirect leads to a place that stands or ended itself; a second is not followed.
    for _ in 0..2 {
        let found = statement
            .query_map([&asked, unit], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .next()
            .transpose()?;
        match found {
            Some((now, ..)) if now == status => return Ok(Some(asked)),
            Some((_, Some(to), _)) => asked = to,
            Some((_, None, there)) => return Ok(there),
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// Whether a place of `unit` and `status` is a parcel standing today.
fn stands(state: &AppState, unit: &str, status: &str) -> bool {
    unit == state.parcel_unit.as_ref() && status == state.parcel_status.as_ref()
}

/// A parcel's code and its marker point (latitude, longitude).
pub(crate) type StandingParcel = (String, Option<(f64, f64)>);

/// The code of the parcel `place_id` and its marker point, when it is a parcel standing today: for
/// a route that says nothing else of the place.
///
/// # Errors
/// The copy cannot be read.
pub(crate) fn parcel_of(
    connection: &duckdb::Connection,
    state: &AppState,
    place_id: &str,
) -> anyhow::Result<Option<StandingParcel>> {
    let Some((unit, _, status, Some(pnu), _)) = current_row(connection, state, place_id)? else {
        return Ok(None);
    };
    if !stands(state, &unit, &status) {
        return Ok(None);
    }
    let (lat, lon) = point_of(connection, state, &pnu)?;
    Ok(Some((pnu, lat.zip(lon))))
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
    let Some((unit, scope, status, current_code, redirect_to)) =
        current_row(connection, state, place_id)?
    else {
        return Ok(None);
    };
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
    let parcel = current_code
        .as_deref()
        .filter(|_| stands(state, &unit, &status));
    let document = parcel.map(|pnu| format!("{}{pnu}", state.document_base));
    let (lat, lon) = match parcel {
        Some(pnu) => point_of(connection, state, pnu)?,
        None => (None, None),
    };
    let enclosing_complex_id = match lon.zip(lat) {
        Some(point) => complex_of(connection, state, point)?,
        None => None,
    };
    let now_at = now_at(
        connection,
        &state.places.current_table,
        (&state.parcel_unit, &state.parcel_status),
        place_id,
    )?;
    Ok(Some(Place {
        place_id: place_id.to_owned(),
        now_at,
        unit,
        scope,
        status,
        current_code,
        redirect_to,
        document,
        lat,
        lon,
        enclosing_complex_id,
        history,
    }))
}

/// The marker point (latitude, longitude) the copy gives the parcel code `pnu`, none when it has none.
fn point_of(
    connection: &duckdb::Connection,
    state: &AppState,
    pnu: &str,
) -> anyhow::Result<(Option<f64>, Option<f64>)> {
    // The service is deployed before the lane writes a copy with the points: until then a parcel has none.
    if !holds_column(connection, &state.parcel_table, "lat")? {
        return Ok((None, None));
    }
    Ok(connection
        .prepare(&format!(
            "SELECT lat, lon FROM {} WHERE pnu = ?",
            state.parcel_table
        ))?
        .query_map([pnu], |row| Ok((row.get(0)?, row.get(1)?)))?
        .next()
        .transpose()?
        .unwrap_or_default())
}

/// Whether the copy's `table` has `column`: as [`holds`], for a table that gained one.
pub(crate) fn holds_column(
    connection: &duckdb::Connection,
    table: &str,
    column: &str,
) -> anyhow::Result<bool> {
    Ok(connection.query_row(
        "SELECT count(*) = 1 FROM duckdb_columns() \
         WHERE database_name = current_database() AND table_name = ? AND column_name = ?",
        [table, column],
        |row| row.get(0),
    )?)
}

/// Whether the copy has `table`: the service is deployed before the lane writes a copy with a new one.
pub(crate) fn holds(connection: &duckdb::Connection, table: &str) -> anyhow::Result<bool> {
    Ok(connection.query_row(
        "SELECT count(*) = 1 FROM information_schema.tables WHERE table_catalog = current_database() AND table_name = ?",
        [table],
        |row| row.get(0),
    )?)
}

/// Whether a line east from the point `lon`, `lat` crosses an edge of the boundaries' table, as SQL: by the even-odd rule
/// it crosses the boundary it is inside of an odd number of times. An edge holds its south end and not its north, so a
/// point on the line two complexes share is never in both.
pub(crate) fn crosses(lon: &str, lat: &str) -> String {
    format!("y1 <= {lat} AND y2 > {lat} AND x1 + ({lat} - y1) / (y2 - y1) * (x2 - x1) > {lon}")
}

/// The one complex the point `(lon, lat)` lies in ([`crosses`]).
fn complex_of(
    connection: &duckdb::Connection,
    state: &AppState,
    (lon, lat): (f64, f64),
) -> anyhow::Result<Option<String>> {
    if !holds(connection, &state.complex_table)? {
        return Ok(None);
    }
    let mut inside = connection
        .prepare(&format!(
            "SELECT complex_id FROM {} \
             WHERE {} GROUP BY complex_id HAVING count(*) % 2 = 1 LIMIT 2",
            state.complex_table,
            crosses("?1", "?2")
        ))?
        .query_map(duckdb::params![lon, lat], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(inside.pop().filter(|_| inside.is_empty()))
}

/// The place `pnu` names, by the one PNU-to-place rule the copy was written with
/// (`config/search-index.contract.json`'s `places.codes_table`).
///
/// A number no place ever had is its lot's under the codes the registry knows its 동 by ([`registered_codes`]). None when
/// that is no place's either, or two places'.
///
/// # Errors
/// The copy cannot be read.
pub fn lookup_of(
    connection: &duckdb::Connection,
    state: &AppState,
    pnu: &str,
) -> anyhow::Result<Option<String>> {
    let mut statement = connection.prepare(&format!(
        "SELECT place_id FROM {} WHERE pnu = ?",
        state.places.codes_table
    ))?;
    let mut held_by = |pnu: &str| {
        statement
            .query_map([pnu], |row| row.get::<_, String>(0))?
            .next()
            .transpose()
    };
    if let Some(found) = held_by(pnu)? {
        return Ok(Some(found));
    }
    let codes = registered_codes(connection, state, &[legal_dong_of(pnu)])?;
    let mut places = BTreeSet::new();
    for other in registered_numbers(pnu, &codes) {
        places.extend(held_by(&other)?);
    }
    Ok(places.pop_first().filter(|_| places.is_empty()))
}

/// The code of the 동 a PNU lies in.
pub(crate) fn legal_dong_of(pnu: &str) -> &str {
    pnu.get(..LEGAL_DONG_DIGITS).unwrap_or(pnu)
}

/// Of `codes`, 10-digit 법정동 codes, each the registry knows the lots of its 동 by other codes for, with them. The 동
/// changed its code whole, so a number under the one that no place ever had is its lot's under the others: the rule the
/// lanes read a number by (`place_door::other_codes_sql`).
///
/// # Errors
/// The copy cannot be read.
pub(crate) fn registered_codes(
    connection: &duckdb::Connection,
    state: &AppState,
    codes: &[&str],
) -> anyhow::Result<HashMap<String, Vec<String>>> {
    let mut registered: HashMap<String, Vec<String>> = HashMap::new();
    // The service is deployed before the lane writes a copy with the table.
    let table = &state.places.other_codes_table;
    if !holds(connection, table)? {
        return Ok(registered);
    }
    let mut statement = connection.prepare(&format!(
        "SELECT code, held FROM {table} WHERE code IN (SELECT unnest(string_split(?, ','))) ORDER BY held"
    ))?;
    for row in statement.query_map([codes.join(",")], |row| Ok((row.get(0)?, row.get(1)?)))? {
        let (code, held): (String, String) = row?;
        registered.entry(code).or_default().push(held);
    }
    Ok(registered)
}

/// `pnu` under each code `registered` ([`registered_codes`]) has for its 동's.
pub(crate) fn registered_numbers(
    pnu: &str,
    registered: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let dong = legal_dong_of(pnu);
    let lot = &pnu[dong.len()..];
    registered
        .get(dong)
        .into_iter()
        .flatten()
        .map(|held| format!("{held}{lot}"))
        .collect()
}

/// Whether the copy can say no place has `pnu`: it holds codes of the PNU's 시도, or of every 시도 in
/// force (then no 시도 has those digits). A copy of one 시도 answers while a wider one is being written.
///
/// # Errors
/// The copy cannot be read.
pub fn covers(
    connection: &duckdb::Connection,
    state: &AppState,
    pnu: &str,
) -> anyhow::Result<bool> {
    let holds = |sido: &str| -> anyhow::Result<bool> {
        let range = sido_range("pnu", sido).context("a 시도 is two digits")?;
        Ok(connection.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM {} WHERE {range})",
                state.places.codes_table
            ),
            [],
            |row| row.get(0),
        )?)
    };
    if holds(&pnu[..2])? {
        return Ok(true);
    }
    let in_force = connection
        .prepare(&format!(
            "SELECT DISTINCT substr(code, 1, 2) FROM {}",
            state.regions.table
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for sido in &in_force {
        if !holds(sido)? {
            return Ok(false);
        }
    }
    Ok(true)
}
