//! What a customer would be told of an edition, held against the rows its lists keep as lanes gave them.
//!
//! The files are of one set of parcels by then ([`check`](crate::check)). That they say what the lanes read, and that the
//! service tells what they say, is seen from outside alone: each row is asked for as a customer asks for it.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::ops::Range;

use anyhow::{bail, ensure, Context as _};
use bytes::Bytes;
use futures_util::stream::{self, StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::Value;

use crate::datasets::{COMPLEX, PARCEL, PARCEL_DAILY, PARCEL_ID, PARCEL_NUMBER, UNIT, UNIT_PRICE};
use crate::shape::{List, Sample, PLACE};

#[cfg(test)]
mod tests;

/// How many questions wait for their answers at once: customers ask the same service meanwhile.
const AT_ONCE: usize = 4;
/// How many of the rows that are told otherwise are named.
const NAMED: usize = 10;
/// Where a parcel's key has its id: behind the 동 it was born in.
const ID: Range<usize> = 10..46;
/// What an answer says of a parcel that has not ended, of one that has, and of a section it tells.
const STANDING: &str = "standing";
const ENDED: &str = "ended";
const GIVEN: &str = "given";
/// Of a section it does not tell because it is closed.
const WITHHELD: &str = "withheld";
const NOT_FOUND: &str = "it is not found";

/// The service customers are answered by, as a run asks it.
pub trait Service: Send + Sync {
    /// Whether it answers from an edition in this [`state`](crate::shape::Edition::state), after as long a wait as opening
    /// one takes.
    fn opens(&self, state: &str) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// What it answers to `path` from the edition in this state; none where it says there is no such thing.
    fn ask(
        &self,
        path: &str,
        state: &str,
    ) -> impl Future<Output = anyhow::Result<Option<Bytes>>> + Send;
}

/// What was asked for as a customer asks, and told as it was given.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Asked {
    /// How many rows of each section are told.
    pub told: BTreeMap<String, u64>,
    /// How many are not: they are of a parcel that ended since, or closed.
    pub untold: BTreeMap<String, u64>,
    /// The ids of the parcels they are of.
    pub parcels: BTreeSet<String>,
}

/// Asks `service` for every row that `lists` keep, of the edition it has open in this `state`. No row of the datasets
/// `unasked` is asked for, and of a layer of a map, which is drawn and not told, none is kept.
///
/// # Errors
///
/// One is told otherwise than it was given; nobody can be asked for the rows of another dataset, or none was kept; or the
/// service fails.
pub(crate) async fn ask(
    service: &impl Service,
    state: &str,
    lists: &BTreeMap<String, List>,
    unasked: &[&str],
) -> anyhow::Result<Asked> {
    let mut questions: BTreeMap<&str, Vec<Row<'_>>> = BTreeMap::new();
    for (dataset, list) in lists {
        if unasked.contains(&dataset.as_str()) {
            continue;
        }
        let told = list.facts().iter().filter(|(_, fact)| fact.layer.is_none());
        for (section, fact) in told {
            let row = |says| Row {
                dataset,
                section,
                says,
            };
            let rows: Vec<_> = fact.samples.values().flatten().map(row).collect();
            let places: u64 = fact.built.values().map(|built| built.places).sum();
            ensure!(
                !rows.is_empty() || places == 0,
                "no row of {dataset}/{section} was kept to ask for"
            );
            for row in rows {
                questions.entry(row.asked_by()?).or_default().push(row);
            }
        }
    }
    let questions: Vec<(&str, Vec<Row<'_>>)> = questions.into_iter().collect();
    let answered = (0..questions.len()).map(|at| {
        let (by, rows) = &questions[at];
        async move {
            let told = if by.is_empty() {
                complexes(service, state, rows).await?
            } else {
                parcel(service, state, by, rows).await?
            };
            anyhow::Ok((rows, told))
        }
    });
    let mut answered = stream::iter(answered).buffer_unordered(AT_ONCE);
    let (mut asked, mut otherwise) = (Asked::default(), Vec::new());
    while let Some((rows, told)) = answered.try_next().await? {
        for (row, told) in rows.iter().zip(told) {
            let (name, of) = (row.name(), row.of()?);
            match told {
                Told::AsGiven => *asked.told.entry(name).or_default() += 1,
                Told::Not => *asked.untold.entry(name).or_default() += 1,
                Told::Otherwise(what) => otherwise.push(format!("{name} of {of}: {what}")),
            }
            if row.dataset != COMPLEX {
                asked.parcels.insert(of);
            }
        }
    }
    otherwise.sort();
    let count = otherwise.len();
    otherwise.truncate(NAMED);
    ensure!(
        count == 0,
        "{count} rows are told otherwise than they were given: {}",
        otherwise.join("; ")
    );
    Ok(asked)
}

/// A row that a list keeps.
struct Row<'a> {
    dataset: &'a str,
    section: &'a str,
    says: &'a Sample,
}

/// What came of asking for a row.
enum Told {
    AsGiven,
    /// Nobody is told of it: its parcel has ended, or it is closed.
    Not,
    Otherwise(String),
}

impl Told {
    /// Of two that differ there, if they do.
    fn by(difference: Option<String>) -> Self {
        difference.map_or(Self::AsGiven, Self::Otherwise)
    }
}

impl<'a> Row<'a> {
    /// What it is counted as.
    fn name(&self) -> String {
        if self.dataset == self.section {
            self.dataset.to_owned()
        } else {
            format!("{}/{}", self.dataset, self.section)
        }
    }

    /// What one asks by for it: a parcel's id or number. Of the complexes there is one list.
    fn asked_by(&self) -> anyhow::Result<&'a str> {
        let key = self.says.key.as_str();
        match self.dataset {
            PARCEL | PARCEL_DAILY | UNIT | UNIT_PRICE => key
                .get(ID)
                .with_context(|| format!("the key {key} of {} names no parcel", self.name())),
            PARCEL_ID | PARCEL_NUMBER => Ok(key),
            COMPLEX => Ok(""),
            other => bail!("nobody can be asked for {other}"),
        }
    }

    /// Whether it says which parcel it is, and not something of one.
    fn names_a_parcel(&self) -> bool {
        matches!(self.dataset, PARCEL_ID | PARCEL_NUMBER) || self.section == PLACE
    }

    /// The parcel or the complex that it is of. Errors name this: a parcel's number is not for the logs.
    fn of(&self) -> anyhow::Result<String> {
        match self.dataset {
            PARCEL_NUMBER => {
                let of = self.parcel()?.remove("place_id");
                let of = of.as_ref().and_then(Value::as_str).map(str::to_owned);
                of.context("a number leads to no parcel")
            }
            COMPLEX => Ok(self.says.key.clone()),
            _ => self.asked_by().map(str::to_owned),
        }
    }

    /// The text of a row that is never without one.
    fn text(&self) -> anyhow::Result<&'a str> {
        let text = self.says.value.as_deref();
        text.with_context(|| format!("a row of {} says nothing", self.name()))
    }

    /// What it says of a parcel, with what its file leaves blank: what is the key itself, and what is not.
    fn parcel(&self) -> anyhow::Result<BTreeMap<String, Value>> {
        let mut says: BTreeMap<String, Value> = serde_json::from_str(self.text()?)?;
        for (name, value) in &mut says {
            if value == "" {
                *value = match name.as_str() {
                    "now_at" => Value::Null,
                    _ => self.says.key.as_str().into(),
                };
            }
        }
        Ok(says)
    }
}

/// The answer of a parcel, as much of it as rows say.
#[derive(Deserialize)]
struct Parcel<'a> {
    place_id: &'a str,
    status: &'a str,
    pnu: &'a str,
    numbers: Value,
    lon: Value,
    lat: Value,
    #[serde(borrow)]
    instead_of: Option<Ended<'a>>,
    #[serde(borrow)]
    sections: BTreeMap<&'a str, Section<'a>>,
}

/// The parcel that was asked for, where the answer is of the one that stands there now.
#[derive(Deserialize)]
struct Ended<'a> {
    place_id: &'a str,
    pnu: &'a str,
}

/// What is told of a section.
#[derive(Deserialize)]
struct Section<'a> {
    state: &'a str,
    #[serde(borrow)]
    source: Option<&'a RawValue>,
    #[serde(borrow)]
    value: Option<&'a RawValue>,
}

impl Parcel<'_> {
    /// What it says of the parcel that was asked for, in the words of that one's rows.
    fn place(&self) -> BTreeMap<&'static str, Value> {
        let ended = self.instead_of.as_ref().map(|ended| {
            BTreeMap::from([
                ("place_id", ended.place_id.into()),
                ("status", ENDED.into()),
                ("pnu", ended.pnu.into()),
                ("now_at", self.place_id.into()),
            ])
        });
        ended.unwrap_or_else(|| {
            BTreeMap::from([
                ("place_id", self.place_id.into()),
                ("status", self.status.into()),
                ("pnu", self.pnu.into()),
                ("numbers", self.numbers.clone()),
                ("lon", self.lon.clone()),
                ("lat", self.lat.clone()),
                ("now_at", Value::Null),
            ])
        })
    }
}

/// What is told of the rows that one asks for `by` a parcel's id or number.
async fn parcel(
    service: &impl Service,
    state: &str,
    by: &str,
    rows: &[Row<'_>],
) -> anyhow::Result<Vec<Told>> {
    let body = service.ask(&format!("/v1/parcels/{by}"), state).await?;
    let answer: Option<Parcel<'_>> = body.as_deref().map(serde_json::from_slice).transpose()?;
    let Some(answer) = answer else {
        let of = |row: &Row<'_>| row.says.value.as_ref().map(|_| NOT_FOUND.to_owned());
        return Ok(rows.iter().map(|row| Told::by(of(row))).collect());
    };
    let place = answer.place();
    let mut told = Vec::new();
    for row in rows {
        told.push(if row.names_a_parcel() {
            led(row, &place)?
        } else if place["place_id"] != by {
            Told::Otherwise(".place_id".to_owned())
        } else if place["status"] != STANDING {
            Told::Not
        } else if let PARCEL | PARCEL_DAILY = row.dataset {
            let section = answer.sections.get(row.section);
            section.map_or_else(
                || Ok(Told::Otherwise("it is not told".to_owned())),
                |section| section.tells(row, row.says.value.as_deref()),
            )?
        } else {
            alone(service, state, by, row).await?
        });
    }
    Ok(told)
}

/// What is told of a section that one asks for alone.
async fn alone(
    service: &impl Service,
    state: &str,
    by: &str,
    row: &Row<'_>,
) -> anyhow::Result<Told> {
    let value = row.says.value.clone();
    let (section, value) = if row.dataset == UNIT {
        ("units".to_owned(), value)
    } else {
        // There is a row for each building, and the answer is a list of buildings.
        let building = &row.says.key[ID.end..];
        let one = value.map(|value| format!("[{value}]"));
        (format!("unit-prices?register_pk={building}"), one)
    };
    let path = format!("/v1/parcels/{by}/{section}");
    let Some(body) = service.ask(&path, state).await? else {
        return Ok(Told::Otherwise(NOT_FOUND.to_owned()));
    };
    serde_json::from_slice::<Section<'_>>(&body)?.tells(row, value.as_deref())
}

/// Whether what is told of a `place` is what the row says of it, in all that both speak of.
fn led(row: &Row<'_>, place: &BTreeMap<&str, Value>) -> anyhow::Result<Told> {
    if row.says.value.is_none() {
        // It is no more: another is told of, if it was merged into one.
        let still = place["place_id"] == row.asked_by()?;
        return Ok(Told::by(still.then(|| "it is told still".to_owned())));
    }
    let says = row.parcel()?;
    let differs = says.iter().find_map(|(name, says)| {
        let within = apart(says, place.get(name.as_str())?)?;
        Some(format!(".{name}{within}"))
    });
    Ok(Told::by(differs))
}

impl Section<'_> {
    /// Whether it tells the `value` that the row says.
    fn tells(&self, row: &Row<'_>, value: Option<&str>) -> anyhow::Result<Told> {
        if self.state == WITHHELD {
            return Ok(Told::Not);
        }
        let given = self.state == GIVEN;
        let Some(value) = value else {
            return Ok(Told::by(given.then(|| "it is told still".to_owned())));
        };
        Ok(Told::by(if !given {
            Some(format!("it is told as {}", self.state))
        } else if self.source.is_some() != row.says.other_source {
            Some(".source".to_owned())
        } else {
            written(value, self.value.map_or("null", RawValue::get))?
        }))
    }
}

/// What is told of the rows of complexes: a line in the list of them all, and a document.
async fn complexes(
    service: &impl Service,
    state: &str,
    rows: &[Row<'_>],
) -> anyhow::Result<Vec<Told>> {
    #[derive(Deserialize)]
    struct Complexes<'a> {
        #[serde(borrow)]
        complexes: Vec<&'a RawValue>,
    }
    #[derive(Deserialize)]
    struct Complex {
        summary: String,
        document: String,
    }
    let body = service.ask("/v1/complexes", state).await?;
    let body = body.context("there is no list of the complexes")?;
    let list: Complexes<'_> = serde_json::from_slice(&body)?;
    let lines: BTreeSet<&str> = list.complexes.into_iter().map(RawValue::get).collect();
    let mut told = Vec::new();
    for row in rows {
        let says: Complex = serde_json::from_str(row.text()?)?;
        let path = format!("/v1/complexes/{}", row.says.key);
        told.push(Told::by(if !lines.contains(says.summary.as_str()) {
            Some("it is not listed so".to_owned())
        } else if let Some(body) = service.ask(&path, state).await? {
            written(&says.document, std::str::from_utf8(&body)?)?
        } else {
            Some(NOT_FOUND.to_owned())
        }));
    }
    Ok(told)
}

/// Where two texts differ first, if they do.
fn written(one: &str, other: &str) -> anyhow::Result<Option<String>> {
    if one == other {
        return Ok(None);
    }
    let [one, other] = [one, other].map(serde_json::from_str::<Value>);
    let within = apart(&one?, &other?).filter(|within| !within.is_empty());
    Ok(Some(
        within.unwrap_or_else(|| "it is written otherwise".to_owned()),
    ))
}

/// Where two values differ first, if they do. What is not there is as good as null.
fn apart(one: &Value, other: &Value) -> Option<String> {
    match (one, other) {
        (Value::Object(one), Value::Object(other)) => {
            let names: BTreeSet<&String> = one.keys().chain(other.keys()).collect();
            names.into_iter().find_map(|name| {
                let [one, other] = [one, other].map(|of| of.get(name).unwrap_or(&Value::Null));
                Some(format!(".{name}{}", apart(one, other)?))
            })
        }
        (Value::Array(one), Value::Array(other)) => {
            (0..one.len().max(other.len())).find_map(|at| {
                let [one, other] = [one, other].map(|of| of.get(at).unwrap_or(&Value::Null));
                Some(format!("[{at}]{}", apart(one, other)?))
            })
        }
        _ => (one != other).then(String::new),
    }
}
