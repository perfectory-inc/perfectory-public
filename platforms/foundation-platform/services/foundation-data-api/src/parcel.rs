//! One parcel: where it is, and what every official source says of it.
//!
//! Its document holds what is its own; where it lies and what is closed change without it, and [`Document::answer`] puts
//! them together. A parcel nothing changed for is answered the same in every edition, so the dates of the sources, which
//! change for all at once, are the edition's to tell (`/v1/edition`).

use std::collections::BTreeMap;

use anyhow::Context as _;
use foundation_serving_files::shape::{Fact, Source};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use utoipa::ToSchema;

use crate::{closed::Closed, lot};

pub mod route;
#[cfg(test)]
mod tests;

/// A parcel's document, as its file holds it.
#[derive(Debug, Deserialize)]
pub struct Document<'a> {
    place_id: &'a str,
    status: Standing,
    pnu: &'a str,
    #[serde(borrow)]
    numbers: Vec<Number<'a>>,
    lon: Option<f64>,
    lat: Option<f64>,
    /// The parcel that stands where this one ended.
    now_at: Option<&'a str>,
    #[serde(borrow, default)]
    sections: Sections<'a>,
    /// The sections read from their other source (`Fact::other_sources`).
    #[serde(borrow, default)]
    other_source: Vec<&'a str>,
}

/// The sections of the sources asked every day, a file of their own.
#[derive(Debug, Default, Deserialize)]
pub struct Daily<'a> {
    #[serde(borrow, default)]
    sections: Sections<'a>,
}

type Sections<'a> = BTreeMap<&'a str, &'a RawValue>;

/// What stands around a parcel and is no part of its document.
#[derive(Debug, Default)]
pub struct Around<'a> {
    /// The name of its region in force.
    pub region: Option<&'a str>,
    /// The id and the name of the industrial complex its point lies in.
    pub complex: Option<(&'a str, &'a str)>,
    /// The parcel asked for, when it ended and this one stands there.
    pub instead_of: Option<&'a Document<'a>>,
}

/// A parcel, and what every official source says of it.
#[derive(Debug, Serialize, ToSchema)]
pub struct Parcel<'a> {
    /// The parcel's own id, which never changes.
    place_id: &'a str,
    status: Standing,
    /// Its number (PNU) today; of one that ended, its last.
    pnu: &'a str,
    /// The 법정동 that number is in.
    legal_dong_code: &'a str,
    address: Address<'a>,
    /// Every number it has had, the newest first.
    numbers: Vec<Number<'a>>,
    /// The longitude of the point inside it that a map marker stands on.
    lon: Option<f64>,
    lat: Option<f64>,
    /// The industrial complex whose boundary that point lies in: where the parcel stands, not a record that it belongs
    /// to the complex. None when the point lies in none or in two.
    complex: Option<EnclosingComplex<'a>>,
    /// The parcel asked for, when it ended: the one answered stands there now and is not the same land.
    #[serde(skip_serializing_if = "Option::is_none")]
    instead_of: Option<InsteadOf<'a>>,
    /// The 시도 by which `/v1/edition` tells the dates of its sources: the one it was first registered in, which stays
    /// when the region is renumbered.
    as_of_region: &'a str,
    /// By their names. Their values are the registry's `parcel_document`.
    sections: BTreeMap<&'a str, Section<'a>>,
}

/// Whether a parcel stands.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// It stands.
    Standing,
    /// It ended by a split, a merger or a removal.
    Ended,
}

/// One number (PNU) a parcel has had.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct Number<'a> {
    pnu: &'a str,
    /// The day it began; none when no source says.
    from: Option<&'a str>,
    /// The day it ended; none while it is the parcel's.
    until: Option<&'a str>,
}

/// Where a parcel is, in words.
#[derive(Debug, Serialize, ToSchema)]
pub struct Address<'a> {
    /// The region's whole name.
    region: Option<&'a str>,
    /// The lot number after it (`산 12-3`).
    lot: String,
}

/// An industrial complex around a parcel.
#[derive(Debug, Serialize, ToSchema)]
pub struct EnclosingComplex<'a> {
    complex_id: &'a str,
    name: &'a str,
}

/// A parcel that ended.
#[derive(Debug, Serialize, ToSchema)]
pub struct InsteadOf<'a> {
    place_id: &'a str,
    /// Its last number.
    pnu: &'a str,
    /// The day that number ended.
    until: Option<&'a str>,
}

/// What one official source, or two together, say of a parcel.
#[derive(Debug, Serialize, ToSchema)]
pub struct Section<'a> {
    state: State,
    /// Where it was read from, when that is not its first source but the other one `/v1/edition` names.
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    value: Option<&'a RawValue>,
}

/// Whether a section is there.
#[derive(Clone, Copy, Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The source says this.
    Given,
    /// The source was read and says nothing of the parcel.
    None,
    /// The source is not read yet.
    NotYet,
    /// It is not shown now.
    Withheld,
}

impl<'a> Document<'a> {
    /// The answer of this parcel, first registered in the 시도 `as_of_region`, with what `daily` says of it. `facts` names
    /// every section it can have.
    ///
    /// # Errors
    ///
    /// Its number is none.
    pub fn answer(
        self,
        daily: &Daily<'a>,
        as_of_region: &'a str,
        facts: &BTreeMap<&'a str, &'a Fact>,
        closed: &Closed,
        around: &Around<'a>,
    ) -> anyhow::Result<Parcel<'a>> {
        let lot = lot::written(self.pnu)
            .with_context(|| format!("the parcel {} has no number", self.place_id))?;
        let sections = match self.status {
            Standing::Ended => BTreeMap::new(),
            Standing::Standing => facts
                .iter()
                .map(|(name, fact)| {
                    let value = daily.sections.get(name).or_else(|| self.sections.get(name));
                    let value = value.copied();
                    (*name, self.section(name, fact, as_of_region, value, closed))
                })
                .collect(),
        };
        Ok(Parcel {
            place_id: self.place_id,
            status: self.status,
            pnu: self.pnu,
            legal_dong_code: &self.pnu[..10],
            address: Address {
                region: around.region,
                lot,
            },
            numbers: self.numbers,
            lon: self.lon,
            lat: self.lat,
            as_of_region,
            complex: around
                .complex
                .map(|(complex_id, name)| EnclosingComplex { complex_id, name }),
            instead_of: around.instead_of.map(|ended| InsteadOf {
                place_id: ended.place_id,
                pnu: ended.pnu,
                until: ended.numbers.first().and_then(|last| last.until),
            }),
            sections,
        })
    }

    /// The section `name`, whose files say `value` of this parcel.
    fn section(
        &self,
        name: &str,
        fact: &'a Fact,
        as_of_region: &str,
        value: Option<&'a RawValue>,
        closed: &Closed,
    ) -> Section<'a> {
        let closed = closed.holds(name, self.place_id, fact.closed_revision);
        let value = value.filter(|_| !closed);
        let read = |source: &Source| source.as_of.contains_key(as_of_region);
        let state = match value {
            _ if closed => State::Withheld,
            Some(_) => State::Given,
            None if fact.every_parcel || !fact.sources.iter().all(read) => State::NotYet,
            None => State::None,
        };
        let other = value.is_some() && self.other_source.contains(&name);
        let source = fact.other_sources.first().filter(|_| other);
        Section {
            state,
            source: source.map(|source| source.name.as_str()),
            value,
        }
    }
}
