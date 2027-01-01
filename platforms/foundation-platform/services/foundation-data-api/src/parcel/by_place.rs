//! A parcel under the addresses it had before `/v1/parcels/{asked}`, for the readers that still ask there:
//! `GET /v1/places/{place_id}`, its `/nearby`, and `GET /v1/places:lookup?pnu=`. This module goes with the last of them.

use anyhow::Context as _;
use axum::{
    extract::{Path, Query},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use foundation_serving_files::shape::{Document, DOCUMENT};
use foundation_shared_kernel::PlaceId;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::{
    route::{born_in, key_of, no_such_parcel, Asked, DONG_DIGITS},
    Number, Place as Where, Standing,
};
use crate::{
    nearby::{nearby, Nearby, NearbyParams},
    refusal::Refusal,
    routes::told,
    serving::{Reading, PARCEL},
};

/// Why a lookup found no place: the one reason every reader of the rule records.
const NO_PLACE_ID: &str = "no_place_id";

/// A parcel as a place: what it is now and the numbers it has had.
#[derive(Debug, Serialize, ToSchema)]
pub struct Place {
    /// The place's id.
    #[serde(rename = "place_id")]
    id: String,
    /// `parcel`.
    unit: &'static str,
    /// The 시도 it was first registered in.
    scope: String,
    /// `current`, `historic` or `redirected`.
    status: &'static str,
    /// Its number (PNU) today, while it stands.
    current_code: Option<String>,
    /// The place it became, when redirected.
    redirect_to: Option<String>,
    /// The parcel standing on its spot today: itself while it stands; for one that ended by a split or a merger the
    /// one the map draws there now, which is where to look and not the same land (no price, area or history of the one
    /// is the other's). None when the map draws no parcel there now.
    now_at: Option<String>,
    /// A current parcel's latitude (WGS 84): the point inside it a map marker stands on; none when it has none.
    lat: Option<f64>,
    /// The longitude of that point.
    lon: Option<f64>,
    /// The industrial complex whose boundary that point lies in, by its id, or the part of one drawn by its parts:
    /// where the parcel stands, not a record that it belongs to the complex. None when the point lies in none or in
    /// more than one.
    enclosing_complex_id: Option<String>,
    /// Every number it has had, oldest first.
    history: Vec<PlaceVersion>,
}

/// A place under one number.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlaceVersion {
    /// Its turn among them.
    version_seq: usize,
    /// `current`.
    status: Option<&'static str>,
    /// The number (PNU).
    code: Option<String>,
    /// None.
    redirect_to: Option<String>,
    /// None: an edition keeps no releases.
    release_id: Option<String>,
    /// None, as the release.
    published_at: Option<String>,
    /// False.
    removed: bool,
}

/// The query of a lookup.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LookupParams {
    /// A parcel's PNU (19 digits), today's or an earlier one.
    pub pnu: String,
}

/// A parcel by its id alone: where it stands and the numbers it has had.
///
/// # Errors
/// No such place (404), or the files cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/places/{place_id}",
    security(()),
    params(("place_id" = String, Path, description = "The place's id")),
    responses(
        (status = 200, description = "The place now and every number it has had", body = Place),
        (status = 404, description = "No such place"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn place(reading: Reading, Path(place_id): Path<String>) -> Result<Response, Refusal> {
    let found = match Asked::read(&place_id) {
        Ok(Asked::Id(id)) => place_of(&reading, id)
            .await
            .map_err(|error| Refusal::unread(&error))?,
        Ok(Asked::Number(_)) | Err(_) => None,
    };
    found
        .map(told)
        .ok_or_else(|| Refusal(StatusCode::NOT_FOUND, "no such place".to_owned()))
}

/// The place a PNU names, today's or an earlier one: `303` to it (a split parcel's old PNU, its closed place).
///
/// # Errors
/// Not a PNU (400), no place had it (404), or the files cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/places:lookup",
    security(()),
    params(LookupParams),
    responses(
        (status = 303, description = "The place whose code the PNU is or was (Location)"),
        (status = 400, description = "Not a PNU"),
        (status = 404, description = "no_place_id: no place ever had this PNU"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn lookup(
    reading: Reading,
    Query(params): Query<LookupParams>,
) -> Result<Response, Refusal> {
    let Ok(asked @ Asked::Number(_)) = Asked::read(&params.pnu) else {
        return Err(Refusal(
            StatusCode::BAD_REQUEST,
            "pnu must be a PNU (19 digits)".to_owned(),
        ));
    };
    let key = key_of(&reading, &asked)
        .await
        .map_err(|error| Refusal::unread(&error))?;
    let place_id = key.as_ref().and_then(|key| key.get(DONG_DIGITS..));
    let place_id =
        place_id.ok_or_else(|| Refusal(StatusCode::NOT_FOUND, NO_PLACE_ID.to_owned()))?;
    let there = [(header::LOCATION, format!("/v1/places/{place_id}"))];
    Ok((StatusCode::SEE_OTHER, there).into_response())
}

/// What is near a parcel, as `/v1/parcels/{asked}/nearby` answers.
///
/// # Errors
/// As there.
#[utoipa::path(
    get,
    path = "/v1/places/{place_id}/nearby",
    security(()),
    params(("place_id" = String, Path, description = "The place's id"), NearbyParams),
    responses(
        (status = 200, description = "The nearest facilities, the stores around and the highway access points; `located` false when the parcel's point is not known yet", body = Nearby),
        (status = 400, description = "`store_reach_m` is not a whole number from 1 to 3000"),
        (status = 404, description = "No standing parcel has it"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn place_nearby(
    reading: Reading,
    place_id: Path<String>,
    params: Query<NearbyParams>,
) -> Result<Response, Refusal> {
    if PlaceId::parse(&place_id).is_none() {
        return Err(no_such_parcel());
    }
    nearby(reading, place_id, params).await
}

async fn place_of(reading: &Reading, asked: String) -> anyhow::Result<Option<Place>> {
    let asked = Asked::Id(asked);
    let Some(key) = key_of(reading, &asked).await? else {
        return Ok(None);
    };
    let Asked::Id(place_id) = asked else {
        return Ok(None);
    };
    let document = reading.text(PARCEL, &key, DOCUMENT).await?;
    let document = document.context("no row for a parcel that has a name")?;
    let document: Document<'_> = serde_json::from_str(&document)?;
    let parcel = Where::of(&document)?;
    let stands = matches!(parcel.status, Standing::Standing);
    let itself = parcel.id == place_id;
    let status = match (itself, stands) {
        (false, _) => "redirected",
        (true, true) => "current",
        (true, false) => "historic",
    };
    let now_at = if stands {
        Some(parcel.id)
    } else {
        parcel.now_at
    };
    let current = itself && stands;
    let point = parcel.lon.zip(parcel.lat).filter(|_| current);
    let complexes = &reading.open().complexes;
    let around = point.and_then(|(lon, lat)| complexes.around(lon, lat));
    let numbers = parcel.numbers.iter().rev().filter(|_| itself);
    let history = numbers
        .enumerate()
        .map(|(at, Number { pnu, .. })| PlaceVersion {
            version_seq: at + 1,
            status: Some("current"),
            code: Some((*pnu).to_owned()),
            redirect_to: None,
            release_id: None,
            published_at: None,
            removed: false,
        });
    Ok(Some(Place {
        unit: "parcel",
        scope: born_in(&key).to_owned(),
        status,
        current_code: current.then(|| parcel.pnu.to_owned()),
        redirect_to: (!itself).then(|| parcel.id.to_owned()),
        now_at: now_at.map(str::to_owned),
        lat: point.map(|(_, lat)| lat),
        lon: point.map(|(lon, _)| lon),
        enclosing_complex_id: around.map(|(complex_id, _)| complex_id.to_owned()),
        history: history.collect(),
        id: place_id,
    }))
}
