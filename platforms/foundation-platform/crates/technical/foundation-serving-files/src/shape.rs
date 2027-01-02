//! The files' shape: the pointer, the lists and the files, and the one function that makes a file of rows.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::str::FromStr;
use std::sync::Arc;

use anyhow::{ensure, Context as _};
use arrow_array::cast::AsArray as _;
use arrow_array::{Array as _, ArrayRef, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, FieldRef, Schema};
use bytes::Bytes;
use chrono::{DateTime, TimeDelta, Utc};
use parquet::arrow::arrow_writer::{ArrowWriter, ArrowWriterOptions};
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::{EnabledStatistics, WriterProperties};
use parquet::schema::types::ColumnPath;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest as _, Sha256};

#[cfg(test)]
mod tests;

/// The column every file has: its rows lie in the order of it.
pub const KEY: &str = "key";

/// The column a place's [`Document`] is in.
pub const DOCUMENT: &str = "document";

/// The section that says where a place is and whether it stands. Where the code names it, a place without it has no
/// document.
pub const PLACE: &str = "place";

/// Where the pointer lies.
pub const EDITION_KEY: &str = "serving/edition.json";

/// The version of this shape. A reader opens no other.
pub const SCHEMA_VERSION: u32 = 1;

/// How many keys lie in one block of theirs. A question for one key decodes one such block.
const KEYS_A_PAGE: usize = 256;

/// A block ends once it has this many bytes, whatever its rows: who asks for one document reads its block whole.
const BLOCK_BYTES: usize = 128 * 1024;

/// The most keys in one file: its keys and its index then come in its first read.
pub(crate) const KEYS_A_FILE: usize = 4_096;

/// The most a file's first read takes. One read of this size costs the CPU of two of 4 KB, and a second one would wait
/// S3's 26 ms again.
const FIRST_READ_BYTES: u64 = 128 * 1024;

/// How long a list that stepped down stays named: somebody may still answer from it.
const READ_ON: TimeDelta = TimeDelta::days(1);

/// Where a dataset's file lies. Its name has no ending that says what is in it: who clears files away knows the lists
/// alone, and those of rows are not all there may be.
#[must_use]
pub fn file_key(dataset: &str, name: &Name) -> String {
    format!("serving/{dataset}/files/{name}")
}

/// Where a dataset's list lies.
#[must_use]
pub fn list_key(dataset: &str, name: &Name) -> String {
    format!("serving/{dataset}/lists/{name}.json")
}

/// The dataset of the file or the list at `key`; none of anything else that lies in the store.
pub(crate) fn dataset_of(key: &str) -> Option<&str> {
    let (dataset, within) = key.strip_prefix("serving/")?.split_once('/')?;
    let (kind, name) = within.split_once('/')?;
    let name = match kind {
        "files" => name,
        "lists" => name.strip_suffix(".json")?,
        _ => return None,
    };
    name.parse::<Name>().ok().map(|_| dataset)
}

/// What a file or a list is called: what is in it, and which run put it there.
///
/// Two of one fingerprint are the same, so what has not changed keeps the name it has. The run makes a name that is
/// written once and never again: a file cleared away as an old one cannot be one just written anew.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Name {
    /// The SHA-256 of its bytes.
    pub sha256: String,
    /// The run's short id.
    pub run: String,
}

impl Name {
    /// The name of these bytes, put there by `run`.
    #[must_use]
    pub fn of(bytes: &[u8], run: &str) -> Self {
        Self {
            sha256: format!("{:x}", Sha256::digest(bytes)),
            run: run.to_owned(),
        }
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{}", self.sha256, self.run)
    }
}

/// Whether a run may be called so: names are read back out of addresses, and none may lead elsewhere.
pub(crate) fn is_run(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

impl FromStr for Name {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> anyhow::Result<Self> {
        let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        let (sha256, run) = text
            .split_once('-')
            .filter(|(sha256, _)| sha256.len() == 64 && sha256.bytes().all(hex))
            .filter(|(_, run)| is_run(run))
            .with_context(|| format!("{text} names no file"))?;
        Ok(Self {
            sha256: sha256.to_owned(),
            run: run.to_owned(),
        })
    }
}

/// An edition: the lists customers' answers are read from together.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edition {
    /// [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// The edition's name.
    pub edition: String,
    /// The list of each dataset.
    pub datasets: BTreeMap<String, DatasetEdition>,
}

impl Edition {
    /// What tells the edition as it is from every other: from itself too, once a run has written more of it.
    #[must_use]
    pub fn state(&self) -> String {
        let mut said = Sha256::new_with_prefix(&self.edition);
        for (dataset, of) in &self.datasets {
            said.update(format!("\n{dataset} {}", of.list));
        }
        format!("{:x}", said.finalize())
    }
}

/// One dataset in an edition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasetEdition {
    /// The name of its list.
    pub list: Name,
}

/// The one pointer: the edition in service, and beside it the one being built and the lists that stepped down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pointer {
    /// What customers' answers are read from.
    #[serde(flatten)]
    pub edition: Edition,
    /// What is built for another edition. No customer is answered from it before it is there whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
    /// The lists that stepped down, in the order they did.
    #[serde(default)]
    pub former: Vec<Former>,
    /// The datasets a person took back to a list of before. No run moves them and no other edition comes into service until
    /// a person lets them go.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub taken_back: BTreeSet<String>,
}

/// An edition being built.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Next {
    /// Its name.
    pub edition: String,
    /// The lists built for it. Of a dataset it has none of, it takes over the one in service.
    pub datasets: BTreeMap<String, DatasetEdition>,
}

/// A list that was in service before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Former {
    /// Its dataset.
    pub dataset: String,
    /// Its name.
    pub list: Name,
    /// The edition it was read in.
    pub edition: String,
    /// When another took its place.
    pub until: DateTime<Utc>,
}

impl Default for Pointer {
    /// The pointer where there is none yet: no edition is in service.
    fn default() -> Self {
        Self {
            edition: Edition {
                schema_version: SCHEMA_VERSION,
                edition: String::new(),
                datasets: BTreeMap::new(),
            },
            next: None,
            former: Vec::new(),
            taken_back: BTreeSet::new(),
        }
    }
}

impl Pointer {
    /// The names of the edition in service and of the one being built.
    #[must_use]
    pub fn editions(&self) -> (&str, Option<&str>) {
        let next = self.next.as_ref().map(|next| next.edition.as_str());
        (&self.edition.edition, next)
    }

    /// Whether `edition` is in service or being built.
    #[must_use]
    pub fn names(&self, edition: &str) -> bool {
        let (now, next) = self.editions();
        now == edition || next == Some(edition)
    }

    /// The name of the list `edition` has of a dataset: its own, and while it is being built and has none, the one in
    /// service.
    #[must_use]
    pub fn list_of(&self, edition: &str, dataset: &str) -> Option<&Name> {
        let next = self.next.as_ref().filter(|next| next.edition == edition);
        let own = next.and_then(|next| next.datasets.get(dataset));
        let named = own.or_else(|| self.edition.datasets.get(dataset))?;
        Some(&named.list)
    }

    /// The edition as it is once the one being built comes into service; none while none is being built.
    #[must_use]
    pub fn coming(&self) -> Option<Edition> {
        let next = self.next.clone()?;
        let mut coming = self.edition.clone();
        coming.edition = next.edition;
        coming.datasets.extend(next.datasets);
        Some(coming)
    }

    /// The pointer that names `list` for a dataset of `edition` from `now` on. Is that not the one in service, it is the
    /// one being built, in the place of any other.
    #[must_use]
    pub fn with(mut self, edition: &str, dataset: &str, list: Name, now: DateTime<Utc>) -> Self {
        let named = DatasetEdition { list };
        if self.edition.edition == edition {
            self.step(dataset.to_owned(), named, now);
            return self.without_unread(now);
        }
        let next = self.next.take().filter(|next| next.edition == edition);
        let mut next = next.unwrap_or_else(|| Next {
            edition: edition.to_owned(),
            datasets: BTreeMap::new(),
        });
        next.datasets.insert(dataset.to_owned(), named);
        self.next = Some(next);
        self
    }

    /// The pointer with the edition being built in service, all its lists at once.
    #[must_use]
    pub fn switched(mut self, now: DateTime<Utc>) -> Self {
        let Some(next) = self.next.take() else {
            return self;
        };
        for (dataset, named) in next.datasets {
            self.step(dataset, named, now);
        }
        self.edition.edition = next.edition;
        self.without_unread(now)
    }

    /// The pointer with `edition` in service again, as it was when the one in service took its place. That one is being
    /// built then, unless another is, and the datasets that differ are [taken back](Self::taken_back).
    ///
    /// # Errors
    ///
    /// `edition` is not the one that was in service before.
    pub fn back_to_edition(mut self, edition: &str, now: DateTime<Utc>) -> anyhow::Result<Self> {
        if self.edition.edition == edition {
            return Ok(self);
        }
        let since = self.since();
        let of_before = |former: &&Former| former.edition == edition && Some(former.until) == since;
        let before: Vec<Former> = self.former.iter().filter(of_before).cloned().collect();
        ensure!(
            !before.is_empty(),
            "{edition} is not the edition that was in service before {}",
            self.edition.edition
        );
        let mut left = BTreeMap::new();
        for Former { dataset, list, .. } in before {
            let named = self.edition.datasets.get(&dataset).cloned();
            left.extend(named.map(|named| (dataset.clone(), named)));
            self.taken_back.insert(dataset.clone());
            self.step(dataset, DatasetEdition { list }, now);
        }
        let left = Next {
            edition: std::mem::replace(&mut self.edition.edition, edition.to_owned()),
            datasets: left,
        };
        let next = self.next.take().filter(|next| next.edition != edition);
        self.next = Some(next.unwrap_or(left));
        Ok(self.without_unread(now))
    }

    /// The pointer with `list` in service again, which `dataset` had before in the same edition, and the dataset
    /// [taken back](Self::taken_back).
    ///
    /// # Errors
    ///
    /// The dataset had no such list, or in another edition.
    pub fn back_to_list(
        mut self,
        dataset: &str,
        list: &Name,
        now: DateTime<Utc>,
    ) -> anyhow::Result<Self> {
        let edition = self.edition.edition.as_str();
        let there = self.list_of(edition, dataset) == Some(list);
        let had = |former: &Former| {
            former.dataset == dataset && former.list == *list && former.edition == edition
        };
        ensure!(
            there || self.former.iter().any(had),
            "{dataset} had no list {list} in {edition}"
        );
        let named = DatasetEdition { list: list.clone() };
        self.step(dataset.to_owned(), named, now);
        self.taken_back.insert(dataset.to_owned());
        Ok(self.without_unread(now))
    }

    /// The pointer with nothing taken back any more.
    #[must_use]
    pub fn let_go(mut self) -> Self {
        self.taken_back.clear();
        self
    }

    /// The pointer without the datasets that are `gone`, by their name and their list: no edition has them any more.
    #[must_use]
    pub fn without(mut self, gone: impl Fn(&str, &Name) -> bool, now: DateTime<Utc>) -> Self {
        if let Some(next) = &mut self.next {
            next.datasets
                .retain(|dataset, named| !gone(dataset, &named.list));
        }
        let in_service = &mut self.edition.datasets;
        for (dataset, named) in in_service.extract_if(.., |name, named| gone(name, &named.list)) {
            self.taken_back.remove(&dataset);
            self.former.push(Former {
                dataset,
                list: named.list,
                edition: self.edition.edition.clone(),
                until: now,
            });
        }
        self.without_unread(now)
    }

    /// When the edition in service took the place of another; none while it is the first.
    fn since(&self) -> Option<DateTime<Utc>> {
        let now = &self.edition.edition;
        let other = self.former.iter().rfind(|former| former.edition != *now)?;
        Some(other.until)
    }

    /// Puts another list of a dataset in service.
    fn step(&mut self, dataset: String, named: DatasetEdition, now: DateTime<Utc>) {
        let list = named.list.clone();
        self.former
            .retain(|former| former.dataset != dataset || former.list != list);
        let before = self.edition.datasets.insert(dataset.clone(), named);
        if let Some(before) = before.filter(|before| before.list != list) {
            self.former.push(Former {
                dataset,
                list: before.list,
                edition: self.edition.edition.clone(),
                until: now,
            });
        }
    }

    /// Lets go of the lists that nobody reads any more: those that stepped down a day ago, but for what a step back would
    /// name again, the last of each dataset in service and those of the edition before.
    fn without_unread(mut self, now: DateTime<Utc>) -> Self {
        let since = self.since();
        let mut seen = BTreeSet::new();
        let former = std::mem::take(&mut self.former).into_iter().rev();
        self.former = former
            .filter(|former| {
                let back = seen.insert(former.dataset.clone()) || Some(former.until) == since;
                (back && self.edition.datasets.contains_key(&former.dataset))
                    || now - former.until < READ_ON
            })
            .collect();
        self.former.reverse();
        self
    }

    /// Every list that is read or may yet be, with its dataset. What these name is not cleared away.
    pub fn lists(&self) -> impl Iterator<Item = (&str, &Name)> {
        let next = self.next.iter().flat_map(|next| &next.datasets);
        let named = self.edition.datasets.iter().chain(next);
        let former = self.former.iter();
        named
            .map(|(dataset, named)| (dataset.as_str(), &named.list))
            .chain(former.map(|former| (former.dataset.as_str(), &former.list)))
    }
}

/// One dataset's files in key order, and what is the same for all their rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Unchecked")]
pub struct List {
    files: Vec<FileLine>,
    facts: BTreeMap<String, Fact>,
}

/// A list as it is written, before its order is checked.
#[derive(Deserialize)]
struct Unchecked {
    files: Vec<FileLine>,
    facts: BTreeMap<String, Fact>,
}

impl TryFrom<Unchecked> for List {
    type Error = anyhow::Error;

    fn try_from(list: Unchecked) -> anyhow::Result<Self> {
        Self::new(list.files, list.facts)
    }
}

impl List {
    /// The list of `files`, which lie in key order. All rows of one key are in one file, so a question for a key opens
    /// one.
    ///
    /// # Errors
    ///
    /// Two files are out of order or may hold the same key.
    pub fn new(files: Vec<FileLine>, facts: BTreeMap<String, Fact>) -> anyhow::Result<Self> {
        for (at, file) in files.iter().enumerate() {
            ensure!(
                file.first_key <= file.last_key && file.tail_bytes <= file.bytes,
                "file {} of the list ends before it begins",
                file.name
            );
            ensure!(
                at == 0 || files[at - 1].last_key < file.first_key,
                "file {} of the list begins before the one ahead of it ends",
                file.name
            );
        }
        Ok(Self { files, facts })
    }

    /// The files, in key order.
    #[must_use]
    pub fn files(&self) -> &[FileLine] {
        &self.files
    }

    /// What is the same for all rows, by the name an answer gives it: a parcel's section, say.
    #[must_use]
    pub const fn facts(&self) -> &BTreeMap<String, Fact> {
        &self.facts
    }

    /// Whether `other` has the same rows, built from the same, whichever of them either has as samples.
    #[must_use]
    pub fn says_as(&self, other: &Self) -> bool {
        let mut facts = self.facts.iter().zip(&other.facts);
        self.files == other.files
            && self.facts.len() == other.facts.len()
            && facts.all(|((name, fact), (other_name, other))| {
                name == other_name
                    && fact.section == other.section
                    && fact.built == other.built
                    && fact.layer == other.layer
            })
    }

    /// The file that begins at `key`: of a map, the one of that very square.
    #[must_use]
    pub fn file_at(&self, key: &str) -> Option<&FileLine> {
        let at = self
            .files
            .binary_search_by(|file| file.first_key.as_str().cmp(key));
        at.ok().map(|at| &self.files[at])
    }

    /// The file whose key `key` begins with: of a map, the one of the square a tile lies in.
    #[must_use]
    pub fn file_over(&self, key: &str) -> Option<&FileLine> {
        let after = self
            .files
            .partition_point(|file| file.first_key.as_str() <= key);
        let file = self.files[..after].last();
        file.filter(|file| key.starts_with(&file.first_key))
    }
}

/// A place's document as its file has it: what each section says of it.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Document<'a> {
    /// By the sections' names.
    #[serde(borrow)]
    pub sections: BTreeMap<&'a str, &'a RawValue>,
    /// Those that are from their other source ([`Section::other_sources`]).
    #[serde(borrow, default, skip_serializing_if = "BTreeSet::is_empty")]
    pub other_source: BTreeSet<&'a str>,
}

/// A section, or another part of the answers, and what it was built from. It is told once for an edition and not in each
/// answer: an answer whose rows have not changed does not change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    /// What the code says of it.
    #[serde(flatten)]
    pub section: Section,
    /// What its rows were built from, by the first two digits of their keys: the 시도 a parcel was first registered in.
    #[serde(default)]
    pub built: BTreeMap<String, Built>,
    /// Some of its rows, by the same digits. What a customer is told is held against these before it is told to all.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub samples: BTreeMap<String, Vec<Sample>>,
    /// Of a layer of a map, how it is drawn; the fact has the layer's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Layer>,
}

/// A row as it was given to be put into a file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Sample {
    /// Its key.
    pub key: String,
    /// What it says, as the text of a document has it: of a section its value, of a plain row all columns but the key. None
    /// is a place that has the section no more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// It is from the section's other source ([`Section::other_sources`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other_source: bool,
}

/// One layer of a map's tiles: what who draws it has to know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    /// The property that says which thing a shape is.
    pub feature_id_property: String,
    /// The first zoom it has tiles of.
    pub tile_min_zoom: u8,
    /// The last one. Deeper, these are drawn larger.
    pub tile_max_zoom: u8,
    /// The first zoom it is drawn at.
    pub render_min_zoom: u8,
    /// The last one.
    pub render_max_zoom: u8,
    /// The properties it may be filtered by, with the type of each.
    pub feature_filter_properties: BTreeMap<String, String>,
}

/// Where a section comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    /// Its official sources, by name.
    pub sources: Vec<String>,
    /// What a row is read from that those say nothing of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_sources: Vec<String>,
    /// Its sources tell of every parcel: one without it is not read yet.
    #[serde(default)]
    pub every_parcel: bool,
}

/// What the rows of one section and one 시도 were built from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Built {
    /// The day or the month whose state each source tells, by the source's name. One not read yet has none.
    pub as_of: BTreeMap<String, String>,
    /// The snapshot of each table they were read from.
    #[serde(default)]
    pub tables: BTreeMap<String, i64>,
    /// The version of what read them.
    #[serde(default)]
    pub version: String,
    /// The newest closing whose cases none of them names.
    #[serde(default)]
    pub closed_revision: i64,
    /// How many places have the section.
    #[serde(default)]
    pub places: u64,
}

/// One file of a list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLine {
    /// Its first row's key.
    pub first_key: String,
    /// Its last row's key.
    pub last_key: String,
    /// What it is called.
    pub name: Name,
    /// How many bytes it has.
    pub bytes: u64,
    /// How many of them, from its end, a reader reads first and keeps: its index, its keys and, of a small file, all.
    pub tail_bytes: u64,
    /// The fingerprint of what it was made of, where it is not made of rows: who finds it here need not make it again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub made_of: String,
}

/// Which rows lie in one file, for rows with these keys, which are in order.
///
/// Rows whose keys begin with the same `group` characters do, a 동's; where these are more than [`KEYS_A_FILE`], those
/// whose next bit is the same do, and so on. The keys alone say where a file ends, so a row that comes or goes changes
/// its own file and no other. The rows of one key are never parted.
#[must_use]
pub fn files_of(keys: &[&str], group: usize) -> Vec<Range<usize>> {
    let mut files = Vec::new();
    part(keys, 0, 8 * group, &mut files);
    files
}

/// Parts `keys`, the first of which is row `first`, by their first `bits` bits.
fn part(keys: &[&str], mut first: usize, bits: usize, files: &mut Vec<Range<usize>>) {
    for rows in keys.chunk_by(|one, other| start(one, bits) == start(other, bits)) {
        if rows.len() <= KEYS_A_FILE || rows.first() == rows.last() {
            files.push(first..first + rows.len());
        } else {
            part(rows, first, bits + 1, files);
        }
        first += rows.len();
    }
}

/// The first `bits` bits of a key: its whole bytes among them, and the bits of the next one.
fn start(key: &str, bits: usize) -> (&[u8], Option<u8>) {
    let (whole, more) = (bits / 8, bits % 8);
    let next = key.as_bytes().get(whole).filter(|_| more > 0);
    (
        &key.as_bytes()[..whole.min(key.len())],
        next.map(|byte| byte >> (8 - more)),
    )
}

/// A file of `rows`, put there by `run`, with its line in the list. The same rows make the same file.
///
/// # Errors
///
/// There is no row, no text column `key`, or a row has no key or a smaller key than the one before.
pub fn file_of(
    rows: &RecordBatch,
    rows_a_page: usize,
    run: &str,
) -> anyhow::Result<(Bytes, FileLine)> {
    let keys = rows
        .column_by_name(KEY)
        .context("the rows have no column `key`")?;
    let texts = keys
        .as_string_opt::<i32>()
        .context("the keys are no text")?;
    ensure!(
        !texts.is_empty() && texts.null_count() == 0,
        "there is no row, or one without a key"
    );
    ensure!(
        texts.iter().is_sorted(),
        "the rows are not in the order of their keys"
    );
    let (first_key, last_key) = (
        texts.value(0).to_owned(),
        texts.value(texts.len() - 1).to_owned(),
    );

    let rows = keys_last(rows, keys)?;
    let mut bytes = Vec::new();
    // The types' Arrow names would be half of the index, and Parquet's own names say the same.
    let options = ArrowWriterOptions::new()
        .with_properties(settings(rows_a_page)?)
        .with_skip_arrow_metadata(true);
    let mut writer = ArrowWriter::try_new_with_options(&mut bytes, rows.schema(), options)?;
    writer.write(&rows)?;
    let written = writer.close()?;

    let columns = written.row_group(0).columns();
    let index = columns
        .iter()
        .flat_map(|column| [column.column_index_offset(), column.offset_index_offset()])
        .flatten()
        .min()
        .context("the file has no page index")?;
    let keys = columns
        .last()
        .context("the file has no column")?
        .byte_range()
        .0;
    let size = u64::try_from(bytes.len())?;
    let tail_bytes = [size, size - keys]
        .into_iter()
        .find(|tail| *tail <= FIRST_READ_BYTES)
        .unwrap_or(size - u64::try_from(index)?);
    let line = FileLine {
        first_key,
        last_key,
        name: Name::of(&bytes, run),
        bytes: size,
        tail_bytes,
        made_of: String::new(),
    };
    Ok((bytes.into(), line))
}

/// The texts of a column.
///
/// # Errors
///
/// The rows have no such column of texts.
pub fn texts<'a>(rows: &'a RecordBatch, column: &str) -> anyhow::Result<&'a StringArray> {
    rows.column_by_name(column)
        .and_then(|column| column.as_string_opt())
        .with_context(|| format!("no texts {column}"))
}

/// The rows with their keys as the last column, so that these lie beside the index at the file's end.
fn keys_last(rows: &RecordBatch, keys: &ArrayRef) -> anyhow::Result<RecordBatch> {
    let schema = rows.schema();
    let (mut fields, mut columns): (Vec<FieldRef>, Vec<ArrayRef>) = schema
        .fields()
        .iter()
        .zip(rows.columns())
        .filter(|(field, _)| field.name() != KEY)
        .map(|(field, column)| (Arc::clone(field), Arc::clone(column)))
        .unzip();
    fields.push(Arc::new(Field::new(KEY, DataType::Utf8, false)));
    columns.push(Arc::clone(keys));
    Ok(RecordBatch::try_new(
        Arc::new(Schema::new(fields)),
        columns,
    )?)
}

fn settings(rows_a_page: usize) -> anyhow::Result<WriterProperties> {
    let keys = ColumnPath::from(KEY);
    Ok(WriterProperties::builder()
        // The program's version is written otherwise, and would rename every file at each upgrade.
        .set_created_by("foundation-serving-files".to_owned())
        .set_compression(Compression::ZSTD(ZstdLevel::try_new(3)?))
        // A dictionary lies ahead of its column's blocks, so one block would take two reads.
        .set_dictionary_enabled(false)
        .set_statistics_enabled(EnabledStatistics::None)
        .set_column_statistics_enabled(keys.clone(), EnabledStatistics::Page)
        .set_column_index_truncate_length(None)
        .set_max_row_group_row_count(None)
        .set_data_page_row_count_limit(rows_a_page)
        .set_data_page_size_limit(BLOCK_BYTES)
        .set_column_data_page_row_count_limit(keys, KEYS_A_PAGE)
        .set_write_batch_size(rows_a_page.min(KEYS_A_PAGE))
        .build())
}
