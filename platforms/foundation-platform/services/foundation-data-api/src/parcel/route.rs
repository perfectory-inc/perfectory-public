//! `GET /v1/parcels/{asked}` and `/v1/parcels/{asked}/units`: a parcel, read from the serving files.
//!
//! The number or the id asked for says which row is the parcel's, and that row and the day's are read side by side. One
//! request reads one edition from its start to its end.

use std::collections::BTreeSet;

use anyhow::Context as _;
use axum::{
    extract::{Path, State},
    http::{header, HeaderName, HeaderValue, StatusCode},
    middleware::from_fn,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use foundation_serving_files::{read::Keys, shape::KEY};
use foundation_shared_kernel::{pnu::is_pnu, PlaceId};
use serde::Serialize;
use serde_json::value::RawValue;

use super::{Around, Daily, Document, Parcel, Section, Standing};
use crate::{
    edition,
    limits::within_limits,
    refusal::Refusal,
    serving::{texts, Reading, Serving, PARCEL, PARCEL_DAILY, PARCEL_ID, PARCEL_NUMBER, UNIT},
};

#[cfg(test)]
mod tests;

/// The digits of a number (PNU) that name its 동.
const DONG_DIGITS: usize = 10;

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
        .route("/v1/edition", get(edition::edition))
        .with_state(serving);
    within_limits(routes)
        .layer(Extension(Named(named)))
        // The tag is the body's own: a parcel nothing changed for keeps it in the next edition.
        .layer(from_fn(foundation_http_validators::validate))
}

/// One parcel: where it is, and what every official source says of it.
///
/// A number it had before and an id merged into it name it too. For one that ended the answer is the parcel that stands
/// there now and `instead_of`; where none does, it is where the ended one was and no section.
///
/// # Errors
/// Neither a number nor an id (400), none has it (404), or the files cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/parcels/{asked}",
    security(()),
    params(("asked" = String, Path, description = "The parcel's number (PNU, 19 digits), today's or an earlier one, or its id")),
    responses(
        (status = 200, description = "The parcel", body = Parcel<'static>),
        (status = 400, description = "Neither a number nor an id"),
        (status = 404, description = "No parcel has it"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn parcel(
    State(serving): State<Serving>,
    Extension(named): Extension<Named>,
    Path(asked): Path<String>,
) -> Result<Response, Refusal> {
    let asked = Asked::read(&asked)?;
    let reading = serving.reading().ok_or_else(Refusal::opening)?;
    let answer = answer_of(&reading, &asked, named).await;
    answer
        .map_err(|error| Refusal::unread(&error))?
        .ok_or_else(no_such_parcel)
}

/// The units (호실) of the buildings on a parcel, which may be longer than all else said of it.
///
/// # Errors
/// Neither a number nor an id (400), no standing parcel has it (404), or the files cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/parcels/{asked}/units",
    security(()),
    params(("asked" = String, Path, description = "The parcel's number (PNU, 19 digits), today's or an earlier one, or its id")),
    responses(
        (status = 200, description = "The section `units` of the parcel", body = Section<'static>),
        (status = 400, description = "Neither a number nor an id"),
        (status = 404, description = "No standing parcel has it"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn units(
    State(serving): State<Serving>,
    Extension(named): Extension<Named>,
    Path(asked): Path<String>,
) -> Result<Response, Refusal> {
    let asked = Asked::read(&asked)?;
    let reading = serving.reading().ok_or_else(Refusal::opening)?;
    let answer = units_of(&reading, &asked, named).await;
    answer
        .map_err(|error| Refusal::unread(&error))?
        .ok_or_else(no_such_parcel)
}

fn no_such_parcel() -> Refusal {
    Refusal(StatusCode::NOT_FOUND, "no such parcel".to_owned())
}

/// What a parcel is asked for by.
#[derive(Debug)]
enum Asked {
    Number(String),
    Id(String),
}

impl Asked {
    fn read(text: &str) -> Result<Self, Refusal> {
        let text = text.trim().to_owned();
        if is_pnu(&text) {
            Ok(Self::Number(text))
        } else if PlaceId::parse(&text).is_some() {
            Ok(Self::Id(text))
        } else {
            Err(Refusal(
                StatusCode::BAD_REQUEST,
                "a parcel is asked for by its number (19 digits) or its id".to_owned(),
            ))
        }
    }
}

/// What the files hold of one parcel.
struct Rows {
    key: String,
    document: String,
    daily: Option<String>,
}

async fn answer_of(
    reading: &Reading,
    asked: &Asked,
    named: Named,
) -> anyhow::Result<Option<Response>> {
    let Some(key) = key_of(reading, asked).await? else {
        return Ok(None);
    };
    let found = rows_of(reading, key).await?;
    let document: Document<'_> = serde_json::from_str(&found.document)?;
    let there;
    let (rows, document, ended) = match document.now_at {
        None => (&found, document, None),
        Some(now_at) => {
            let key = key_of(reading, &Asked::Id(now_at.to_owned())).await?;
            there = rows_of(reading, key.context("no row for the parcel there now")?).await?;
            let standing: Document<'_> = serde_json::from_str(&there.document)?;
            (&there, standing, Some(document))
        }
    };
    let daily: Daily<'_> = rows
        .daily
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    let open = reading.open();
    let around = Around {
        region: document
            .pnu
            .get(..DONG_DIGITS)
            .and_then(|code| open.region(code)),
        complex: document
            .lon
            .zip(document.lat)
            .and_then(|(lon, lat)| open.complexes.around(lon, lat)),
        instead_of: ended.as_ref(),
    };
    let facts = reading.facts(&[PARCEL, PARCEL_DAILY])?;
    let parcel: Parcel<'_> = document.answer(
        &daily,
        born_in(&rows.key),
        &facts,
        reading.closed(),
        &around,
    )?;
    Ok(Some(told(reading, named, parcel)))
}

async fn units_of(
    reading: &Reading,
    asked: &Asked,
    named: Named,
) -> anyhow::Result<Option<Response>> {
    let Some(key) = key_of(reading, asked).await? else {
        return Ok(None);
    };
    let (document, units) = tokio::try_join!(
        reading.text(PARCEL, &key, "document"),
        reading.text(UNIT, &key, "document"),
    )?;
    let document = document.context("no row for a parcel that has a name")?;
    let document: Document<'_> = serde_json::from_str(&document)?;
    if matches!(document.status, Standing::Ended) {
        return Ok(None);
    }
    let units: Option<&RawValue> = units.as_deref().map(serde_json::from_str).transpose()?;
    let facts = reading.facts(&[UNIT])?;
    let (name, fact) = facts
        .first_key_value()
        .context("the units have no source")?;
    let section = document.section(name, fact, born_in(&key), units, reading.closed());
    Ok(Some(told(reading, named, section)))
}

/// `answer`, with the edition it was read from and where its sources are told.
fn told(reading: &Reading, Named(name): Named, answer: impl Serialize) -> Response {
    let headers = [
        (name, reading.open().named.clone()),
        (header::LINK, DESCRIBED_BY),
        (header::CACHE_CONTROL, KEPT),
    ];
    (headers, Json(answer)).into_response()
}

/// The key of the parcel asked for; none when nothing has that name.
///
/// A number the registry does not know may be the lot's under a code its 동 also has. It is taken when all of those that
/// are known name one parcel.
async fn key_of(reading: &Reading, asked: &Asked) -> anyhow::Result<Option<String>> {
    match asked {
        Asked::Id(id) => key_by(reading, PARCEL_ID, vec![id.clone()]).await,
        Asked::Number(pnu) => {
            let key = key_by(reading, PARCEL_NUMBER, vec![pnu.clone()]).await?;
            if key.is_some() {
                return Ok(key);
            }
            let (dong, lot) = pnu.split_at(DONG_DIGITS);
            let others = reading.open().other_codes(dong).iter();
            let others = others.map(|code| format!("{code}{lot}")).collect();
            key_by(reading, PARCEL_NUMBER, others).await
        }
    }
}

/// The key of the one parcel that `names` name in `dataset`: the 동 it was born in, then its id.
async fn key_by(
    reading: &Reading,
    dataset: &str,
    names: Vec<String>,
) -> anyhow::Result<Option<String>> {
    let names = names.into_iter().map(Keys::One).collect();
    let mut found = BTreeSet::new();
    for rows in reading
        .rows(dataset, names, &[KEY, "born_in", "place_id"])
        .await?
    {
        let (names, born_in, ids) = (
            texts(&rows, KEY)?,
            texts(&rows, "born_in")?,
            texts(&rows, "place_id")?,
        );
        for row in 0..rows.num_rows() {
            let id = [ids.value(row), names.value(row)]
                .into_iter()
                .find(|id| !id.is_empty());
            found.insert(format!("{}{}", born_in.value(row), id.unwrap_or_default()));
        }
    }
    Ok(found.pop_first().filter(|_| found.is_empty()))
}

/// The 시도 of the parcel at `key`, by which the lists tell their sources' dates.
fn born_in(key: &str) -> &str {
    key.get(..2).unwrap_or_default()
}

async fn rows_of(reading: &Reading, key: String) -> anyhow::Result<Rows> {
    let (document, daily) = tokio::try_join!(
        reading.text(PARCEL, &key, "document"),
        reading.text(PARCEL_DAILY, &key, "document"),
    )?;
    let document = document.context("no row for a parcel that has a name")?;
    Ok(Rows {
        key,
        document,
        daily,
    })
}
