//! The files' shape: the pointer, the lists and the files, and the one function that makes a file of rows.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use anyhow::{ensure, Context as _};
use arrow_array::cast::AsArray as _;
use arrow_array::{Array as _, ArrayRef, RecordBatch};
use arrow_schema::{DataType, Field, FieldRef, Schema};
use bytes::Bytes;
use parquet::arrow::arrow_writer::{ArrowWriter, ArrowWriterOptions};
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::{EnabledStatistics, WriterProperties};
use parquet::schema::types::ColumnPath;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

#[cfg(test)]
mod tests;

/// The column every file has: its rows lie in the order of it.
pub const KEY: &str = "key";

/// Where the pointer lies.
pub const EDITION_KEY: &str = "serving/edition.json";

/// The version of this shape. A reader opens no other.
pub const SCHEMA_VERSION: u32 = 1;

/// How many keys lie in one block of theirs. A question for one key decodes one such block.
const KEYS_A_PAGE: usize = 256;

/// A block ends once it has this many bytes, whatever its rows: who asks for one document reads its block whole.
const BLOCK_BYTES: usize = 128 * 1024;

/// The most keys in one file: its keys and its index then come in its first read.
const KEYS_A_FILE: usize = 4_096;

/// The most a file's first read takes. One read of this size costs the CPU of two of 4 KB, and a second one would wait
/// S3's 26 ms again.
const FIRST_READ_BYTES: u64 = 128 * 1024;

/// Where a dataset's file lies.
#[must_use]
pub fn file_key(dataset: &str, name: &Name) -> String {
    format!("serving/{dataset}/files/{name}.parquet")
}

/// Where a dataset's list lies.
#[must_use]
pub fn list_key(dataset: &str, name: &Name) -> String {
    format!("serving/{dataset}/lists/{name}.json")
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

/// The one pointer: the lists customers' answers are read from now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edition {
    /// [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// The edition's name.
    pub edition: String,
    /// The list of each dataset.
    pub datasets: BTreeMap<String, DatasetEdition>,
}

/// One dataset in an edition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasetEdition {
    /// The name of its list.
    pub list: Name,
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
}

/// Where a part of an answer comes from. It is told once for an edition and not in each answer: an answer whose rows
/// have not changed does not change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    /// Its sources.
    pub sources: Vec<Source>,
    /// What a row is read from that those say nothing of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_sources: Vec<Source>,
    /// Its sources tell of every parcel: one without it is not read yet.
    #[serde(default)]
    pub every_parcel: bool,
    /// The newest closing whose cases no file of the list names.
    #[serde(default)]
    pub closed_revision: i64,
}

/// An official source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// Its name.
    pub name: String,
    /// The day or the month whose state it tells, by the first two digits of the keys. One not read yet has none.
    pub as_of: BTreeMap<String, String>,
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
    };
    Ok((bytes.into(), line))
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
