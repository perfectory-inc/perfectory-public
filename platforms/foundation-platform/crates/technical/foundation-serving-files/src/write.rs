//! Writing by key: the rows a run gives are put where their keys lie, then the list, then the pointer.
//!
//! The keys alone say which rows lie in a file, so a dataset changed many times is the one built at once of its last
//! rows, and a file that comes out as it was keeps the name it has. Nothing is written over but the pointer: a reader
//! sees the rows of before or of after, and a run that fails leaves what nobody names.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::future::Future;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;

use anyhow::{anyhow, bail, ensure, Context as _};
use arrow_array::cast::AsArray as _;
use arrow_array::types::{Float64Type, Int64Type};
use arrow_array::{Array as _, ArrayRef, BooleanArray, RecordBatch, StringArray};
use arrow_select::concat::concat_batches;
use bytes::Bytes;
use chrono::Utc;
use futures_util::future::try_join_all;
use futures_util::stream::{self, StreamExt as _, TryStreamExt as _};
use parquet::arrow::arrow_reader::{ParquetRecordBatchReader, ParquetRecordBatchReaderBuilder};
use serde_json::value::RawValue;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc;
use tokio::task::spawn_blocking;

use crate::check::{self, Checked};
use crate::customer::{self, Asked, Service};
use crate::datasets::PARCEL_NUMBER;
use crate::read::{self, Files};
use crate::shape::{
    file_key, file_of, files_of, is_run, list_key, texts, Built, Document, Edition, FileLine, List,
    Name, Pointer, Sample, Section, DOCUMENT, EDITION_KEY, KEY, PLACE, SCHEMA_VERSION,
};

pub mod clear;
#[cfg(test)]
mod tests;
mod tiles;

pub use tiles::{archive_key, Baked, Squares};

/// How many 동 are read, merged and put at a time.
const TOWNS_AT_ONCE: usize = 8;

/// How many rows of a part are read at a time.
const ROWS_AT_ONCE: usize = 1_024;

/// How often a run may find that another moved the pointer first. Each time that other one is done.
const TRIES: usize = 100;

/// A 동's documents lie together, and who asks for one reads a few of its neighbours with it.
const DOCUMENTS: Cut = Cut {
    group: 10,
    rows_a_block: 16,
};

/// How many rows of a section stay in the list as they were given: of the 시도 read last all of them, of each other one an
/// even share.
const SAMPLES: usize = 100;

/// How much of the files a comparison keeps, of which the next ones ask again.
const KEPT_BYTES: u64 = 64 << 20;

/// What stands for the 시도 of rows that none parts.
const NATION: &str = "00";

/// Where the writer puts what it makes, and finds what is there: S3 for a lane, memory for a test.
pub trait Store: read::Store {
    /// Puts a file or a list, which is named by its own content and run: one that lies there already is the same.
    fn put(&self, key: &str, bytes: Bytes) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// [`put`](Self::put) of what lies on the disk, which may be more than the memory holds.
    fn put_file(&self, key: &str, path: &Path) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// The bytes and the version of the pointer, which lies at [`EDITION_KEY`]; none when there is none yet.
    fn pointer(&self) -> impl Future<Output = anyhow::Result<Option<(Bytes, String)>>> + Send;

    /// Puts the pointer over the version `held`, or where there is none. Whether it did: another may have since.
    fn move_pointer(
        &self,
        bytes: Bytes,
        held: Option<&str>,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;
}

/// One run's way to the serving files.
#[derive(Debug)]
pub struct Writer<S> {
    store: S,
    run: String,
}

/// What a dataset holds in an edition, as a run finds it.
#[derive(Clone, Debug)]
pub struct Held {
    edition: String,
    dataset: String,
    name: Option<Name>,
    list: Arc<List>,
    pointer: Pointer,
    version: Option<String>,
}

/// What a run says of one section for the places of one 시도.
#[derive(Clone, Debug)]
pub struct Part {
    /// The section's name.
    pub section: String,
    /// All of its rows, not those that changed alone: a place that is not among them has it no more.
    pub whole: bool,
    /// A Parquet file of `key`, `value` and `other_source` in the order of the keys, a row for each place. No `value` is a
    /// place that has it no more. A row speaks for every document whose key begins with its own: where a land has one of
    /// each of its buildings, the land's row and those after it are all there is of them. Of
    /// [whole files](Writer::files), the folder they lie in.
    pub rows: PathBuf,
    /// What the rows were built from. How many places have the section is the writer's to say.
    pub built: Built,
    /// The fewest places that may have the section once the rows are in, 0 where nobody asks: what is given whole, or takes
    /// it from many, may be half a source.
    pub least: u64,
}

/// Why a run's rows are refused whose section too few places would have: the others of the run may be put without it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooFew {
    /// The section.
    pub section: String,
    /// The 시도 its rows are of.
    pub sido: String,
    /// How many places would have it.
    pub places: u64,
    /// The fewest that [may](Part::least).
    pub least: u64,
}

impl std::fmt::Display for TooFew {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} of {} would be left to {} places, and {} are the fewest that may have it",
            self.section, self.sido, self.places, self.least
        )
    }
}

impl std::error::Error for TooFew {}

/// How a dataset is cut into files.
#[derive(Clone, Copy, Debug)]
pub struct Cut {
    /// Rows whose keys begin with the same characters, this many, lie in one file.
    pub group: usize,
    /// How many rows a question reads at least.
    pub rows_a_block: usize,
}

/// What a run did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// How many files it put.
    pub files: usize,
    /// Their bytes.
    pub bytes: u64,
    /// How many places have each section now.
    pub places: BTreeMap<String, u64>,
}

/// What an edition is to be when it comes into service.
#[derive(Clone, Copy, Debug)]
pub struct Release<'a> {
    /// Its name.
    pub edition: &'a str,
    /// The table whose versions the editions are of: the registry of the parcels.
    pub table: &'a str,
    /// The version this one is of.
    pub snapshot: i64,
    /// The datasets that no edition is without.
    pub datasets: &'a [&'a str],
    /// Those whose rows no customer can ask for: they are held against nothing.
    pub unasked: &'a [&'a str],
    /// It does not come into service: what is there of it is only looked at, be it one 시도.
    pub rehearsal: bool,
}

/// What came of asking for an edition to be put in service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Switched {
    /// It is now: what it was found to hold, and what customers were found to be told.
    Now(Checked, Asked),
    /// It would be, were it not a [rehearsal](Release::rehearsal).
    Rehearsed(Checked, Asked),
    /// It was before, and what customers are told.
    Already(Asked),
    /// Not all of it is there yet, or a person took something back and has not let it go.
    Waits(String),
}

impl Held {
    /// What a section of a 시도 was built from; none when it was not.
    #[must_use]
    pub fn built(&self, section: &str, sido: &str) -> Option<&Built> {
        self.list.facts().get(section)?.built.get(sido)
    }

    /// What each 시도 of a section was built from.
    pub fn every_built(&self, section: &str) -> impl Iterator<Item = (&str, &Built)> {
        let fact = self.list.facts().get(section);
        let built = fact.into_iter().flat_map(|fact| &fact.built);
        built.map(|(sido, built)| (sido.as_str(), built))
    }

    /// The files of the rows `work` is about, and what their sections were built from.
    fn share(&self, work: &Work) -> (Vec<&FileLine>, BTreeMap<&str, &Built>) {
        let facts = self.list.facts().iter();
        let built =
            facts.filter_map(|(name, fact)| Some((name.as_str(), fact.built.get(work.region())?)));
        (work.files_in(&self.list), built.collect())
    }
}

impl<S: Store> Writer<S> {
    /// The way of the run called `run`, by a name of letters and digits that no other run has.
    #[must_use]
    pub fn new(store: S, run: impl Into<String>) -> Self {
        Self {
            store,
            run: run.into(),
        }
    }

    /// The name of the edition in service, for what is of no edition's parcels; empty while there is none.
    ///
    /// # Errors
    ///
    /// The pointer cannot be read.
    pub async fn in_service(&self) -> anyhow::Result<String> {
        Ok(self.pointer().await?.0.edition.edition)
    }

    /// What `dataset` holds in `edition`. One being built that has none of it yet holds what is in service: a run gives
    /// what changed since.
    ///
    /// # Errors
    ///
    /// The pointer or the list cannot be read, a person took the dataset back and has not let it go, or the run's name is
    /// none.
    pub async fn held(&self, edition: &str, dataset: &str) -> anyhow::Result<Held> {
        ensure!(is_run(&self.run), "no run is called {:?}", self.run);
        self.look(edition, dataset, None).await
    }

    /// Puts what `parts` say into the documents of the 시도 whose keys begin with `sido`. `sections` names every section
    /// a document of this dataset has: one that is not among them goes, and one no part tells of stays as it is.
    ///
    /// Is `held` of the edition in service, customers read it from then on; else once that edition is
    /// [put in service](Self::switch).
    ///
    /// # Errors
    ///
    /// A file is out of order, tells of a place twice, of one of another 시도 or of one that is not there; changes are
    /// given for a section that was never given whole; too few places would have one ([`TooFew`]);
    /// another run wrote the same section meanwhile, or put another edition in the place of this one; or the store fails.
    /// Then nothing changes for a reader.
    pub async fn documents(
        &self,
        held: &Held,
        sido: &str,
        sections: &BTreeMap<String, Section>,
        mut parts: Vec<Part>,
    ) -> anyhow::Result<Written> {
        // Whether a place is there is known before anything is said of it.
        parts.sort_by_key(|part| part.section != PLACE);
        let work = Work {
            under: sido.to_owned(),
            kind: Kind::Documents,
            sections: sections.clone(),
            parts,
        };
        self.write(held, work).await
    }

    /// Puts the rows of `part`, whatever their columns, in the place of all those whose keys begin with `under`.
    ///
    /// # Errors
    ///
    /// As of [`documents`](Self::documents), but that a key may have several rows; or the rows are not given whole.
    pub async fn rows(
        &self,
        held: &Held,
        under: &str,
        cut: Cut,
        section: &Section,
        part: Part,
    ) -> anyhow::Result<Written> {
        ensure!(part.whole, "plain rows are given whole");
        let work = Work {
            under: under.to_owned(),
            kind: Kind::Rows(cut),
            sections: BTreeMap::from([(part.section.clone(), section.clone())]),
            parts: vec![part],
        };
        self.write(held, work).await
    }

    /// Puts whole files, which the service hands on as they are: a finished answer, a cell of the map. In the folder that
    /// `part` names, each is called by its key; an empty one is a key that has none any more. They take the place of all
    /// those whose keys begin with `under` or, not given [whole](Part::whole), of those with their own keys.
    ///
    /// # Errors
    ///
    /// As of [`documents`](Self::documents); or something else than files lies in the folder.
    pub async fn files(
        &self,
        held: &Held,
        under: &str,
        section: &Section,
        part: Part,
    ) -> anyhow::Result<Written> {
        let work = Work {
            under: under.to_owned(),
            kind: Kind::Files,
            sections: BTreeMap::from([(part.section.clone(), section.clone())]),
            parts: vec![part],
        };
        self.write(held, work).await
    }

    /// Makes of the pointer what `change` says, for a step a person takes: [back to an edition](Pointer::back_to_edition)
    /// or [a list](Pointer::back_to_list), or [on again](Pointer::let_go). Whether it was not that already.
    ///
    /// # Errors
    ///
    /// `change` refuses, or the store fails.
    pub async fn turn(
        &self,
        change: impl Fn(Pointer) -> anyhow::Result<Pointer> + Send + Sync,
    ) -> anyhow::Result<bool> {
        for _ in 0..TRIES {
            let (now, version) = self.pointer().await?;
            let then = change(now.clone())?;
            if then == now {
                return Ok(false);
            }
            if self.move_to(&then, version.as_deref()).await? {
                return Ok(true);
            }
        }
        bail!("others moved the pointer {TRIES} times")
    }

    async fn pointer(&self) -> anyhow::Result<(Pointer, Option<String>)> {
        let Some((bytes, version)) = self.store.pointer().await? else {
            return Ok((Pointer::default(), None));
        };
        let pointer: Pointer = serde_json::from_slice(&bytes)
            .with_context(|| format!("{EDITION_KEY} is no pointer"))?;
        ensure!(
            pointer.edition.schema_version == SCHEMA_VERSION,
            "the pointer's shape is {}",
            pointer.edition.schema_version
        );
        Ok((pointer, Some(version)))
    }

    /// Whether the pointer is `pointer` now. It is not when it is no more the version `held`.
    async fn move_to(&self, pointer: &Pointer, held: Option<&str>) -> anyhow::Result<bool> {
        let text = serde_json::to_vec(pointer)?;
        self.store.move_pointer(text.into(), held).await
    }

    async fn list(&self, dataset: &str, name: &Name) -> anyhow::Result<List> {
        let key = list_key(dataset, name);
        let bytes = self.store.read(&key, None).await?;
        serde_json::from_slice(&bytes).with_context(|| format!("{key} is no list"))
    }

    /// What a dataset holds in an edition now. `seen` is what the same run found before.
    async fn look(
        &self,
        edition: &str,
        dataset: &str,
        seen: Option<&Held>,
    ) -> anyhow::Result<Held> {
        let (pointer, version) = self.pointer().await?;
        let same = seen.is_none_or(|seen| pointer.editions() == seen.pointer.editions());
        ensure!(
            same || pointer.names(edition),
            "another edition took the place of {edition} meanwhile"
        );
        ensure!(
            pointer.editions().0 != edition || !pointer.taken_back.contains(dataset),
            "a person took {dataset} back to a list of before: no run moves it until it is let go"
        );
        let name = pointer.list_of(edition, dataset).cloned();
        let list = match (&name, seen) {
            (None, _) => Arc::new(List::new(Vec::new(), BTreeMap::new())?),
            (Some(_), Some(seen)) if seen.name == name => Arc::clone(&seen.list),
            (Some(name), _) => Arc::new(self.list(dataset, name).await?),
        };
        Ok(Held {
            edition: edition.to_owned(),
            dataset: dataset.to_owned(),
            name,
            list,
            pointer,
            version,
        })
    }

    async fn write(&self, held: &Held, work: Work) -> anyhow::Result<Written> {
        work.check(held)?;
        let work = Arc::new(work);
        let mut on = held.clone();
        let mut made = self.make(&on, &work).await?;
        for _ in 0..TRIES {
            work.holds(&made.written)?;
            let now = self.look(&held.edition, &held.dataset, Some(&on)).await?;
            let list = made.over(&now.list, &work)?;
            if list.says_as(&now.list) {
                return Ok(made.written);
            }
            if now.share(&work) != on.share(&work) {
                // Another run wrote other sections of these places: these are put on top of its files.
                for part in &work.parts {
                    let (section, sido) = (&part.section, work.region());
                    ensure!(
                        now.built(section, sido) == held.built(section, sido),
                        "another run wrote {section} of {sido} meanwhile"
                    );
                }
                made = self.make(&now, &work).await?;
                on = now;
                continue;
            }
            if self.put_list(&now, &list).await? {
                return Ok(made.written);
            }
            on = now;
        }
        bail!("others moved the pointer {TRIES} times")
    }

    /// Puts `list` in the place of the one `now` holds. Whether it did: another run may have moved the pointer since.
    async fn put_list(&self, now: &Held, list: &List) -> anyhow::Result<bool> {
        let text = Bytes::from(serde_json::to_vec(list)?);
        let name = Name::of(&text, &self.run);
        self.store.put(&list_key(&now.dataset, &name), text).await?;
        let pointer = now.pointer.clone();
        let pointer = pointer.with(&now.edition, &now.dataset, name, Utc::now());
        self.move_to(&pointer, now.version.as_deref()).await
    }

    /// Makes the files of what `work` says on top of what the dataset holds, and puts those that are new.
    async fn make(&self, on: &Held, work: &Arc<Work>) -> anyhow::Result<Made> {
        let cut = match work.kind {
            Kind::Documents => DOCUMENTS,
            Kind::Rows(cut) => cut,
            Kind::Files => return self.whole_files(on, work).await,
        };
        let mut present: BTreeMap<String, Vec<FileLine>> = BTreeMap::new();
        for line in work.files_in(&on.list) {
            let town = cut.town_of(&line.first_key)?.to_owned();
            present.entry(town).or_default().push(line.clone());
        }
        let (kept, gone): (Vec<_>, Vec<_>) = on
            .share(work)
            .1
            .into_keys()
            .partition(|section| work.keeps(section));
        // Of what is given whole nothing stays that would have to be read, and 동 it does not tell of may have it.
        let reads = !kept.is_empty();
        let every = !gone.is_empty();
        let towns = if every {
            present.keys().cloned().collect()
        } else {
            Vec::new()
        };

        let (sender, receiver) = mpsc::channel(1);
        let shared = Arc::clone(work);
        let samples = Samples::new(work, &on.list, &self.run);
        let reader = spawn_blocking(move || shared.read(cut, towns, samples, &sender));
        let towns = stream::unfold(receiver, |mut receiver| async move {
            Some((receiver.recv().await?, receiver))
        });
        let done: Vec<Done> = towns
            .map(|town| {
                let lines = present.get(&town.start).cloned().unwrap_or_default();
                self.town(&on.dataset, work, cut, town, lines, reads)
            })
            .buffered(TOWNS_AT_ONCE)
            .try_collect()
            .await?;

        let mut made = Made {
            samples: reader.await??,
            ..Made::default()
        };
        let mut counts = Counts::new();
        for town in done {
            present.remove(&town.start);
            made.files.extend(town.files);
            made.written.files += town.written.files;
            made.written.bytes += town.written.bytes;
            for (section, (had, has)) in town.counts {
                let count = counts.entry(section).or_default();
                *count = (count.0 + had, count.1 + has);
            }
        }
        made.files.extend(present.into_values().flatten());
        for section in work.sections.keys() {
            let before = on.built(section, work.region());
            let part = work.parts.iter().find(|part| part.section == *section);
            let Some(built) = part.map(|part| &part.built).or(before) else {
                continue;
            };
            let (had, has) = counts.get(section).copied().unwrap_or_default();
            let places = match before {
                Some(before) if work.keeps(section) => (before.places + has).checked_sub(had),
                _ => Some(has),
            };
            let places = places
                .with_context(|| format!("more places have {section} than the list counts"))?;
            made.written.places.insert(section.clone(), places);
            let built = Built {
                places,
                ..built.clone()
            };
            made.built.insert(section.clone(), built);
        }
        Ok(made)
    }

    /// Makes one 동's files and puts those that are new.
    async fn town(
        &self,
        dataset: &str,
        work: &Arc<Work>,
        cut: Cut,
        town: Town,
        lines: Vec<FileLine>,
        reads: bool,
    ) -> anyhow::Result<Done> {
        let read = lines.iter().filter(|_| reads).map(|line| async move {
            let key = file_key(dataset, &line.name);
            self.store.read(&key, None).await
        });
        let present = try_join_all(read).await?;
        let Town { start, given } = town;
        let (shared, run) = (Arc::clone(work), self.run.clone());
        let (made, counts) =
            spawn_blocking(move || shared.files(cut, &present, &given, &run)).await??;

        let mut done = Done {
            start,
            counts,
            ..Done::default()
        };
        let mut new = Vec::new();
        for (bytes, line) in made {
            let there = lines
                .iter()
                .find(|there| there.name.sha256 == line.name.sha256);
            if let Some(there) = there {
                done.files.push(there.clone());
                continue;
            }
            done.written.files += 1;
            done.written.bytes += line.bytes;
            new.push((file_key(dataset, &line.name), bytes));
            done.files.push(line);
        }
        let puts = new
            .iter()
            .map(|(key, bytes)| self.store.put(key, bytes.clone()));
        try_join_all(puts).await?;
        Ok(done)
    }

    /// Puts the whole files that are new.
    async fn whole_files(&self, on: &Held, work: &Work) -> anyhow::Result<Made> {
        let there = work.files_in(&on.list).into_iter();
        let there: BTreeMap<&str, &FileLine> =
            there.map(|line| (line.first_key.as_str(), line)).collect();
        let mut made = Made::default();
        for part in &work.parts {
            let mut lines = if part.whole {
                BTreeMap::new()
            } else {
                there.clone()
            };
            let (folder, under) = (part.rows.clone(), work.under.clone());
            let given = spawn_blocking(move || files_of_folder(&folder, &under)).await??;
            let given: Vec<(String, Option<FileLine>)> = stream::iter(given)
                .map(|(key, path)| {
                    let there = there.get(key.as_str()).copied();
                    self.whole_file(&on.dataset, there, key, path)
                })
                .buffered(TOWNS_AT_ONCE)
                .try_collect()
                .await?;
            for (key, line) in &given {
                let Some(line) = line else {
                    lines.remove(key.as_str());
                    continue;
                };
                if there.get(key.as_str()) != Some(&line) {
                    made.written.files += 1;
                    made.written.bytes += line.bytes;
                }
                lines.insert(key, line);
            }
            let places = u64::try_from(lines.len())?;
            made.files.extend(lines.into_values().cloned());
            let built = Built {
                places,
                ..part.built.clone()
            };
            made.written.places.insert(part.section.clone(), places);
            made.built.insert(part.section.clone(), built);
        }
        Ok(made)
    }

    /// The line of the file at `path`, which is put unless it is the one that is `there`; none of an empty one.
    async fn whole_file(
        &self,
        dataset: &str,
        there: Option<&FileLine>,
        key: String,
        path: PathBuf,
    ) -> anyhow::Result<(String, Option<FileLine>)> {
        let from = path.clone();
        let (sha256, bytes) = spawn_blocking(move || {
            let mut digest = Sha256::new();
            let bytes = std::io::copy(&mut File::open(from)?, &mut digest)?;
            anyhow::Ok((format!("{:x}", digest.finalize()), bytes))
        })
        .await??;
        if bytes == 0 {
            return Ok((key, None));
        }
        if let Some(there) = there.filter(|there| there.name.sha256 == sha256) {
            return Ok((key, Some(there.clone())));
        }
        let name = Name {
            sha256,
            run: self.run.clone(),
        };
        self.store
            .put_file(&file_key(dataset, &name), &path)
            .await?;
        let line = FileLine {
            first_key: key.clone(),
            last_key: key.clone(),
            name,
            bytes,
            tail_bytes: 0,
            made_of: String::new(),
        };
        Ok((key, Some(line)))
    }
}

impl<S: Store + Clone> Writer<S> {
    /// Puts the edition of a `release` in service, once all of it is there and the `service` tells of it what was given:
    /// from then on every answer is from it. Of one that is in service what it tells is looked at again. `standing` counts
    /// the parcels that stand in the registry, by the first two digits of their numbers, once that is what is left to know.
    ///
    /// # Errors
    ///
    /// Its files are not of the parcels the registry has, customers are told otherwise than lanes gave it, or the store or
    /// the service fails.
    pub async fn switch(
        &self,
        release: &Release<'_>,
        standing: impl Future<Output = anyhow::Result<BTreeMap<String, u64>>> + Send,
        service: &impl Service,
    ) -> anyhow::Result<Switched> {
        let files = Files::new(self.store.clone(), &check::DATASETS, KEPT_BYTES).patient();
        let mut standing = pin!(standing);
        let (mut counted, mut checked) = (None, None);
        for _ in 0..TRIES {
            let (now, version) = self.pointer().await?;
            let in_service = now.edition.edition == release.edition;
            if !in_service && !now.taken_back.is_empty() {
                let why = format!("a person took back {:?}", now.taken_back);
                return Ok(Switched::Waits(why));
            }
            let then = if in_service {
                Some(now.edition.clone())
            } else {
                now.coming().filter(|of| of.edition == release.edition)
            };
            let Some(then) = then else {
                let why = format!("nothing of edition {} is there", release.edition);
                return Ok(Switched::Waits(why));
            };
            let lists = self.lists(&then).await?;
            if !in_service {
                let behind = behind(&lists, release);
                if !behind.is_empty() {
                    let why = format!("not there of this release: {}", behind.join(", "));
                    return Ok(Switched::Waits(why));
                }
            }
            let state = then.state();
            if !service.opens(&state).await? {
                let why = format!("the service has not opened edition {}", release.edition);
                return Ok(Switched::Waits(why));
            }
            if !in_service {
                // Lanes go on while the files are read. What of the parcels moved since is read again.
                let list =
                    |of: &Edition, dataset: &str| Some(of.datasets.get(dataset)?.list.clone());
                let read = (
                    check::DATASETS.map(|dataset| list(&then, dataset)),
                    list(&now.edition, PARCEL_NUMBER),
                );
                if checked.as_ref().is_none_or(|(of, _)| *of != read) {
                    let standing = if let Some(counted) = &counted {
                        counted
                    } else {
                        counted.insert(standing.as_mut().await?)
                    };
                    let found =
                        check::check(&files, &then, &now.edition, standing, release.rehearsal);
                    checked = Some((read, found.await?));
                    continue;
                }
            }
            let asked = customer::ask(service, &state, &lists, release.unasked).await;
            if asked.is_err() && self.pointer().await?.0 != now {
                // It was asked for as it was before another run went on.
                continue;
            }
            let asked = asked?;
            if in_service {
                return Ok(Switched::Already(asked));
            }
            let (_, found) = checked.clone().context("nothing was compared")?;
            if release.rehearsal {
                return Ok(Switched::Rehearsed(found, asked));
            }
            let then = now.switched(Utc::now());
            if self.move_to(&then, version.as_deref()).await? {
                return Ok(Switched::Now(found, asked));
            }
        }
        bail!("others moved the pointer {TRIES} times")
    }

    /// The list of each dataset of an edition.
    async fn lists(&self, edition: &Edition) -> anyhow::Result<BTreeMap<String, List>> {
        let mut lists = BTreeMap::new();
        for (dataset, of) in &edition.datasets {
            lists.insert(dataset.clone(), self.list(dataset, &of.list).await?);
        }
        Ok(lists)
    }
}

/// What of a `release` is not in the lists of its edition: datasets, and sections of a 시도 of another version.
fn behind(lists: &BTreeMap<String, List>, release: &Release<'_>) -> Vec<String> {
    let missing = release.datasets.iter();
    let missing = missing.filter(|dataset| !lists.contains_key(**dataset));
    let mut behind: Vec<String> = missing.map(|dataset| (*dataset).to_owned()).collect();
    for (dataset, list) in lists {
        for (section, fact) in list.facts() {
            let other = |built: &Built| {
                let at = built.tables.get(release.table);
                at.is_some_and(|at| *at != release.snapshot)
            };
            let of_others = fact.built.iter().filter(|(_, built)| other(built));
            behind.extend(of_others.map(|(sido, _)| format!("{dataset}/{section}/{sido}")));
        }
    }
    behind
}

/// The files in a folder by their names, which are their keys and begin with `under`.
fn files_of_folder(folder: &Path, under: &str) -> anyhow::Result<BTreeMap<String, PathBuf>> {
    let mut files = BTreeMap::new();
    let there =
        std::fs::read_dir(folder).with_context(|| format!("no folder {}", folder.display()))?;
    for file in there {
        let file = file?;
        let key = file.file_name().into_string();
        let key = key.map_err(|name| anyhow!("{} is no key", name.display()))?;
        ensure!(
            file.file_type()?.is_file() && key.starts_with(under),
            "{key} is no file whose key begins with {under}"
        );
        files.insert(key, file.path());
    }
    Ok(files)
}

/// What a run is to do to the rows under one start of their keys.
#[derive(Debug)]
struct Work {
    under: String,
    kind: Kind,
    sections: BTreeMap<String, Section>,
    parts: Vec<Part>,
}

/// What is given.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// What sections say, put into documents in which the others stay.
    Documents,
    /// Rows, put as they are into files cut like this.
    Rows(Cut),
    /// The files themselves.
    Files,
}

impl Cut {
    /// The start of a key that its file's rows share: a 동's code.
    fn town_of(self, key: &str) -> anyhow::Result<&str> {
        key.get(..self.group)
            .with_context(|| format!("the key {key} is too short"))
    }
}

/// The rows given for one 동, by the parts.
struct Town {
    start: String,
    given: Vec<Vec<RecordBatch>>,
}

/// How many documents had each section, and how many have it.
type Counts = BTreeMap<String, (u64, u64)>;

/// What became of one 동.
#[derive(Default)]
struct Done {
    start: String,
    files: Vec<FileLine>,
    written: Written,
    counts: Counts,
}

/// What became of all rows a run is about.
#[derive(Default)]
struct Made {
    files: Vec<FileLine>,
    built: BTreeMap<String, Built>,
    samples: BTreeMap<String, Vec<Sample>>,
    written: Written,
}

impl Made {
    /// `list` with this in the place of what it has of the same rows.
    fn over(&self, list: &List, work: &Work) -> anyhow::Result<List> {
        let others = list.files().iter();
        let others = others.filter(|line| !line.first_key.starts_with(&work.under));
        let mut files: Vec<FileLine> = others.chain(&self.files).cloned().collect();
        files.sort_by(|one, other| one.first_key.cmp(&other.first_key));
        let mut facts = list.facts().clone();
        for fact in facts.values_mut() {
            fact.built.remove(work.region());
            fact.samples.remove(work.region());
        }
        for (name, built) in &self.built {
            let fact = facts.entry(name.clone()).or_default();
            fact.section = work.sections[name].clone();
            fact.built.insert(work.region().to_owned(), built.clone());
            let samples = self.samples.get(name).filter(|rows| !rows.is_empty());
            if let Some(samples) = samples {
                let share = SAMPLES.div_ceil(fact.samples.len() + 1);
                for rows in fact.samples.values_mut() {
                    rows.truncate(share);
                }
                let region = work.region().to_owned();
                fact.samples.insert(region, samples.clone());
            }
        }
        facts.retain(|_, fact| !fact.built.is_empty());
        List::new(files, facts)
    }
}

impl Work {
    fn region(&self) -> &str {
        if self.under.is_empty() {
            NATION
        } else {
            &self.under
        }
    }

    /// The files of a list that hold these rows.
    fn files_in<'a>(&self, list: &'a List) -> Vec<&'a FileLine> {
        let files = list.files().iter();
        files
            .filter(|line| line.first_key.starts_with(&self.under))
            .collect()
    }

    /// Whether what a section said before stays where no part says otherwise.
    fn keeps(&self, section: &str) -> bool {
        let whole = |part: &Part| part.whole && part.section == section;
        self.sections.contains_key(section) && !self.parts.iter().any(whole)
    }

    fn check(&self, held: &Held) -> anyhow::Result<()> {
        let mut told = BTreeSet::new();
        for part in &self.parts {
            let (section, sido) = (&part.section, self.region());
            ensure!(
                self.sections.contains_key(section),
                "{} has no section {section}",
                held.dataset
            );
            ensure!(told.insert(section), "{section} is given twice");
            ensure!(
                part.whole || held.built(section, sido).is_some(),
                "{section} of {sido} was never given whole, so changes say nothing of the rest"
            );
        }
        Ok(())
    }

    /// Refuses what leaves a section to fewer places than its part allows.
    fn holds(&self, written: &Written) -> Result<(), TooFew> {
        for part in &self.parts {
            let places = written.places.get(&part.section).copied();
            let places = places.unwrap_or_default();
            if places < part.least {
                return Err(TooFew {
                    section: part.section.clone(),
                    sido: self.region().to_owned(),
                    places,
                    least: part.least,
                });
            }
        }
        Ok(())
    }

    /// Reads the parts 동 by 동, with those of `towns` no part tells of, and hands each on. The rows of each section that
    /// are to stay in the list.
    fn read(
        &self,
        cut: Cut,
        towns: Vec<String>,
        mut samples: Samples,
        to: &mpsc::Sender<Town>,
    ) -> anyhow::Result<BTreeMap<String, Vec<Sample>>> {
        let mut parts = self
            .parts
            .iter()
            .map(|part| Rows::open(part, &self.under, &mut samples))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut towns = towns.into_iter().peekable();
        loop {
            let mut start = towns.peek().map(String::as_str);
            for rows in &parts {
                if let Some(key) = rows.next_key()? {
                    let next = cut.town_of(key)?;
                    start = Some(start.map_or(next, |start| start.min(next)));
                }
            }
            let Some(start) = start.map(str::to_owned) else {
                return Ok(samples.drawn());
            };
            towns.next_if_eq(&start);
            let given = parts
                .iter_mut()
                .map(|rows| rows.take(&start, &mut samples))
                .collect::<anyhow::Result<_>>()?;
            if to.blocking_send(Town { start, given }).is_err() {
                // The other end has failed, and says why.
                return Ok(BTreeMap::new());
            }
        }
    }

    /// One 동's files, made of what its files say and what is given.
    fn files(
        &self,
        cut: Cut,
        present: &[Bytes],
        given: &[Vec<RecordBatch>],
        run: &str,
    ) -> anyhow::Result<(Vec<(Bytes, FileLine)>, Counts)> {
        let (rows, counts) = if matches!(self.kind, Kind::Documents) {
            let present = present
                .iter()
                .map(|file| {
                    let rows = ParquetRecordBatchReaderBuilder::try_new(file.clone())?;
                    Ok(rows.build()?.collect::<Result<Vec<_>, _>>()?)
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            self.merged(&present.concat(), given)?
        } else {
            let given = given.concat();
            let Some(first) = given.first() else {
                return Ok((Vec::new(), Counts::new()));
            };
            let rows = concat_batches(&first.schema(), &given)?;
            let count = (0, u64::try_from(rows.num_rows())?);
            let sections = self.sections.keys().cloned();
            (rows, sections.map(|section| (section, count)).collect())
        };
        let keys: Vec<&str> = texts(&rows, KEY)?.iter().flatten().collect();
        let files = files_of(&keys, cut.group)
            .into_iter()
            .map(|at| file_of(&rows.slice(at.start, at.len()), cut.rows_a_block, run))
            .collect::<anyhow::Result<_>>()?;
        Ok((files, counts))
    }

    /// One 동's documents: what the present ones say, with what is given put over it.
    fn merged(
        &self,
        present: &[RecordBatch],
        given: &[Vec<RecordBatch>],
    ) -> anyhow::Result<(RecordBatch, Counts)> {
        let sections = self.sections.keys().map(String::as_str);
        let kept: BTreeSet<&str> = sections.filter(|section| self.keeps(section)).collect();
        let mut counts: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        let mut documents: BTreeMap<&str, Document<'_>> = BTreeMap::new();
        for rows in present {
            for (key, text) in texts(rows, KEY)?.iter().zip(texts(rows, DOCUMENT)?) {
                let (key, text) = key.zip(text).context("a row has no document")?;
                let mut document: Document<'_> =
                    serde_json::from_str(text).with_context(|| format!("the document of {key}"))?;
                for section in document.sections.keys() {
                    counts.entry(*section).or_default().0 += 1;
                }
                document
                    .sections
                    .retain(|section, _| kept.contains(section));
                document
                    .other_source
                    .retain(|section| kept.contains(section));
                documents.insert(key, document);
            }
        }

        let placed = self.sections.contains_key(PLACE);
        for (part, batches) in self.parts.iter().zip(given) {
            let section = part.section.as_str();
            let mut last = None;
            for rows in batches {
                let others = truths(rows, "other_source")?;
                let says = texts(rows, KEY)?.iter().zip(texts(rows, "value")?);
                for (row, (key, value)) in says.enumerate() {
                    let key = key.context("a row has no key")?;
                    ensure!(last < Some(key), "{section} tells of {key} twice");
                    last = Some(key);
                    // What is told of a land after its own row is new: the rows are in the order of their keys.
                    let under = documents.range_mut(key..);
                    for (_, document) in under.take_while(|(other, _)| other.starts_with(key)) {
                        document.sections.remove(section);
                        document.other_source.remove(section);
                    }
                    let Some(value) = value else {
                        continue;
                    };
                    let document = documents.entry(key).or_default();
                    ensure!(
                        !placed || section == PLACE || document.sections.contains_key(PLACE),
                        "{section} tells of {key}, which has no place"
                    );
                    let value: &RawValue = serde_json::from_str(value)
                        .with_context(|| format!("{section} of {key} is no JSON"))?;
                    document.sections.insert(section, value);
                    if others.value(row) {
                        document.other_source.insert(section);
                    }
                }
            }
        }
        documents.retain(|_, document| {
            if placed {
                document.sections.contains_key(PLACE)
            } else {
                !document.sections.is_empty()
            }
        });
        for document in documents.values() {
            for section in document.sections.keys() {
                counts.entry(*section).or_default().1 += 1;
            }
        }

        let said = documents
            .values()
            .map(serde_json::to_string)
            .collect::<Result<Vec<_>, _>>()?;
        let columns: [(&str, ArrayRef); 2] = [
            (DOCUMENT, Arc::new(StringArray::from_iter_values(said))),
            (
                KEY,
                Arc::new(StringArray::from_iter_values(documents.keys())),
            ),
        ];
        let counts = counts.into_iter();
        let counts = counts.map(|(section, count)| (section.to_owned(), count));
        Ok((RecordBatch::try_from_iter(columns)?, counts.collect()))
    }
}

/// The rows that are to stay in the list, drawn while the parts are read: half of what is given and half of what the list
/// has from before, or more of the one where there is less of the other. They are the rows as given, and nothing of the
/// files made of them: a fault in the making would be in both.
struct Samples {
    run: String,
    documents: bool,
    /// Of each section what is given, by the lots of the keys.
    given: BTreeMap<String, BTreeMap<u64, Sample>>,
    before: BTreeMap<String, Before>,
}

/// The rows the list has of a key, by their sections, of which nothing else was said since.
#[derive(Default)]
struct Before {
    says: BTreeMap<String, Sample>,
    /// Its place is there still.
    placed: bool,
}

impl Samples {
    fn new(work: &Work, list: &List, run: &str) -> Self {
        let places = |part: &Part| part.whole && part.section == PLACE;
        let all_places = work.parts.iter().any(places);
        let mut before: BTreeMap<String, Before> = BTreeMap::new();
        for (section, fact) in list.facts() {
            let rows = fact.samples.get(work.region()).into_iter().flatten();
            for row in rows.filter(|_| work.keeps(section)) {
                let before = before.entry(row.key.clone()).or_default();
                before.says.insert(section.clone(), row.clone());
                before.placed = !all_places;
            }
        }
        Self {
            run: run.to_owned(),
            documents: matches!(work.kind, Kind::Documents),
            given: BTreeMap::new(),
            before,
        }
    }

    /// Takes in the next rows given for `section`.
    fn take(&mut self, section: &str, rows: &RecordBatch) -> anyhow::Result<()> {
        let drawn = self.given.entry(section.to_owned()).or_default();
        let keys = texts(rows, KEY)?;
        for (at, key) in keys.iter().flatten().enumerate() {
            let lot = lot(&self.run, key);
            let last = drawn.last_key_value().filter(|_| drawn.len() == SAMPLES);
            if last.is_none_or(|(last, _)| lot < *last) {
                drawn.insert(lot, sample(rows, at, self.documents)?);
                if drawn.len() > SAMPLES {
                    drawn.pop_last();
                }
            }
        }
        if self.before.is_empty() {
            return Ok(());
        }
        for (key, value) in keys.iter().flatten().zip(texts(rows, "value")?) {
            let from = (Bound::Included(key), Bound::Unbounded);
            let under = self.before.range_mut::<str, _>(from);
            for (_, before) in under.take_while(|(other, _)| other.starts_with(key)) {
                before.says.remove(section);
                if section == PLACE {
                    before.placed = value.is_some();
                }
            }
        }
        Ok(())
    }

    /// The rows drawn: of each section one that is given and one of before in turn, while there are both.
    fn drawn(self) -> BTreeMap<String, Vec<Sample>> {
        let mut kept: BTreeMap<String, BTreeMap<u64, Sample>> = BTreeMap::new();
        for (key, before) in self.before.into_iter().filter(|(_, before)| before.placed) {
            let lot = lot(&self.run, &key);
            for (section, row) in before.says {
                kept.entry(section).or_default().insert(lot, row);
            }
        }
        let mut drawn = BTreeMap::new();
        for (section, given) in self.given {
            let kept = kept.remove(&section).unwrap_or_default();
            drawn.insert(section, in_turn(given.into_values(), kept.into_values()));
        }
        drawn.extend(kept.into_iter().map(|(section, kept)| {
            let kept = kept.into_values().collect();
            (section, kept)
        }));
        drawn
    }
}

/// Where a key comes in the order in which a run draws.
fn lot(run: &str, key: &str) -> u64 {
    let mut lot = DefaultHasher::new();
    (run, key).hash(&mut lot);
    lot.finish()
}

/// The first [`SAMPLES`] of the two, one of each in turn while there are both.
fn in_turn(
    mut one: impl Iterator<Item = Sample>,
    mut other: impl Iterator<Item = Sample>,
) -> Vec<Sample> {
    let mut rows = Vec::new();
    while rows.len() < SAMPLES {
        let two = [one.next(), other.next()];
        if two.iter().all(Option::is_none) {
            break;
        }
        rows.extend(two.into_iter().flatten());
    }
    rows
}

/// Row `at` as it was given: what a section says of a place, or all columns of a plain row.
fn sample(rows: &RecordBatch, at: usize, of_documents: bool) -> anyhow::Result<Sample> {
    let key = texts(rows, KEY)?.value(at).to_owned();
    if of_documents {
        let value = texts(rows, "value")?;
        return Ok(Sample {
            key,
            value: value.is_valid(at).then(|| value.value(at).to_owned()),
            other_source: truths(rows, "other_source")?.value(at),
        });
    }
    let mut says = BTreeMap::new();
    let schema = rows.schema();
    let columns = schema.fields().iter().zip(rows.columns());
    for (field, column) in columns.filter(|(field, _)| field.name() != KEY) {
        let value = if column.is_null(at) {
            Value::Null
        } else if let Some(texts) = column.as_string_opt::<i32>() {
            texts.value(at).into()
        } else if let Some(numbers) = column.as_primitive_opt::<Int64Type>() {
            numbers.value(at).into()
        } else if let Some(numbers) = column.as_primitive_opt::<Float64Type>() {
            numbers.value(at).into()
        } else if let Some(truths) = column.as_boolean_opt() {
            truths.value(at).into()
        } else {
            bail!("the column {} is no text, number or truth", field.name());
        };
        says.insert(field.name(), value);
    }
    Ok(Sample {
        key,
        value: Some(serde_json::to_string(&says)?),
        other_source: false,
    })
}

/// The truths of a column.
fn truths<'a>(rows: &'a RecordBatch, column: &str) -> anyhow::Result<&'a BooleanArray> {
    rows.column_by_name(column)
        .and_then(|column| column.as_boolean_opt())
        .with_context(|| format!("no truths {column}"))
}

/// The rows of one part, read as they are taken.
struct Rows {
    section: String,
    under: String,
    batches: ParquetRecordBatchReader,
    /// Rows read and not taken yet; none when the file is at its end.
    ahead: Option<RecordBatch>,
    /// The last key read.
    last: String,
}

impl Rows {
    fn open(part: &Part, under: &str, samples: &mut Samples) -> anyhow::Result<Self> {
        let file =
            File::open(&part.rows).with_context(|| format!("the rows of {}", part.section))?;
        let batches = ParquetRecordBatchReaderBuilder::try_new(file)?
            .with_batch_size(ROWS_AT_ONCE)
            .build()?;
        let mut rows = Self {
            section: part.section.clone(),
            under: under.to_owned(),
            batches,
            ahead: None,
            last: String::new(),
        };
        rows.fill(samples)?;
        Ok(rows)
    }

    /// Reads on until there are rows ahead or the file ends.
    fn fill(&mut self, samples: &mut Samples) -> anyhow::Result<()> {
        while self.ahead.is_none() {
            let Some(rows) = self.batches.next().transpose()? else {
                return Ok(());
            };
            let keys = texts(&rows, KEY)?;
            if keys.is_empty() {
                continue;
            }
            ensure!(
                keys.null_count() == 0,
                "a row of {} has no key",
                self.section
            );
            let (first, last) = (keys.value(0), keys.value(keys.len() - 1));
            ensure!(
                self.last.as_str() <= first && keys.iter().is_sorted(),
                "the rows of {} are not in the order of their keys",
                self.section
            );
            ensure!(
                first.starts_with(&self.under) && last.starts_with(&self.under),
                "{} tells of rows that do not begin with {}",
                self.section,
                self.under
            );
            last.clone_into(&mut self.last);
            samples.take(&self.section, &rows)?;
            self.ahead = Some(rows);
        }
        Ok(())
    }

    fn next_key(&self) -> anyhow::Result<Option<&str>> {
        let Some(rows) = &self.ahead else {
            return Ok(None);
        };
        Ok(Some(texts(rows, KEY)?.value(0)))
    }

    /// The rows whose keys begin with `start`. No earlier one is left.
    fn take(&mut self, start: &str, samples: &mut Samples) -> anyhow::Result<Vec<RecordBatch>> {
        let mut taken = Vec::new();
        while let Some(rows) = self.ahead.take() {
            let keys: Vec<&str> = texts(&rows, KEY)?.iter().flatten().collect();
            let end = keys.partition_point(|key| key.starts_with(start));
            let left = rows.num_rows() - end;
            if end > 0 {
                taken.push(rows.slice(0, end));
            }
            if left > 0 {
                self.ahead = Some(rows.slice(end, left));
                break;
            }
            self.fill(samples)?;
        }
        Ok(taken)
    }
}
