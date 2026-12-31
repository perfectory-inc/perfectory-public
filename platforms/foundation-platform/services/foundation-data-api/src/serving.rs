//! What the service answers from: the serving files of the edition in service, on S3, and the closed list.
//!
//! A file is read block by block as its rows are asked for (`foundation_serving_files`). In memory lie the edition's
//! lists and its small tables, which change together, and the closed list, which changes without them. Both are looked
//! at every quarter of a minute; one that cannot be read leaves what was read last.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use arrow_array::cast::AsArray as _;
use arrow_array::types::Float64Type;
use arrow_array::{Float64Array, RecordBatch};
use axum::http::HeaderValue;
use bytes::Bytes;
use foundation_outbox::object_storage::{R2ObjectStorage, WorkStoreSettings};
use foundation_serving_files::read::tiles::Maps;
use foundation_serving_files::read::{Files, Keys, Served, Store};
use foundation_serving_files::shape::{texts, Fact, Name, KEY};
use serde_json::value::RawValue;
use tokio::sync::watch;

use crate::{closed::Closed, complexes::Complexes};

pub mod shelf;
#[cfg(test)]
mod tests;

/// Each parcel's document, by the 동 it was born in and its own id.
pub const PARCEL: &str = "parcel";
/// What the sources asked every day say of a parcel, by the same key.
pub const PARCEL_DAILY: &str = "parcel-daily";
/// The parcel each id names, the merged ones too.
pub const PARCEL_ID: &str = "parcel-id";
/// The parcel each number (PNU) names, today's and earlier ones.
pub const PARCEL_NUMBER: &str = "parcel-number";
/// The units of the buildings on each parcel, by the parcels' key.
pub const UNIT: &str = "unit";
/// The official prices of the units in each building on a parcel, by the parcel's key and then the building's number in
/// the register; under the parcel's key alone, of the units no building is known for.
pub const UNIT_PRICE: &str = "unit-price";
/// Each industrial complex, by its id: its line in the list, and the whole.
pub const COMPLEX: &str = "complex";
/// The names of the regions in force, by code.
pub const REGION: &str = "region";
/// The other codes the same 동 is under, by code.
pub const OTHER_CODE: &str = "other-code";
/// The edges of the industrial complexes' boundaries, by the complex's id.
const COMPLEX_EDGE: &str = "complex-edge";

/// Every dataset an edition must have for the service to answer from it.
pub const DATASETS: &[&str] = &[
    PARCEL,
    PARCEL_DAILY,
    PARCEL_ID,
    PARCEL_NUMBER,
    UNIT,
    UNIT_PRICE,
    COMPLEX,
    REGION,
    OTHER_CODE,
    COMPLEX_EDGE,
];

/// How often the edition and the closed list are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(15);

/// How many bytes of the files' keys and indexes are kept. A parcel whose file is among them takes one read less.
// The made-up nation has a hundredth of the lands.
const KEPT_BYTES: u64 = 128 * 1024 * 1024 / 100;

/// How many bytes of the maps' directories are kept. A tile whose directory is among them takes one read.
// And a twentieth of the tiles.
const KEPT_DIRECTORIES: u64 = 32 * 1024 * 1024 / 20;

/// The work store's bucket.
#[derive(Clone, Debug)]
pub struct Bucket(R2ObjectStorage);

impl Bucket {
    /// The bucket `settings` name.
    ///
    /// # Errors
    ///
    /// The environment's key namespace is unusable.
    pub async fn open(settings: &WorkStoreSettings) -> anyhow::Result<Self> {
        let store = R2ObjectStorage::work_store(settings).await?;
        Ok(Self(store.asked_once()))
    }
}

impl Store for Bucket {
    async fn read(&self, key: &str, range: Option<Range<u64>>) -> anyhow::Result<Bytes> {
        let bytes = match range {
            Some(Range { start, end }) => self.0.get_object_range(key, start, end - 1).await?,
            None => self.0.get_object_bytes(key).await?,
        };
        Ok(bytes.into())
    }
}

/// One edition, open.
#[derive(Debug)]
pub struct Open {
    served: Served,
    /// Its name, as a header says it.
    pub named: HeaderValue,
    /// The industrial complexes' boundaries.
    pub complexes: Complexes,
    /// The lines of the list of industrial complexes, as its answer has them.
    pub listed_complexes: Box<RawValue>,
    regions: HashMap<String, String>,
    other_codes: HashMap<String, Vec<String>>,
}

impl Open {
    async fn of(files: &Files<Bucket>, served: Served) -> anyhow::Result<Self> {
        let whole = |dataset, columns| files.rows(&served, dataset, vec![Keys::All], columns);
        let (region_rows, code_rows, edge_rows, complex_rows) = tokio::try_join!(
            whole(REGION, &[KEY, "name"]),
            whole(OTHER_CODE, &[KEY, "code"]),
            whole(COMPLEX_EDGE, &[KEY, "name", "x1", "y1", "x2", "y2"]),
            whole(COMPLEX, &["summary"]),
        )?;
        let mut regions = HashMap::new();
        for rows in &region_rows {
            for (code, name) in texts(rows, KEY)?.iter().zip(texts(rows, "name")?) {
                regions.extend(
                    code.zip(name)
                        .map(|(code, name)| (code.to_owned(), name.to_owned())),
                );
            }
        }
        let mut other_codes: HashMap<String, Vec<String>> = HashMap::new();
        for rows in &code_rows {
            for (code, other) in texts(rows, KEY)?.iter().zip(texts(rows, "code")?) {
                let (Some(code), Some(other)) = (code, other) else {
                    continue;
                };
                other_codes
                    .entry(code.to_owned())
                    .or_default()
                    .push(other.to_owned());
            }
        }
        let mut complexes = Complexes::default();
        for rows in &edge_rows {
            let (ids, names) = (texts(rows, KEY)?, texts(rows, "name")?);
            let ends = [
                numbers(rows, "x1")?,
                numbers(rows, "y1")?,
                numbers(rows, "x2")?,
                numbers(rows, "y2")?,
            ];
            for row in 0..rows.num_rows() {
                complexes.add(
                    ids.value(row),
                    names.value(row),
                    ends.map(|end| end.value(row)),
                );
            }
        }
        Ok(Self {
            named: HeaderValue::from_str(&served.edition.edition)?,
            served,
            complexes,
            listed_complexes: listed(&column(&complex_rows, "summary")?)?.context("no complex")?,
            regions,
            other_codes,
        })
    }

    /// The whole name of the region in force `code`.
    #[must_use]
    pub fn region(&self, code: &str) -> Option<&str> {
        self.regions.get(code).map(String::as_str)
    }

    /// The other codes the 동 `code` is under.
    #[must_use]
    pub fn other_codes(&self, code: &str) -> &[String] {
        self.other_codes.get(code).map_or(&[], Vec::as_slice)
    }
}

/// The texts a column has in all of these rows.
///
/// # Errors
///
/// The rows have no such column of texts.
pub fn column<'a>(batches: &'a [RecordBatch], column: &str) -> anyhow::Result<Vec<&'a str>> {
    let mut all = Vec::new();
    for rows in batches {
        all.extend(texts(rows, column)?.iter().flatten());
    }
    Ok(all)
}

/// These JSON texts as one array; none when there is none of them.
///
/// # Errors
///
/// One is no JSON.
pub fn listed(texts: &[&str]) -> anyhow::Result<Option<Box<RawValue>>> {
    let mut array = String::new();
    for text in texts {
        array.push(if array.is_empty() { '[' } else { ',' });
        array.push_str(text);
    }
    if array.is_empty() {
        return Ok(None);
    }
    array.push(']');
    Ok(Some(RawValue::from_string(array)?))
}

fn numbers<'a>(rows: &'a RecordBatch, column: &str) -> anyhow::Result<&'a Float64Array> {
    rows.column_by_name(column)
        .and_then(|column| column.as_primitive_opt::<Float64Type>())
        .with_context(|| format!("no numbers {column}"))
}

/// An edition and a closed list, as a request finds them.
#[derive(Clone, Debug)]
struct Now {
    open: Arc<Open>,
    closed: Arc<Closed>,
}

/// The service's one way to what it answers from.
#[derive(Clone, Debug)]
pub struct Serving {
    files: Arc<Files<Bucket>>,
    maps: Arc<Maps<Bucket>>,
    now: watch::Receiver<Option<Now>>,
}

impl Serving {
    /// What a request reads from its start to its end; none until an edition and the closed list were read.
    #[must_use]
    pub fn reading(&self) -> Option<Reading> {
        let now = self.now.borrow().clone()?;
        Some(Reading {
            files: Arc::clone(&self.files),
            now,
        })
    }

    /// The maps, each tile of the list its address names.
    #[must_use]
    pub fn maps(&self) -> &Maps<Bucket> {
        &self.maps
    }
}

/// One edition and one closed list. No answer is made of two.
#[derive(Debug)]
pub struct Reading {
    files: Arc<Files<Bucket>>,
    now: Now,
}

impl Reading {
    /// The edition's name.
    #[must_use]
    pub fn edition(&self) -> &str {
        &self.now.open.served.edition.edition
    }

    /// The name of the list it has of a dataset, of a map too.
    #[must_use]
    pub fn list_named(&self, dataset: &str) -> Option<&Name> {
        let datasets = &self.now.open.served.edition.datasets;
        datasets.get(dataset).map(|named| &named.list)
    }

    /// What of the edition lies in memory.
    #[must_use]
    pub fn open(&self) -> &Open {
        &self.now.open
    }

    /// What is not shown now.
    #[must_use]
    pub fn closed(&self) -> &Closed {
        &self.now.closed
    }

    /// Where the sections that the files of `datasets` hold come from, by their names.
    ///
    /// # Errors
    ///
    /// One is no dataset of the service.
    pub fn facts(&self, datasets: &[&str]) -> anyhow::Result<BTreeMap<&str, &Fact>> {
        let mut facts = BTreeMap::new();
        for dataset in datasets {
            let list = self.now.open.served.list(dataset)?;
            facts.extend(
                list.facts()
                    .iter()
                    .map(|(name, fact)| (name.as_str(), fact)),
            );
        }
        Ok(facts)
    }

    /// The rows `wanted` of a dataset, in key order.
    ///
    /// # Errors
    ///
    /// A file cannot be read.
    pub async fn rows(
        &self,
        dataset: &str,
        wanted: Vec<Keys>,
        columns: &[&str],
    ) -> anyhow::Result<Vec<RecordBatch>> {
        self.files
            .rows(&self.now.open.served, dataset, wanted, columns)
            .await
    }

    /// The text `column` has in the one row of `key`.
    ///
    /// # Errors
    ///
    /// A file cannot be read.
    pub async fn text(
        &self,
        dataset: &str,
        key: &str,
        column: &str,
    ) -> anyhow::Result<Option<String>> {
        let rows = self
            .rows(dataset, vec![Keys::One(key.to_owned())], &[column])
            .await?;
        let Some(rows) = rows.iter().find(|rows| rows.num_rows() > 0) else {
            return Ok(None);
        };
        Ok(Some(texts(rows, column)?.value(0).to_owned()))
    }

    /// [`text`](Self::text) that is JSON.
    ///
    /// # Errors
    ///
    /// A file cannot be read, or the text is no JSON.
    pub async fn json(
        &self,
        dataset: &str,
        key: &str,
        column: &str,
    ) -> anyhow::Result<Option<Box<RawValue>>> {
        let text = self.text(dataset, key, column).await?;
        Ok(text.map(RawValue::from_string).transpose()?)
    }
}

/// What keeps a [`Serving`] on the edition in service.
#[derive(Debug)]
pub struct Keeper {
    files: Arc<Files<Bucket>>,
    closed_key: String,
    now: watch::Sender<Option<Now>>,
}

impl Keeper {
    /// One of the files in `bucket`, whose closed list is the object `closed_key`, and the service it keeps. That answers
    /// nothing before the first [`look`](Self::look).
    #[must_use]
    pub fn new(bucket: Bucket, closed_key: String) -> (Self, Serving) {
        let maps = Arc::new(Maps::new(bucket.clone(), KEPT_DIRECTORIES));
        let files = Arc::new(Files::new(bucket, DATASETS, KEPT_BYTES));
        let (sender, now) = watch::channel(None);
        let keeper = Self {
            files: Arc::clone(&files),
            closed_key,
            now: sender,
        };
        (keeper, Serving { files, maps, now })
    }

    /// Looks for as long as the service runs.
    pub async fn keep(self) {
        let mut looks = tokio::time::interval(LOOK_EVERY);
        looks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            looks.tick().await;
            self.look().await;
        }
    }

    /// Reads the closed list and the edition in service, and answers from them from the next request on.
    pub async fn look(&self) {
        let held = self.now.borrow().clone();
        let (closed, open) = tokio::join!(
            self.closed(),
            self.open(held.as_ref().map(|held| &*held.open))
        );
        let told = |error: anyhow::Error| {
            tracing::warn!(error = format!("{error:#}"), "what was read last stays");
        };
        let closed = closed.map_err(told).ok().map(Arc::new);
        let open = open.map_err(told).ok().flatten().map(Arc::new);
        let closed = closed.or_else(|| held.as_ref().map(|held| Arc::clone(&held.closed)));
        let open = open.or_else(|| held.map(|held| held.open));
        if let Some((open, closed)) = open.zip(closed) {
            self.now.send_replace(Some(Now { open, closed }));
        }
    }

    async fn closed(&self) -> anyhow::Result<Closed> {
        Closed::read(&self.files.whole(&self.closed_key).await?)
    }

    async fn open(&self, held: Option<&Open>) -> anyhow::Result<Option<Open>> {
        let Some(served) = self
            .files
            .edition_after(held.map(|held| &held.served))
            .await?
        else {
            return Ok(None);
        };
        let open = Open::of(&self.files, served).await?;
        tracing::info!(edition = %open.served.edition.edition, "an edition is open");
        Ok(Some(open))
    }
}
