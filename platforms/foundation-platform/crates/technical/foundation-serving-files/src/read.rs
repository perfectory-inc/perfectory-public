//! Reading by key: edition, list, a file's index, one block.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::future::Future;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Context as _};
use arrow_array::cast::AsArray as _;
use arrow_array::{BooleanArray, RecordBatch};
use bytes::Bytes;
use futures_util::future::try_join_all;
use futures_util::stream::{self, FuturesUnordered, StreamExt as _, TryStreamExt as _};
use moka::future::Cache;
use parquet::arrow::arrow_reader::{
    ArrowPredicateFn, ArrowReaderMetadata, ArrowReaderOptions, RowFilter, RowSelection,
};
use parquet::arrow::push_decoder::{ParquetPushDecoder, ParquetPushDecoderBuilder};
use parquet::arrow::ProjectionMask;
use parquet::basic::BoundaryOrder;
use parquet::file::metadata::{PageIndexPolicy, ParquetMetaDataPushDecoder};
use parquet::file::page_index::column_index::ColumnIndexMetaData;
use parquet::DecodeResult;
use tokio::time::timeout;

use crate::shape::{
    file_key, list_key, DatasetEdition, Edition, FileLine, List, EDITION_KEY, KEY, SCHEMA_VERSION,
};

#[cfg(test)]
mod tests;

/// S3 answers half of the small reads in 26 ms and 95 of 100 in 89 (2026-12-23). A read still open after this is asked
/// a second time beside the first, and the answer that comes first is taken.
const ASK_AGAIN_AFTER: Duration = Duration::from_millis(150);

/// How many times one read is asked.
const ASKINGS: usize = 3;

/// The longest a read is waited for.
const LONGEST_READ: Duration = Duration::from_secs(1);

/// The pointer and the lists are read whole and by nobody who waits: a list of a nation's files is 9 MB.
const WHOLE_OBJECT: u32 = 10;

/// How many files one question reads at a time.
pub(crate) const FILES_AT_ONCE: usize = 32;

/// Two blocks this near each other are one read. A request costs the CPU of 62 KB more in the one before it.
const NEAR_BYTES: u64 = 64 * 1024;

/// Where the files lie: S3 for a service, memory for a test.
pub trait Store: Send + Sync {
    /// The bytes of an object, or of one range of it. An object that is not there is an error: only what an edition
    /// names is asked for.
    fn read(
        &self,
        key: &str,
        range: Option<Range<u64>>,
    ) -> impl Future<Output = anyhow::Result<Bytes>> + Send;
}

/// Which rows a question wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keys {
    /// Those of one key.
    One(String),
    /// Those whose key begins with this.
    Under(String),
    /// Every row.
    All,
}

impl Keys {
    /// Whether a key lies before those wanted, among them, or after.
    fn place(&self, key: &str) -> Ordering {
        match self {
            Self::One(one) => key.cmp(one),
            Self::Under(start) if key.starts_with(start.as_str()) => Ordering::Equal,
            Self::Under(start) => key.cmp(start),
            Self::All => Ordering::Equal,
        }
    }

    /// Where those of `things` lie that may hold a wanted key. They are in key order; `ends` tells one's first and last.
    fn among<T>(&self, things: &[T], ends: impl Fn(&T) -> (&str, &str)) -> Range<usize> {
        let start = things.partition_point(|thing| self.place(ends(thing).1) == Ordering::Less);
        let end = things.partition_point(|thing| self.place(ends(thing).0) != Ordering::Greater);
        start..end
    }

    fn start(&self) -> &str {
        match self {
            Self::One(start) | Self::Under(start) => start,
            Self::All => "",
        }
    }
}

/// One edition, opened. A question holds it from its start to its end, so no answer is made of two.
#[derive(Debug)]
pub struct Served {
    /// The pointer it was opened from.
    pub edition: Edition,
    lists: BTreeMap<&'static str, Arc<List>>,
}

impl Served {
    /// A dataset's list in this edition.
    ///
    /// # Errors
    ///
    /// The edition has none, or the reader it was opened by was not made for the dataset.
    pub fn list(&self, dataset: &str) -> anyhow::Result<&List> {
        let list = self.lists.get(dataset);
        Ok(list.with_context(|| format!("edition {} has no {dataset}", self.edition.edition))?)
    }

    /// The whole file that lies under `key` in a dataset of such files; none when there is none.
    ///
    /// # Errors
    ///
    /// As of [`list`](Self::list).
    pub fn file(&self, dataset: &str, key: &str) -> anyhow::Result<Option<&FileLine>> {
        let files = self.list(dataset)?.files();
        let at = files.binary_search_by(|line| line.first_key.as_str().cmp(key));
        Ok(at.ok().map(|at| &files[at]))
    }
}

/// The reader of the serving files. It keeps the first read of the files asked for last, and nothing else.
#[derive(Debug)]
pub struct Files<S> {
    store: S,
    datasets: &'static [&'static str],
    opened: Cache<String, Arc<Opened>>,
    /// How many times as long as for a customer a part of a file is waited for.
    patience: u32,
}

impl<S: Store> Files<S> {
    /// A reader of `datasets` that keeps at most about `kept_bytes` of files' keys and indexes.
    #[must_use]
    pub fn new(store: S, datasets: &'static [&'static str], kept_bytes: u64) -> Self {
        let opened = Cache::builder()
            .max_capacity(kept_bytes)
            .weigher(|_: &String, file: &Arc<Opened>| {
                let index = file.index.metadata().memory_size();
                u32::try_from(index + file.tail.len()).unwrap_or(u32::MAX)
            })
            .build();
        Self {
            store,
            datasets,
            opened,
            patience: 1,
        }
    }

    /// The reader for a run nobody waits for, which reads so many files that one of them comes late.
    #[must_use]
    pub const fn patient(mut self) -> Self {
        self.patience = WHOLE_OBJECT;
        self
    }

    /// The edition in service, opened whole, unless it is the one `held`. One that has not all of the reader's datasets
    /// answers of those it has: a dataset and the reader that asks for it need not be put in service in one order.
    ///
    /// # Errors
    ///
    /// The pointer or a list cannot be read. What is held then goes on answering.
    pub async fn edition_after(&self, held: Option<&Served>) -> anyhow::Result<Option<Served>> {
        let edition: Edition = serde_json::from_slice(&self.read(EDITION_KEY, None).await?)?;
        ensure!(
            edition.schema_version == SCHEMA_VERSION,
            "the edition's shape is {}",
            edition.schema_version
        );
        if held.is_some_and(|held| held.edition == edition) {
            return Ok(None);
        }
        Ok(Some(self.open_edition(edition, held).await?))
    }

    /// `edition`, opened whole.
    pub(crate) async fn open_edition(
        &self,
        edition: Edition,
        held: Option<&Served>,
    ) -> anyhow::Result<Served> {
        let named = self.datasets.iter().filter_map(|dataset| {
            let named = edition.datasets.get(*dataset)?;
            Some(self.list(dataset, named, held))
        });
        let lists = try_join_all(named).await?.into_iter().collect();
        Ok(Served { edition, lists })
    }

    /// The list `named` for a dataset: the one held when it is the same.
    async fn list(
        &self,
        dataset: &'static str,
        named: &DatasetEdition,
        held: Option<&Served>,
    ) -> anyhow::Result<(&'static str, Arc<List>)> {
        if let Some(held) = held.filter(|held| held.edition.datasets.get(dataset) == Some(named)) {
            if let Some(list) = held.lists.get(dataset) {
                return Ok((dataset, Arc::clone(list)));
            }
        }
        let key = list_key(dataset, &named.list);
        let list = serde_json::from_slice(&self.read(&key, None).await?)
            .with_context(|| format!("{key} is no list"))?;
        Ok((dataset, Arc::new(list)))
    }

    /// The rows `wanted` of a dataset in key order, with `columns` alone.
    ///
    /// # Errors
    ///
    /// A file cannot be read or is no serving file, or it has not all of `columns`.
    pub async fn rows(
        &self,
        served: &Served,
        dataset: &str,
        mut wanted: Vec<Keys>,
        columns: &[&str],
    ) -> anyhow::Result<Vec<RecordBatch>> {
        wanted.sort_by(|one, other| one.start().cmp(other.start()));
        wanted.dedup();
        let files = served.list(dataset)?.files();
        let mut asked: BTreeMap<usize, Vec<Keys>> = BTreeMap::new();
        for keys in wanted {
            for file in keys.among(files, |file| {
                (file.first_key.as_str(), file.last_key.as_str())
            }) {
                asked.entry(file).or_default().push(keys.clone());
            }
        }
        let parts = asked
            .into_iter()
            .map(|(file, wanted)| self.rows_of(dataset, &files[file], wanted, columns));
        let parts: Vec<_> = stream::iter(parts)
            .buffered(FILES_AT_ONCE)
            .try_collect()
            .await?;
        Ok(parts.into_iter().flatten().collect())
    }

    /// Those of them that lie in one file.
    pub(crate) async fn rows_of(
        &self,
        dataset: &str,
        line: &FileLine,
        wanted: Vec<Keys>,
        columns: &[&str],
    ) -> anyhow::Result<Vec<RecordBatch>> {
        let key = file_key(dataset, &line.name);
        let file = self
            .opened
            .try_get_with_by_ref(line.name.sha256.as_str(), self.open(&key, line))
            .await
            .map_err(|error| anyhow!("{error:#}"))?;
        let mut rows = Vec::new();
        let Some(mut decoder) = file.decoder(wanted, columns)? else {
            return Ok(rows);
        };
        loop {
            match decoder.try_decode()? {
                DecodeResult::NeedsData(ranges) => {
                    let blocks = self.blocks(&key, &file, &ranges).await?;
                    decoder.push_ranges(ranges, blocks)?;
                }
                DecodeResult::Data(batch) => rows.push(batch),
                DecodeResult::Finished => return Ok(rows),
            }
        }
    }

    async fn open(&self, key: &str, line: &FileLine) -> anyhow::Result<Arc<Opened>> {
        let tail_start = line.bytes - line.tail_bytes;
        let tail = self.read(key, Some(tail_start..line.bytes)).await?;
        let file =
            Opened::of(tail_start, tail).with_context(|| format!("{key} is no serving file"))?;
        Ok(Arc::new(file))
    }

    /// The bytes of each of `ranges`: from the first read where they lie in it, else from the store with near ones in
    /// one read.
    async fn blocks(
        &self,
        key: &str,
        file: &Opened,
        ranges: &[Range<u64>],
    ) -> anyhow::Result<Vec<Bytes>> {
        let mut far: Vec<Range<u64>> = ranges
            .iter()
            .filter(|range| range.start < file.tail_start)
            .cloned()
            .collect();
        far.sort_by_key(|range| range.start);
        let mut reads: Vec<Range<u64>> = Vec::new();
        for range in far {
            match reads.last_mut() {
                Some(read) if range.start <= read.end + NEAR_BYTES => {
                    read.end = read.end.max(range.end);
                }
                _ => reads.push(range),
            }
        }
        let read = try_join_all(
            reads
                .iter()
                .map(|range| self.read(key, Some(range.clone()))),
        )
        .await?;
        let mut held: Vec<(u64, Bytes)> = reads.iter().map(|range| range.start).zip(read).collect();
        held.push((file.tail_start, file.tail.clone()));
        ranges
            .iter()
            .map(|range| {
                slice(&held, range).with_context(|| format!("{key} ends before {range:?}"))
            })
            .collect()
    }

    /// An object no edition names, whole: read as the pointer is.
    ///
    /// # Errors
    ///
    /// It cannot be read.
    pub async fn whole(&self, key: &str) -> anyhow::Result<Bytes> {
        self.read(key, None).await
    }

    /// One read, asked again when it is refused or late.
    async fn read(&self, key: &str, range: Option<Range<u64>>) -> anyhow::Result<Bytes> {
        let patience = if range.is_some() {
            self.patience
        } else {
            WHOLE_OBJECT
        };
        let ask = || self.store.read(key, range.clone());
        let mut askings = FuturesUnordered::new();
        askings.push(ask());
        let mut left = ASKINGS - 1;
        let answer = async {
            loop {
                match timeout(ASK_AGAIN_AFTER * patience, askings.next()).await {
                    Ok(Some(Ok(bytes))) => return Ok(bytes),
                    Ok(Some(Err(refusal))) if left == 0 && askings.is_empty() => {
                        return Err(refusal)
                    }
                    _ if left > 0 => {
                        left -= 1;
                        askings.push(ask());
                    }
                    _ => {}
                }
            }
        };
        let answer = timeout(LONGEST_READ * patience, answer).await;
        answer
            .unwrap_or_else(|_| Err(anyhow!("no answer")))
            .with_context(|| format!("read {key}"))
    }
}

/// The bytes of `range` out of blocks that begin at these places, which are in order.
fn slice(blocks: &[(u64, Bytes)], range: &Range<u64>) -> Option<Bytes> {
    let (start, block) = &blocks[blocks
        .partition_point(|(start, _)| *start <= range.start)
        .checked_sub(1)?];
    let from = usize::try_from(range.start - start).ok()?;
    let to = usize::try_from(range.end - start).ok()?;
    (to <= block.len()).then(|| block.slice(from..to))
}

/// What stays of a file once read: its index, where the blocks of its keys lie, and its first read.
#[derive(Debug)]
struct Opened {
    index: ArrowReaderMetadata,
    keys: Vec<KeyPage>,
    tail: Bytes,
    tail_start: u64,
}

/// One block of a file's keys.
#[derive(Debug)]
struct KeyPage {
    first: String,
    last: String,
    rows: Range<usize>,
}

impl Opened {
    /// The file whose bytes from `tail_start` to its end are `tail`.
    fn of(tail_start: u64, tail: Bytes) -> anyhow::Result<Self> {
        let size = tail_start + u64::try_from(tail.len())?;
        let mut footer = ParquetMetaDataPushDecoder::try_new(size)?
            .with_page_index_policy(PageIndexPolicy::Required);
        footer.push_range(tail_start..size, tail.clone())?;
        let DecodeResult::Data(index) = footer.try_decode()? else {
            bail!("its first read has not its whole index");
        };
        ensure!(
            index.num_row_groups() == 1,
            "it has {} row groups",
            index.num_row_groups()
        );
        let group = index.row_group(0);
        let column = group
            .columns()
            .iter()
            .position(|column| column.column_path().string() == KEY);
        let column = column.context("it has no column `key`")?;
        let pages = index.page_index().context("it has no page index")?;
        let bounds = pages
            .column_index(0, column)
            .context("its keys have no index")?;
        ensure!(
            bounds.get_boundary_order() == Some(BoundaryOrder::ASCENDING),
            "its keys are not in order"
        );
        let ColumnIndexMetaData::BYTE_ARRAY(bounds) = bounds else {
            bail!("its keys are no text");
        };
        let places = pages
            .page_locations(0, column)
            .context("its keys' blocks have no place")?;
        let starts = places
            .iter()
            .map(|page| page.first_row_index)
            .chain([group.num_rows()]);
        let starts = starts.map(usize::try_from).collect::<Result<Vec<_>, _>>()?;
        let text = |bound: Option<&[u8]>| {
            anyhow::Ok(std::str::from_utf8(bound.context("a block has no key")?)?.to_owned())
        };
        let keys = starts
            .windows(2)
            .enumerate()
            .map(|(page, rows)| {
                Ok(KeyPage {
                    first: text(bounds.min_value(page))?,
                    last: text(bounds.max_value(page))?,
                    rows: rows[0]..rows[1],
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let index = ArrowReaderMetadata::try_new(Arc::new(index), ArrowReaderOptions::new())?;
        Ok(Self {
            index,
            keys,
            tail,
            tail_start,
        })
    }

    /// A decoder of the rows `wanted`, unless no block can hold one.
    fn decoder(
        &self,
        wanted: Vec<Keys>,
        columns: &[&str],
    ) -> anyhow::Result<Option<ParquetPushDecoder>> {
        for column in columns {
            self.index.schema().field_with_name(column)?;
        }
        let mut pages: Vec<Range<usize>> = Vec::new();
        let mut whole = true;
        for keys in &wanted {
            let span = keys.among(&self.keys, |page| (page.first.as_str(), page.last.as_str()));
            whole &= self.keys[span.clone()]
                .iter()
                .all(|page| keys.place(&page.first).is_eq() && keys.place(&page.last).is_eq());
            match pages.last_mut() {
                Some(last) if span.start < last.end => last.end = last.end.max(span.end),
                _ if span.is_empty() => {}
                _ => pages.push(span),
            }
        }
        if pages.is_empty() {
            return Ok(None);
        }
        let rows = pages
            .iter()
            .map(|span| self.keys[span.start].rows.start..self.keys[span.end - 1].rows.end);
        let all = self.keys.last().map_or(0, |page| page.rows.end);
        let schema = self.index.parquet_schema();
        let mut decoder = ParquetPushDecoderBuilder::new_with_metadata(self.index.clone())
            .with_projection(ProjectionMask::columns(schema, columns.iter().copied()))
            .with_row_selection(RowSelection::from_consecutive_ranges(rows, all));
        if !whole {
            let keys = ProjectionMask::columns(schema, [KEY]);
            let filter = ArrowPredicateFn::new(keys, move |rows| Ok(kept(&wanted, &rows)));
            decoder = decoder.with_row_filter(RowFilter::new(vec![Box::new(filter)]));
        }
        Ok(Some(decoder.build()?))
    }
}

/// Which of the rows have a key wanted. Their one column is the keys, in order.
fn kept(wanted: &[Keys], rows: &RecordBatch) -> BooleanArray {
    let keys: Vec<&str> = rows.column(0).as_string::<i32>().iter().flatten().collect();
    let mut kept = vec![false; keys.len()];
    for one in wanted {
        kept[one.among(&keys, |key| (*key, *key))].fill(true);
    }
    kept.into()
}
