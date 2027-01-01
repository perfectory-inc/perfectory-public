//! The files 온비드's details name: photos, appraisals, maps and attachments. Each is stored once by its content, and the
//! line that named it by address names it by hash, which the Silver media index reads.
//!
//! The photo a detail names is a thumbnail. Its original is asked for by the contract's rule and written beside it.
//! A paper (an appraisal, a notice's attachment, any PDF) is kept as received whatever its kind, and the edge does not
//! serve it.
//!
//! The line also keeps the address of each file it names ([`FILES`]), so a detail asked again does not bring again a file
//! whose address still announces the size of the one held.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    },
};

use anyhow::{ensure, Context as _};
use collection_domain::CollectionError;
use foundation_publisher_core::provider_outcome::is_blocked;
use foundation_shared_kernel::{MediaFormat, ObjectKeyPrefix};
use futures_util::StreamExt as _;
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use crate::{
    http::{files_client, gone, refused},
    media_store::{
        spool_response, store_spooled_received, store_spooled_shown, MediaStore, Stored,
        StoredMedia,
    },
    seen::Seen,
    spec::{MediaRules, Spec},
};

/// The key beside a list (`<field>Original`) naming the originals of its thumbnails.
const ORIGINAL: &str = "Original";

/// The key of a line that holds what was stored of each address, beside the answer. The collector before the engine wrote
/// none, and stored pictures and PDF alone.
const FILES: &str = "files";

/// The item that keeps what was stored of `url`.
fn file_of(url: &str) -> String {
    format!("file {url}")
}

/// What a landed line tells of the files it names.
pub fn told_files(line: &JsonValue) -> impl Iterator<Item = (String, String)> + '_ {
    let files = line[FILES].as_object().into_iter().flatten();
    files.map(|(url, facts)| (file_of(url), facts.to_string()))
}

/// Whether every kind of paper `line` names would have been stored: what such a line lacks did not come.
pub fn kept_every_kind(line: &JsonValue) -> bool {
    line[FILES].is_object()
}

/// The file `seen` holds of `url`, when its size tells its content. A raster no screen reads (kept beside its display
/// master) has the size of every picture as wide and high, and an old 한글 or Office file grows by whole sectors.
fn held(seen: &Seen, url: &str) -> Option<StoredMedia> {
    let facts: JsonValue = serde_json::from_str(seen.get(&file_of(url))?).ok()?;
    if facts["source_sha256"].is_string()
        || matches!(facts["media_format"].as_str()?, "hwp" | "bin")
    {
        return None;
    }
    let text = |name: &str| facts[name].as_str().map(str::to_owned);
    Some(StoredMedia {
        sha256: text("sha256")?,
        media_format: text("media_format")?,
        size_bytes: facts["size_bytes"].as_u64()?,
        longest_px: None,
        source: None,
    })
}

/// The contract's `media`, as far as the collector reads it.
#[derive(Clone, Deserialize)]
pub struct Contract {
    object_prefix: String,
    fields: Fields,
}

/// Which fields of an answer name files, by shape; the value is the Silver index's kind.
#[derive(Clone, Deserialize)]
struct Fields {
    /// `[{urlAdr}]`.
    list: BTreeMap<String, String>,
    /// Addresses joined by `|`.
    pipe: BTreeMap<String, String>,
    /// The lists whose files are thumbnails.
    originals: BTreeMap<String, OriginalRule>,
    /// The lists whose files are papers.
    papers: BTreeSet<String>,
}

/// How a thumbnail's address becomes its original's: on a path that ends with `path_suffix`, each `query` key is set.
#[derive(Clone, Deserialize)]
struct OriginalRule {
    path_suffix: String,
    query: BTreeMap<String, String>,
    /// The longest side of the provider's thumbnails: an original is larger.
    thumbnail_longest_px: u32,
}

impl OriginalRule {
    /// The original's address; none when the rule does not hold of `url` or changes nothing.
    fn of(&self, url: &str) -> Option<String> {
        let mut parsed = Url::parse(url).ok()?;
        if !parsed.path().ends_with(&self.path_suffix) {
            return None;
        }
        let kept: Vec<_> = parsed
            .query_pairs()
            .filter(|(key, _)| !self.query.contains_key(key.as_ref()))
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        parsed
            .query_pairs_mut()
            .clear()
            .extend_pairs(kept)
            .extend_pairs(&self.query);
        let original = parsed.to_string();
        (original != url).then_some(original)
    }
}

impl Contract {
    /// Where the media store keeps its files.
    pub fn prefix(&self) -> anyhow::Result<ObjectKeyPrefix> {
        ObjectKeyPrefix::parse(&self.object_prefix).context("media.object_prefix")
    }

    /// Whether every file `item`, a landed answer's row, names is stored. A thumbnail without an original is not: the
    /// provider has none, or it did not come.
    pub fn all_stored(&self, item: &JsonValue) -> bool {
        let sequences = |field: String| -> BTreeSet<u64> {
            let stored = item[field.as_str()].as_array().into_iter().flatten();
            stored
                .filter_map(|file| file["sequence"].as_u64())
                .collect()
        };
        let all_in = |stored: &BTreeSet<u64>, count: usize| {
            (0..count as u64).all(|sequence| stored.contains(&sequence))
        };
        let lists = self.fields.list.keys().all(|field| {
            let files = item[field.as_str()].as_array().into_iter().flatten();
            files
                .filter(|file| {
                    file["urlAdr"]
                        .as_str()
                        .is_some_and(|url| !url.trim().is_empty())
                })
                .all(|file| file["sha256"].is_string())
        });
        let pipes = self.fields.pipe.keys().all(|field| {
            all_in(
                &sequences(format!("{field}Media")),
                addresses(&item[field.as_str()]).len(),
            )
        });
        let originals = self.fields.originals.keys().all(|field| {
            let count = item[field.as_str()].as_array().map_or(0, Vec::len);
            all_in(&sequences(format!("{field}{ORIGINAL}")), count)
        });
        lists && pipes && originals
    }
}

/// The media side of one API.
pub struct Media {
    rules: MediaRules,
    fields: Fields,
    prefix: ObjectKeyPrefix,
    client: reqwest::Client,
    /// What became of the files asked for, by its name, and the bytes stored.
    became: Mutex<BTreeMap<&'static str, u64>>,
    /// How many answers in a row had every file they name refused, and why the last was.
    refused: Mutex<(usize, String)>,
}

impl Media {
    pub fn of(spec: &Spec, contract: Contract) -> anyhow::Result<Self> {
        let rules = spec.media.clone().context("source.yaml says no media")?;
        Ok(Self {
            client: files_client(&spec.user_agent, &rules)?,
            prefix: contract.prefix()?,
            fields: contract.fields,
            rules,
            became: Mutex::default(),
            refused: Mutex::default(),
        })
    }

    /// How many answers in a row had every file they name refused, and why the last was. One alone may be its files' own
    /// matter; when they go on, the provider refuses the collector.
    pub fn refused(&self) -> (usize, String) {
        let refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        refused.clone()
    }

    /// What became of the files asked for so far, for the run's log.
    pub fn became(&self) -> JsonValue {
        json!(*self.became.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn count(&self, became: &'static str, bytes_stored: u64) {
        let mut counts = self.became.lock().unwrap_or_else(PoisonError::into_inner);
        *counts.entry(became).or_default() += 1;
        *counts.entry("bytes_stored").or_default() += bytes_stored;
    }

    /// Stores the files the answer of `line` names, and returns the line that names them by hash and says what was stored of
    /// each address; none when the answer holds no row. A file that does not come leaves its address, so the answer is not
    /// whole and is asked again.
    pub async fn stored(&self, line: &str, seen: &Seen, store: MediaStore<'_>) -> Option<String> {
        let mut record: JsonValue = serde_json::from_str(line).ok()?;
        let mut answer: JsonValue = serde_json::from_str(record["body"].as_str()?).ok()?;
        let items = answer.pointer_mut("/body/items/item")?;
        let items = match items {
            JsonValue::Array(items) => items.as_mut_slice(),
            item => std::slice::from_mut(item),
        };
        let files = self.files(items, seen, store).await;
        let mut changed = false;
        for item in items {
            changed |= self.name_by_hash(item, &files);
        }
        if changed {
            record["body"] = serde_json::to_string(&answer).ok()?.into();
        }
        record[FILES] = files
            .iter()
            .map(|(url, file)| (url.clone(), facts(file).into()))
            .collect::<serde_json::Map<_, _>>()
            .into();
        serde_json::to_string(&record).ok()
    }

    /// The stored files of `items`, by address.
    async fn files(
        &self,
        items: &[JsonValue],
        seen: &Seen,
        store: MediaStore<'_>,
    ) -> HashMap<String, StoredMedia> {
        // An address, and the longest side of the thumbnail when it is an original's.
        let mut wanted: BTreeMap<String, Option<u32>> = BTreeMap::new();
        let mut papers = BTreeSet::new();
        for item in items {
            for field in self.fields.list.keys().chain(self.fields.pipe.keys()) {
                for url in addresses(&item[field.as_str()]) {
                    if !self.is_the_providers(&url) {
                        continue;
                    }
                    if let Some(rule) = self.fields.originals.get(field) {
                        if let Some(original) = rule.of(&url) {
                            wanted.insert(original, Some(rule.thumbnail_longest_px));
                        }
                    }
                    if self.fields.papers.contains(field) {
                        papers.insert(url.clone());
                    }
                    wanted.insert(url, None);
                }
            }
        }
        let (refusal, came) = (Mutex::new(None), AtomicBool::new(false));
        let (refused, came_one) = (&refusal, &came);
        let files = futures_util::stream::iter(wanted)
            .map(|(url, thumbnail)| (papers.contains(&url), url, thumbnail))
            .map(|(is_paper, url, thumbnail)| async move {
                let stored = self.store(&url, is_paper, held(seen, &url), store).await;
                came_one.fetch_or(stored.is_ok(), Ordering::Relaxed);
                let (became, file) = match stored {
                    Ok(Stored::New(file)) => ("stored", Some(file)),
                    Ok(Stored::Deduplicated(file)) => ("deduplicated", Some(file)),
                    Ok(Stored::Oversize) => ("oversize", None),
                    Ok(Stored::UnknownFormat) => ("no_file", None),
                    Ok(Stored::Gone) => ("gone", None),
                    Err(error) if is_blocked(&error) => {
                        let mut refused = refused.lock().unwrap_or_else(PoisonError::into_inner);
                        *refused = Some(format!("{error}"));
                        ("refused", None)
                    }
                    Err(error) => {
                        tracing::warn!(error = %format!("{error:#}"), "a file did not come");
                        ("failed", None)
                    }
                };
                let stored = file.as_ref().filter(|_| became == "stored");
                self.count(became, stored.map_or(0, |file| file.size_bytes));
                let file = file?;
                // An image no larger than the thumbnail: the rule no longer reaches originals. One whose size cannot be
                // told is let through.
                let is_thumbnail = thumbnail
                    .zip(file.longest_px)
                    .is_some_and(|(thumbnail, longest)| longest <= thumbnail);
                (!is_thumbnail).then_some((url, file))
            })
            .buffer_unordered(self.rules.at_once)
            .filter_map(|file| async { file })
            .collect()
            .await;
        let mut in_a_row = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        match refusal.into_inner().unwrap_or_else(PoisonError::into_inner) {
            _ if came.into_inner() => in_a_row.0 = 0,
            Some(why) => *in_a_row = (in_a_row.0 + 1, why),
            None => {}
        }
        files
    }

    /// Only the provider's own host is asked: an answer cannot send the collector elsewhere.
    fn is_the_providers(&self, url: &str) -> bool {
        Url::parse(url).is_ok_and(|url| {
            url.host_str()
                .is_some_and(|host| host.eq_ignore_ascii_case(&self.rules.host))
        })
    }

    async fn store(
        &self,
        url: &str,
        is_paper: bool,
        held: Option<StoredMedia>,
        store: MediaStore<'_>,
    ) -> anyhow::Result<Stored> {
        let response = self.client.get(url).send().await;
        let response = response.map_err(|error| error.without_url())?;
        let status = response.status();
        let blocked = |why: String| CollectionError::ProviderAcquisitionBlocked(why);
        if refused(status) {
            return Err(blocked(format!("a file answered HTTP {status}")).into());
        }
        if gone(status) {
            return Ok(Stored::Gone);
        }
        ensure!(status.is_success(), "a file answered HTTP {status}");
        let cap = self.rules.max_file_bytes;
        if response.content_length().is_some_and(|bytes| bytes > cap) {
            return Ok(Stored::Oversize);
        }
        // Told before the body is read: dropping the response leaves it unread.
        let held = held.filter(|held| response.content_length() == Some(held.size_bytes));
        if let Some(held) = held {
            return Ok(Stored::Deduplicated(held));
        }
        let spooled = spool_response(response, cap).await?;
        if spooled.is_refusal() {
            let why = "a file answered a page that asks to sign in".to_owned();
            return Err(blocked(why).into());
        }
        if spooled.is_no_file() {
            return Ok(Stored::UnknownFormat);
        }
        if is_paper || spooled.format == MediaFormat::Pdf {
            return store_spooled_received(&spooled, &self.prefix, store).await;
        }
        store_spooled_shown(&spooled, &self.prefix, store).await
    }

    /// Names the stored files of one row, and returns whether there was any: an entry of a list by its hash instead of its
    /// address, a joined field's files in `<field>Media` and a thumbnail's original in `<field>Original`, by their place.
    fn name_by_hash(&self, item: &mut JsonValue, files: &HashMap<String, StoredMedia>) -> bool {
        let mut beside = Vec::new();
        for field in self.fields.pipe.keys() {
            let urls = addresses(&item[field.as_str()]);
            let named = urls.iter().enumerate();
            let named = named.filter_map(|(at, url)| Some(at_its_place(at, files.get(url)?)));
            beside.push((format!("{field}Media"), named.collect()));
        }
        for (field, rule) in &self.fields.originals {
            let mut named = Vec::new();
            let thumbnails = item[field.as_str()].as_array().into_iter().flatten();
            for (sequence, entry) in thumbnails.enumerate() {
                let url = entry["urlAdr"].as_str().unwrap_or_default().trim();
                let Some(original) = rule.of(url).and_then(|original| files.get(&original)) else {
                    continue;
                };
                // The same bytes: the thumbnail is the original already.
                if files
                    .get(url)
                    .is_none_or(|file| file.sha256 != original.sha256)
                {
                    named.push(at_its_place(sequence, original));
                }
            }
            beside.push((format!("{field}{ORIGINAL}"), named));
        }
        let mut changed = false;
        for (field, named) in beside {
            if !named.is_empty() {
                item[field.as_str()] = JsonValue::Array(named);
                changed = true;
            }
        }
        for field in self.fields.list.keys() {
            let entries = item
                .get_mut(field.as_str())
                .and_then(JsonValue::as_array_mut);
            for entry in entries.into_iter().flatten() {
                let file = entry["urlAdr"]
                    .as_str()
                    .and_then(|url| files.get(url.trim()));
                if let (Some(file), Some(entry)) = (file, entry.as_object_mut()) {
                    entry.insert(
                        "urlAdr".to_owned(),
                        format!("sha256:{}", file.sha256).into(),
                    );
                    entry.extend(facts(file));
                    changed = true;
                }
            }
        }
        changed
    }
}

/// The addresses a field holds, in order.
fn addresses(value: &JsonValue) -> Vec<String> {
    let texts: Vec<&str> = match value {
        JsonValue::String(text) => text.split('|').collect(),
        JsonValue::Array(entries) => entries
            .iter()
            .filter_map(|entry| entry.as_str().or_else(|| entry["urlAdr"].as_str()))
            .collect(),
        _ => Vec::new(),
    };
    texts
        .into_iter()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
        .collect()
}

fn at_its_place(sequence: usize, file: &StoredMedia) -> JsonValue {
    let mut named = serde_json::Map::from_iter([("sequence".to_owned(), sequence.into())]);
    named.extend(facts(file));
    named.into()
}

/// What the Silver index reads of a stored file; of a display master, the file it was made from too.
fn facts(file: &StoredMedia) -> serde_json::Map<String, JsonValue> {
    let mut facts = serde_json::Map::from_iter([
        ("sha256".to_owned(), json!(file.sha256)),
        ("media_format".to_owned(), json!(file.media_format)),
        ("size_bytes".to_owned(), json!(file.size_bytes)),
    ]);
    if let Some(source) = &file.source {
        facts.insert("source_sha256".to_owned(), json!(source.sha256));
        facts.insert("source_media_format".to_owned(), json!(source.media_format));
        facts.insert("source_size_bytes".to_owned(), json!(source.size_bytes));
    }
    facts
}
