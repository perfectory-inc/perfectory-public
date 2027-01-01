//! `GET /v1/parcels/{asked}`, and under it `/units` and `/unit-prices`: a parcel, read from the serving files.
//!
//! The number or the id asked for says which row is the parcel's, and that row and the day's are read side by side. One
//! request reads one edition from its start to its end.

use std::collections::BTreeSet;

use anyhow::Context as _;
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::Response,
    Extension,
};
use foundation_serving_files::read::Keys;
use foundation_serving_files::shape::{texts, Document, DOCUMENT, KEY};
use foundation_shared_kernel::{pnu::is_pnu, PlaceId};
use geo::Point;
use serde::Deserialize;
use serde_json::value::RawValue;
use utoipa::IntoParams;

use super::{Around, Parcel, Place, Section, Standing};
use crate::{
    refusal::Refusal,
    routes::{told, Named},
    serving::{
        column, listed, Reading, PARCEL, PARCEL_DAILY, PARCEL_ID, PARCEL_NUMBER, UNIT, UNIT_PRICE,
    },
};

/// The digits of a number (PNU) that name its 동.
const DONG_DIGITS: usize = 10;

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
    reading: Reading,
    Extension(named): Extension<Named>,
    Path(asked): Path<String>,
) -> Result<Response, Refusal> {
    let asked = Asked::read(&asked)?;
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
    reading: Reading,
    Extension(named): Extension<Named>,
    Path(asked): Path<String>,
) -> Result<Response, Refusal> {
    let asked = Asked::read(&asked)?;
    let answer = units_of(&reading, &asked, named).await;
    answer
        .map_err(|error| Refusal::unread(&error))?
        .ok_or_else(no_such_parcel)
}

/// Which of the unit prices on a parcel are asked for.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PricedBuilding {
    /// One building's alone, by its number in the building register; empty, those of the units no building is known for.
    /// Without it, all.
    register_pk: Option<String>,
}

/// The official prices of the units on a parcel, building by building.
///
/// # Errors
/// Neither a number nor an id (400), no standing parcel has it (404), or the files cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/parcels/{asked}/unit-prices",
    security(()),
    params(
        ("asked" = String, Path, description = "The parcel's number (PNU, 19 digits), today's or an earlier one, or its id"),
        PricedBuilding
    ),
    responses(
        (status = 200, description = "The section `unit_prices` of the parcel: a list of buildings", body = Section<'static>),
        (status = 400, description = "Neither a number nor an id"),
        (status = 404, description = "No standing parcel has it"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn unit_prices(
    reading: Reading,
    Extension(named): Extension<Named>,
    Path(asked): Path<String>,
    Query(building): Query<PricedBuilding>,
) -> Result<Response, Refusal> {
    let asked = Asked::read(&asked)?;
    let answer = prices_of(&reading, &asked, building.register_pk.as_deref(), named).await;
    answer
        .map_err(|error| Refusal::unread(&error))?
        .ok_or_else(no_such_parcel)
}

/// The answer when no parcel has the name.
#[must_use]
pub fn no_such_parcel() -> Refusal {
    Refusal(StatusCode::NOT_FOUND, "no such parcel".to_owned())
}

/// What a parcel is asked for by.
#[derive(Debug)]
pub enum Asked {
    /// Its number (PNU), today's or an earlier one.
    Number(String),
    /// Its id, or one merged into it.
    Id(String),
}

impl Asked {
    /// What `text` asks for a parcel by.
    ///
    /// # Errors
    ///
    /// It is neither a number nor an id.
    pub fn read(text: &str) -> Result<Self, Refusal> {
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
    let place = Place::of(&document)?;
    let there;
    let (rows, document, place, ended) = match place.now_at {
        None => (&found, document, place, None),
        Some(now_at) => {
            let key = key_of(reading, &Asked::Id(now_at.to_owned())).await?;
            there = rows_of(reading, key.context("no row for the parcel there now")?).await?;
            let document: Document<'_> = serde_json::from_str(&there.document)?;
            let standing = Place::of(&document)?;
            (&there, document, standing, Some(place))
        }
    };
    let daily: Document<'_> = rows
        .daily
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    let open = reading.open();
    let around = Around {
        region: place
            .pnu
            .get(..DONG_DIGITS)
            .and_then(|code| open.regions.named(code))
            .map(|region| region.full_name.as_str()),
        complex: place
            .lon
            .zip(place.lat)
            .and_then(|(lon, lat)| open.complexes.around(lon, lat)),
        instead_of: ended.as_ref(),
    };
    let facts = reading.facts(&[PARCEL, PARCEL_DAILY]);
    let parcel: Parcel<'_> = place.answer(
        [&daily, &document],
        born_in(&rows.key),
        &facts,
        reading.closed(),
        &around,
    )?;
    Ok(Some(told(reading, named, parcel)))
}

/// The number the parcel asked for has today, and its point when that is known; none when no such parcel stands.
///
/// # Errors
///
/// The files cannot be read.
pub async fn standing(
    reading: &Reading,
    asked: &Asked,
) -> anyhow::Result<Option<(String, Option<Point>)>> {
    let Some(key) = key_of(reading, asked).await? else {
        return Ok(None);
    };
    let document = reading.text(PARCEL, &key, DOCUMENT).await?;
    let document = document.context("no row for a parcel that has a name")?;
    let place = Place::of(&serde_json::from_str(&document)?)?;
    if matches!(place.status, Standing::Ended) {
        return Ok(None);
    }
    let point = place.lon.zip(place.lat).map(Point::from);
    Ok(Some((place.pnu.to_owned(), point)))
}

async fn units_of(
    reading: &Reading,
    asked: &Asked,
    named: Named,
) -> anyhow::Result<Option<Response>> {
    let Some(key) = key_of(reading, asked).await? else {
        return Ok(None);
    };
    let wanted = Keys::One(key.clone());
    section_apart(reading, &key, UNIT, wanted, only, named).await
}

async fn prices_of(
    reading: &Reading,
    asked: &Asked,
    building: Option<&str>,
    named: Named,
) -> anyhow::Result<Option<Response>> {
    let Some(key) = key_of(reading, asked).await? else {
        return Ok(None);
    };
    let wanted = building.map_or_else(
        || Keys::Under(key.clone()),
        |register_pk| Keys::One(format!("{key}{register_pk}")),
    );
    section_apart(reading, &key, UNIT_PRICE, wanted, listed, named).await
}

/// The text a section has in its one row.
fn only(texts: &[&str]) -> anyhow::Result<Option<Box<RawValue>>> {
    let text = texts.first().map(|text| (*text).to_owned());
    Ok(text.map(RawValue::from_string).transpose()?)
}

/// The one section that the files of `dataset` hold, of the parcel at `key`: its value is what `value` makes of the texts
/// it has in the rows `wanted`, which are read beside the parcel's document. None for a parcel that ended.
async fn section_apart(
    reading: &Reading,
    key: &str,
    dataset: &str,
    wanted: Keys,
    value: fn(&[&str]) -> anyhow::Result<Option<Box<RawValue>>>,
    named: Named,
) -> anyhow::Result<Option<Response>> {
    let (document, rows) = tokio::try_join!(
        reading.text(PARCEL, key, DOCUMENT),
        reading.rows(dataset, vec![wanted], &[DOCUMENT]),
    )?;
    let document = document.context("no row for a parcel that has a name")?;
    let place = Place::of(&serde_json::from_str(&document)?)?;
    if matches!(place.status, Standing::Ended) {
        return Ok(None);
    }
    let facts = reading.facts(&[dataset]);
    let (name, fact) = facts
        .first_key_value()
        .with_context(|| format!("the files of {dataset} name no section"))?;
    let (mut texts, mut other) = (Vec::new(), false);
    for text in column(&rows, DOCUMENT)? {
        let document: Document<'_> = serde_json::from_str(text)?;
        other |= document.other_source.contains(name);
        texts.extend(document.sections.get(name).copied().map(RawValue::get));
    }
    let value = value(&texts)?;
    let said = value.as_deref().map(|value| (value, other));
    let section = place.section(name, fact, born_in(key), said, reading.closed());
    Ok(Some(told(reading, named, section)))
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
            let others = reading.open().regions.registered(dong);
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
    let daily = async {
        if !reading.has(PARCEL_DAILY) {
            return Ok(None);
        }
        reading.text(PARCEL_DAILY, &key, DOCUMENT).await
    };
    let (document, daily) = tokio::try_join!(reading.text(PARCEL, &key, DOCUMENT), daily)?;
    let document = document.context("no row for a parcel that has a name")?;
    Ok(Rows {
        key,
        document,
        daily,
    })
}
