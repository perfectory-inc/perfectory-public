//! What the service answers from: the serving files of the edition in service, on S3, and the closed list.
//!
//! A file is read block by block as its rows are asked for (`foundation_serving_files`). In memory lie the edition's
//! lists and its small tables, which change together, and the closed list, which changes without them. Both are looked
//! at every quarter of a minute; one that cannot be read leaves what was read last.
//!
//! The edition being built is opened beside the one in service for the run that asks for it, and comes into service as it
//! is open.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use arrow_array::cast::AsArray as _;
use arrow_array::{ArrowPrimitiveType, BooleanArray, PrimitiveArray, RecordBatch};
use axum::http::HeaderValue;
use bytes::Bytes;
use foundation_outbox::object_storage::{R2ObjectStorage, WorkStoreSettings};
use foundation_outbox::PublishError;
pub use foundation_serving_files::datasets::{
    COMPLEX, COMPLEX_DEAL, COMPLEX_EDGE, COMPLEX_REGION, DEAL, DEAL_CELL, DEAL_REGIONS, FACILITY,
    FACTORY_POINTS, FACTORY_REGION, HIGHWAY_ACCESS, OTHER_CODE, PARCEL, PARCEL_DAILY, PARCEL_ID,
    PARCEL_NUMBER, REGION, REGION_MOVE, ROAD_ADDRESS, STORE, UNIT, UNIT_PRICE,
};
use foundation_serving_files::read::tiles::Maps;
use foundation_serving_files::read::{Files, Keys, Served, Store};
use foundation_serving_files::shape::{file_key, texts, Edition, Fact, List, Name};
use serde_json::value::RawValue;
use tokio::sync::watch;

use crate::{
    closed::Closed,
    complexes::{Complexes, Lines},
    industries::FactoryRegions,
    nearby::Surroundings,
    regions::Regions,
};

#[cfg(test)]
pub mod shelf;
#[cfg(test)]
mod tests;

/// Every dataset the service answers from. An edition must have those that lie in memory; what is asked of another it
/// has none of is refused.
pub const DATASETS: &[&str] = &[
    PARCEL,
    PARCEL_DAILY,
    PARCEL_ID,
    PARCEL_NUMBER,
    UNIT,
    UNIT_PRICE,
    COMPLEX,
    REGION,
    REGION_MOVE,
    OTHER_CODE,
    COMPLEX_EDGE,
    COMPLEX_REGION,
    FACILITY,
    HIGHWAY_ACCESS,
    STORE,
    FACTORY_REGION,
    FACTORY_POINTS,
    ROAD_ADDRESS,
    DEAL,
    COMPLEX_DEAL,
    DEAL_CELL,
    DEAL_REGIONS,
];

/// How often the edition and the closed list are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(15);

/// How many bytes of the files' keys and indexes are kept. A parcel whose file is among them takes one read less.
const KEPT_BYTES: u64 = 128 * 1024 * 1024;

/// How many bytes of the maps' directories are kept. A tile whose directory is among them takes one read.
const KEPT_DIRECTORIES: u64 = 32 * 1024 * 1024;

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

/// A dataset, and the columns taken of it.
pub type Of = (&'static str, &'static [&'static str]);

/// A table small enough to lie in memory whole, made of `N` datasets when an edition is opened.
pub trait Table<const N: usize>: Sized {
    /// Those datasets.
    const OF: [Of; N];

    /// The table of all their rows.
    ///
    /// # Errors
    ///
    /// The rows lack a column.
    fn of(rows: [Vec<RecordBatch>; N]) -> anyhow::Result<Self>;
}

/// One edition, open.
#[derive(Debug)]
pub struct Open {
    served: Served,
    /// Its name, as a header says it.
    pub named: HeaderValue,
    /// The 법정동.
    pub regions: Arc<Regions>,
    /// The industrial complexes' boundaries.
    pub complexes: Arc<Complexes>,
    /// The list of industrial complexes.
    pub complex_lines: Arc<Lines>,
    /// What may be near a parcel.
    pub surroundings: Arc<Surroundings>,
    /// The factories the map cannot tell the industry or the place of.
    pub factory_regions: Arc<FactoryRegions>,
}

impl Open {
    async fn of(
        files: &Files<Bucket>,
        served: Served,
        held: &[&Arc<Self>],
    ) -> anyhow::Result<Self> {
        let (regions, complexes, complex_lines, surroundings, factory_regions) = tokio::try_join!(
            table(files, &served, held, |open| &open.regions),
            table(files, &served, held, |open| &open.complexes),
            table(files, &served, held, |open| &open.complex_lines),
            table(files, &served, held, |open| &open.surroundings),
            table(files, &served, held, |open| &open.factory_regions),
        )?;
        Ok(Self {
            named: HeaderValue::from_str(&served.edition.edition)?,
            served,
            regions,
            complexes,
            complex_lines,
            surroundings,
            factory_regions,
        })
    }
}

/// A table of the edition `served`: that of one of those `held`, when both have the same files of it.
async fn table<T: Table<N>, const N: usize>(
    files: &Files<Bucket>,
    served: &Served,
    held: &[&Arc<Open>],
    of: impl Fn(&Open) -> &Arc<T>,
) -> anyhow::Result<Arc<T>> {
    let now = &served.edition.datasets;
    let same = held.iter().find(|held| {
        let then = &held.served.edition.datasets;
        T::OF.iter().all(|(of, _)| then.get(*of) == now.get(*of))
    });
    if let Some(held) = same {
        return Ok(Arc::clone(of(held)));
    }
    let mut rows = [const { Vec::new() }; N];
    for (rows, (dataset, columns)) in rows.iter_mut().zip(T::OF) {
        *rows = files
            .rows(served, dataset, vec![Keys::All], columns)
            .await?;
    }
    Ok(Arc::new(T::of(rows)?))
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

/// The numbers of a column.
///
/// # Errors
///
/// The rows have no such column of such numbers.
pub fn numbers<'a, T: ArrowPrimitiveType>(
    rows: &'a RecordBatch,
    column: &str,
) -> anyhow::Result<&'a PrimitiveArray<T>> {
    rows.column_by_name(column)
        .and_then(|column| column.as_primitive_opt())
        .with_context(|| format!("no numbers {column}"))
}

/// The truths of a column.
///
/// # Errors
///
/// The rows have no such column of truths.
pub fn truths<'a>(rows: &'a RecordBatch, column: &str) -> anyhow::Result<&'a BooleanArray> {
    rows.column_by_name(column)
        .and_then(|column| column.as_boolean_opt())
        .with_context(|| format!("no truths {column}"))
}

/// What was read last, as a request finds it.
#[derive(Clone, Debug, Default)]
struct Now {
    /// The edition in service.
    open: Option<Arc<Open>>,
    /// The one being built, if a run asked for it.
    coming: Option<Arc<Open>>,
    closed: Option<Arc<Closed>>,
}

/// The service's one way to what it answers from.
#[derive(Clone, Debug)]
pub struct Serving {
    files: Arc<Files<Bucket>>,
    maps: Arc<Maps<Bucket>>,
    now: watch::Receiver<Now>,
    /// The state that was asked for last of those no open edition is in.
    wanted: watch::Sender<Option<String>>,
}

impl Serving {
    /// What a request reads from its start to its end; none until an edition and the closed list were read.
    #[must_use]
    pub fn reading(&self) -> Option<Reading> {
        let now = self.now.borrow().clone();
        self.of(now.open, now.closed)
    }

    /// The same of the edition in this `state`, in service or not yet. None while it is not open, which the next look sees
    /// to if it is the one being built.
    #[must_use]
    pub fn reading_in(&self, state: &str) -> Option<Reading> {
        let now = self.now.borrow().clone();
        let mut both = [now.open, now.coming].into_iter().flatten();
        let open = both.find(|open| open.served.edition.state() == state);
        if open.is_none() {
            self.wanted.send_replace(Some(state.to_owned()));
        }
        self.of(open, now.closed)
    }

    fn of(&self, open: Option<Arc<Open>>, closed: Option<Arc<Closed>>) -> Option<Reading> {
        let (open, closed) = open.zip(closed)?;
        Some(Reading {
            files: Arc::clone(&self.files),
            open,
            closed,
        })
    }

    /// The maps, each tile of the list its address names.
    #[must_use]
    pub fn maps(&self) -> &Maps<Bucket> {
        &self.maps
    }

    /// The whole file `name` of a dataset, in whichever edition it is or was; none when there is none.
    ///
    /// # Errors
    ///
    /// It cannot be read.
    pub async fn file(&self, dataset: &str, name: &Name) -> anyhow::Result<Option<Bytes>> {
        match self.files.whole(&file_key(dataset, name)).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) => match error.downcast_ref() {
                Some(PublishError::ObjectNotFound { .. }) => Ok(None),
                _ => Err(error),
            },
        }
    }
}

/// One edition and one closed list. No answer is made of two.
#[derive(Clone, Debug)]
pub struct Reading {
    files: Arc<Files<Bucket>>,
    open: Arc<Open>,
    closed: Arc<Closed>,
}

impl Reading {
    /// The edition's name.
    #[must_use]
    pub fn edition(&self) -> &str {
        &self.open.served.edition.edition
    }

    /// Whether the edition has this dataset: the first comes into service before every lane has run.
    #[must_use]
    pub fn has(&self, dataset: &str) -> bool {
        self.open.served.list(dataset).is_ok()
    }

    /// The name of the list it has of a dataset, of a map too.
    #[must_use]
    pub fn list_named(&self, dataset: &str) -> Option<&Name> {
        let datasets = &self.open.served.edition.datasets;
        datasets.get(dataset).map(|named| &named.list)
    }

    /// What of the edition lies in memory.
    #[must_use]
    pub fn open(&self) -> &Open {
        &self.open
    }

    /// What is not shown now.
    #[must_use]
    pub fn closed(&self) -> &Closed {
        &self.closed
    }

    /// Where the sections that the edition's files of `datasets` hold come from, by their names.
    #[must_use]
    pub fn facts(&self, datasets: &[&str]) -> BTreeMap<&str, &Fact> {
        let lists = datasets.iter();
        let lists = lists.filter_map(|dataset| self.open.served.list(dataset).ok());
        let facts = lists.flat_map(List::facts);
        facts.map(|(name, fact)| (name.as_str(), fact)).collect()
    }

    /// The name of the whole file under `key` in a dataset of such files.
    ///
    /// # Errors
    ///
    /// The edition has none.
    pub fn file(&self, dataset: &str, key: &str) -> anyhow::Result<&Name> {
        let line = self.open.served.file(dataset, key)?;
        let line = line.with_context(|| format!("{dataset} has no file {key}"))?;
        Ok(&line.name)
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
            .rows(&self.open.served, dataset, wanted, columns)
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
    /// Another reader than the service's: nobody waits for an edition to be opened, and its tables are read whole.
    files: Files<Bucket>,
    closed_key: String,
    now: watch::Sender<Now>,
    wanted: watch::Receiver<Option<String>>,
}

impl Keeper {
    /// One of the files in `bucket`, whose closed list is the object `closed_key`, and the service it keeps. That answers
    /// nothing before the first [`look`](Self::look).
    #[must_use]
    pub fn new(bucket: Bucket, closed_key: String) -> (Self, Serving) {
        let maps = Arc::new(Maps::new(bucket.clone(), KEPT_DIRECTORIES));
        let files = Files::new(bucket.clone(), DATASETS, 0).patient();
        let (sender, now) = watch::channel(Now::default());
        let (asked, wanted) = watch::channel(None);
        let keeper = Self {
            files,
            closed_key,
            now: sender,
            wanted,
        };
        let serving = Serving {
            files: Arc::new(Files::new(bucket, DATASETS, KEPT_BYTES)),
            maps,
            now,
            wanted: asked,
        };
        (keeper, serving)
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

    /// Reads the closed list and which editions there are, and answers from them from the next request on.
    pub async fn look(&self) {
        let mut now = self.now.borrow().clone();
        let (closed, pointer) = tokio::join!(self.closed(), self.files.pointer());
        now.closed = read(closed).map(Arc::new).or(now.closed);
        if let Some(pointer) = read(pointer) {
            let wanted = self.wanted.borrow().clone();
            let coming = pointer.coming();
            let coming = coming.filter(|coming| Some(coming.state()) == wanted);
            // The pointer names no edition until the first is there whole.
            let served = Some(pointer.edition).filter(|served| !served.edition.is_empty());
            let (open, coming) = tokio::join!(self.open(served, &now), self.open(coming, &now));
            now.open = read(open).flatten().or(now.open);
            now.coming = read(coming).flatten();
        }
        self.now.send_replace(now);
    }

    async fn closed(&self) -> anyhow::Result<Closed> {
        Closed::read(&self.files.whole(&self.closed_key).await?)
    }

    /// This edition, open: as it is held, or read but for what those held have of it.
    async fn open(
        &self,
        edition: Option<Edition>,
        held: &Now,
    ) -> anyhow::Result<Option<Arc<Open>>> {
        let Some(edition) = edition else {
            return Ok(None);
        };
        let held: Vec<&Arc<Open>> = [&held.open, &held.coming].into_iter().flatten().collect();
        if let Some(open) = held.iter().find(|open| open.served.edition == edition) {
            return Ok(Some(Arc::clone(open)));
        }
        let lists: Vec<&Served> = held.iter().map(|open| &open.served).collect();
        let served = self.files.open_edition(edition, &lists).await?;
        let open = Open::of(&self.files, served, &held).await?;
        tracing::info!(edition = %open.served.edition.edition, "an edition is open");
        Ok(Some(Arc::new(open)))
    }
}

/// What was read; none, and a line in the log, when it could not be.
fn read<T>(result: anyhow::Result<T>) -> Option<T> {
    let told = |error: anyhow::Error| {
        tracing::warn!(error = format!("{error:#}"), "what was read last stays");
    };
    result.map_err(told).ok()
}
