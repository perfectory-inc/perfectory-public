//! `reconcile-media`: the shared content-addressed media store (`<object_prefix>/display/sha256/`,
//! data-go-kr-onbid.contract.json `media`) against every table that names its keys, as the Dagster
//! lane `media_reconcile`: the Silver indexes of `media.reconcile.index_tables`, a
//! row a `(sha256, media_format)`, and the tables of `media.reconcile.key_list_tables`, whose JSON
//! column holds a list of object keys, or with `hashed` a list of entries naming theirs by
//! `sha256` and `media_format` (an announcement's attachments).
//!
//! - missing: an index names a key R2 does not hold, a broken photo. The collector stores a file
//!   before the Bronze line that names it, and the listing is taken after the indexes are read, so a
//!   missing key gets no grace.
//! - orphan: R2 holds a key no index row names (or a key that is no media key), older than
//!   `orphan_min_age_hours`. A younger one's line may still be on its way to Silver: on 2026-10-26 a
//!   collector stopped at its time limit after storing photos and before committing their lines.
//!   The run deletes none: `kept_orphans` of them are known and kept (the contract says what they are), and only
//!   what is past that number, `orphans_new`, fails its check.
//!
//! The files the tables of `media.reconcile.received_tables` name are kept as received, under
//! `<object_prefix>/received/sha256/`, which the edge does not serve. One that store lacks and the served store holds is
//! copied there, create-only, and the served store's copy stays (`served_copies_left`); one neither holds is missing.
//! A file the other indexes name that only the received store holds is a paper no screen opens (`received_only`).
//!
//! Every run reads the indexes at their heads (a few hundred thousand keys, one `DuckDB` query each)
//! and lists the prefix (about one call per thousand objects; the keys are hashes, so the listing
//! cannot be narrowed). It keeps nothing between runs and writes those copies alone; the counts are the lane's summary
//! checks.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use chrono::{DateTime, Duration, Utc};
use foundation_outbox::object_storage::{
    CreateOnlyCopyObjectRequest, ObjectStorageStreamingService as _, R2InventoryObject,
    R2InventoryRequest, R2ObjectStorageConfig, SINGLE_COPY_MAX_BYTES,
};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::code_change;
use foundation_publisher_core::lakehouse_catalog::contract_table;
use futures_util::StreamExt as _;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use crate::lakehouse_reader::LakehouseReader;

/// How many missing and orphan keys a run's summary names (the counts are whole).
const SAMPLE: usize = 20;
/// How many orphan keys a run's summary names for each day and extension, to open and tell whose.
const DAY_SAMPLE: usize = 3;

/// How many files are copied at once: each is one request the store answers without the bytes passing here.
const AT_ONCE: usize = 16;

/// The store and its indexes, from the collector's contract.
#[derive(Debug, PartialEq, Eq)]
struct Store {
    prefix: String,
    received_prefix: String,
    index_tables: Vec<String>,
    received_tables: Vec<String>,
    key_list_tables: BTreeMap<String, KeyList>,
    orphan_min_age_hours: i64,
    kept_orphans: usize,
}

/// Where a table's rows list object keys: a JSON column and the path of the list in it.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct KeyList {
    column: String,
    path: String,
    /// The list's entries are objects naming a stored file by `sha256` and `media_format`, not keys.
    #[serde(default)]
    hashed: bool,
}

impl KeyList {
    /// The distinct keys the rows of `source` list, as `key` (or, `hashed`, as `sha256` and
    /// `media_format`; an entry without a hash stored nothing). The column and the path come from
    /// the contract and go into SQL, so they are names and `$` or a dotted path only.
    fn query(&self, source: &str) -> anyhow::Result<String> {
        let name = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        ensure!(
            name(&self.column)
                && (self.path == "$"
                    || self
                        .path
                        .strip_prefix("$.")
                        .is_some_and(|path| path.split('.').all(name))),
            "a key list must name a column and a dotted path: {self:?}"
        );
        if self.hashed {
            return Ok(format!(
                "SELECT DISTINCT json_extract_string(entry, '$.sha256') AS sha256, \
                 json_extract_string(entry, '$.media_format') AS media_format \
                 FROM (SELECT unnest(json_extract({}, '{}[*]')) AS entry FROM {source}) \
                 WHERE json_extract_string(entry, '$.sha256') IS NOT NULL",
                self.column, self.path
            ));
        }
        Ok(format!(
            "SELECT DISTINCT key FROM (SELECT unnest(json_extract_string({}, '{}[*]')) AS key FROM {source}) \
             WHERE key IS NOT NULL",
            self.column, self.path
        ))
    }
}

#[derive(Deserialize)]
struct IndexRow {
    sha256: String,
    media_format: String,
}

#[derive(Deserialize)]
struct ListedRow {
    key: String,
}

fn store() -> anyhow::Result<Store> {
    #[derive(Deserialize)]
    struct Contract {
        media: Media,
    }
    #[derive(Deserialize)]
    struct Media {
        object_prefix: String,
        reconcile: Reconcile,
    }
    #[derive(Deserialize)]
    struct Reconcile {
        index_tables: Vec<String>,
        received_tables: Vec<String>,
        #[serde(default)]
        key_list_tables: BTreeMap<String, KeyList>,
        orphan_min_age_hours: i64,
        kept_orphans: usize,
    }
    let contract: Contract = serde_json::from_str(collect::sources::onbid::CONTRACT)
        .context("data-go-kr-onbid.contract.json media does not parse")?;
    let media = contract.media;
    ensure!(
        !media.reconcile.index_tables.is_empty(),
        "media.reconcile names no index table"
    );
    Ok(Store {
        prefix: format!(
            "{}/display/sha256/",
            media.object_prefix.trim_end_matches('/')
        ),
        received_prefix: format!(
            "{}/received/sha256/",
            media.object_prefix.trim_end_matches('/')
        ),
        index_tables: media.reconcile.index_tables,
        received_tables: media.reconcile.received_tables,
        key_list_tables: media.reconcile.key_list_tables,
        orphan_min_age_hours: media.reconcile.orphan_min_age_hours,
        kept_orphans: media.reconcile.kept_orphans,
    })
}

/// The object key an index row names; an error for a row that names none.
fn key_of(prefix: &str, sha256: &str, media_format: &str) -> anyhow::Result<String> {
    ensure!(
        sha256.len() == 64
            && sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && !media_format.is_empty()
            && media_format
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
        "an index row names no media key: {sha256:?} {media_format:?}"
    );
    Ok(format!("{prefix}{sha256}.{media_format}"))
}

/// A listed object key of the store, checked as [`key_of`] checks an index row's; `None` for a key of
/// another store, which this one does not hold.
fn listed_key(prefix: &str, key: &str) -> anyhow::Result<Option<String>> {
    let Some(name) = key.strip_prefix(prefix) else {
        return Ok(None);
    };
    let (sha256, media_format) = name
        .split_once('.')
        .with_context(|| format!("a listed key names no media key: {key:?}"))?;
    key_of(prefix, sha256, media_format).map(Some)
}

/// What one listing says of the referenced keys.
#[derive(Debug, Default, PartialEq, Eq)]
struct Verdict {
    missing: Vec<String>,
    orphans: Vec<String>,
    orphan_bytes: i64,
    /// The orphans counted by the day R2 wrote them and their extension (`2026-10-26 pdf`): a day's
    /// batch is one incident, a source's format tells whose.
    orphans_by_day: BTreeMap<String, usize>,
    /// A few of each day's orphans by name.
    orphan_sample_by_day: BTreeMap<String, Vec<String>>,
    young_unreferenced: usize,
}

/// The referenced keys the listing lacks, and the listed keys none references that are older than
/// `cutoff`. An object R2 gives no time for is old enough: nothing says its line is still on its way.
fn compare<'a>(
    referenced: &BTreeSet<String>,
    listed: impl IntoIterator<Item = &'a R2InventoryObject>,
    cutoff: DateTime<Utc>,
) -> anyhow::Result<Verdict> {
    let mut verdict = Verdict::default();
    let mut seen = BTreeSet::new();
    for object in listed {
        if referenced.contains(&object.key) {
            seen.insert(object.key.as_str());
            continue;
        }
        let modified = object
            .last_modified
            .as_deref()
            .map(DateTime::parse_from_rfc3339)
            .transpose()
            .with_context(|| format!("R2 gave {} a time that is not RFC 3339", object.key))?;
        if modified.is_some_and(|modified| modified > cutoff) {
            verdict.young_unreferenced += 1;
            continue;
        }
        let day = modified.map_or_else(
            || "unknown".to_owned(),
            |time| time.date_naive().to_string(),
        );
        let extension = object
            .key
            .rsplit_once('.')
            .map_or("none", |(_, extension)| extension);
        let group = format!("{day} {extension}");
        let sample = verdict
            .orphan_sample_by_day
            .entry(group.clone())
            .or_default();
        if sample.len() < DAY_SAMPLE {
            sample.push(object.key.clone());
        }
        *verdict.orphans_by_day.entry(group).or_default() += 1;
        verdict.orphans.push(object.key.clone());
        verdict.orphan_bytes += object.size_bytes;
    }
    verdict.missing = referenced
        .iter()
        .filter(|key| !seen.contains(key.as_str()))
        .cloned()
        .collect();
    verdict.orphans.sort();
    Ok(verdict)
}

/// The files kept as received that the received store lacks: those the served store holds, to copy, and those neither
/// holds.
#[derive(Debug, Default, PartialEq, Eq)]
struct Received {
    owed: Vec<CreateOnlyCopyObjectRequest>,
    missing: Vec<String>,
}

fn received(
    store: &Store,
    names: &BTreeSet<String>,
    held: &[R2InventoryObject],
    served: &[R2InventoryObject],
) -> anyhow::Result<Received> {
    let held: BTreeSet<&str> = held.iter().map(|object| object.key.as_str()).collect();
    let served: BTreeMap<&str, i64> = served
        .iter()
        .map(|object| (object.key.as_str(), object.size_bytes))
        .collect();
    let mut found = Received::default();
    for name in names {
        let destination_key = format!("{}{name}", store.received_prefix);
        if held.contains(destination_key.as_str()) {
            continue;
        }
        let source_key = format!("{}{name}", store.prefix);
        match served.get(source_key.as_str()) {
            None => found.missing.push(destination_key),
            Some(size_bytes) => found.owed.push(CreateOnlyCopyObjectRequest {
                size_bytes: u64::try_from(*size_bytes)
                    .with_context(|| format!("R2 gave {source_key} no size"))?,
                source_key,
                destination_key,
                single_copy_max_bytes: SINGLE_COPY_MAX_BYTES,
            }),
        }
    }
    Ok(found)
}

/// Takes from the served store's missing keys the files the received store holds, and says how many they were.
fn leave_received(store: &Store, missing: &mut Vec<String>, held: &[R2InventoryObject]) -> usize {
    let held: BTreeSet<&str> = held
        .iter()
        .filter_map(|object| object.key.strip_prefix(&store.received_prefix))
        .collect();
    let all = missing.len();
    missing.retain(|key| {
        key.strip_prefix(&store.prefix)
            .is_none_or(|name| !held.contains(name))
    });
    all - missing.len()
}

/// Copies what the received store lacks inside the bucket; the keys that were not copied, which are missing still.
async fn copy_owed(owed: Vec<CreateOnlyCopyObjectRequest>) -> anyhow::Result<Vec<String>> {
    if owed.is_empty() {
        return Ok(Vec::new());
    }
    let objects = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::from_env()
            .context("the received files are copied with the lane's write pair")?,
    );
    let mut copies = futures_util::stream::iter(owed)
        .map(|request| {
            let objects = &objects;
            async move {
                let key = request.destination_key.clone();
                (key, objects.copy_object_create_only(request).await)
            }
        })
        .buffered(AT_ONCE);
    let mut failed = Vec::new();
    while let Some((key, copied)) = copies.next().await {
        if let Err(error) = copied {
            eprintln!("media-reconcile: {key}: {error:#}");
            failed.push(key);
        }
    }
    Ok(failed)
}

/// Reads the indexes, lists the store and reports what disagrees.
///
/// # Errors
/// The contract does not parse, an index cannot be read or holds a row that names no key, or R2
/// cannot be listed.
pub async fn run() -> anyhow::Result<()> {
    let store = store()?;
    // Every run reads everything, so a code change owes nothing more than a run.
    let rebuild = code_change::rebuild()?;
    let reader = LakehouseReader::open(&std::env::temp_dir()).await?;
    let mut referenced = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut foreign = 0_usize;
    let mut tables = serde_json::Map::new();
    let lists = store
        .key_list_tables
        .iter()
        .map(|(table, list)| (table, Some(list)));
    for (table, list) in store
        .index_tables
        .iter()
        .chain(&store.received_tables)
        .map(|table| (table, None))
        .chain(lists)
    {
        let Some(head) = reader
            .main_snapshot(contract_table(table)?)
            .await?
            .flatten()
        else {
            tables.insert(table.clone(), json!({"snapshot_id": null, "keys": 0}));
            continue;
        };
        let source = foundation_publisher_silver::duckdb_parquet_stage::table_at(
            table,
            lakehouse_infrastructure::SnapshotPin::head(head),
        )?;
        let mut keys = 0_usize;
        match list {
            None if store.received_tables.contains(table) => reader.each_row(
                &format!("SELECT DISTINCT sha256, media_format FROM {source}"),
                |row: IndexRow| {
                    names.insert(key_of("", &row.sha256, &row.media_format)?);
                    keys += 1;
                    Ok(())
                },
            ),
            None => reader.each_row(
                &format!("SELECT DISTINCT sha256, media_format FROM {source}"),
                |row: IndexRow| {
                    referenced.insert(key_of(&store.prefix, &row.sha256, &row.media_format)?);
                    keys += 1;
                    Ok(())
                },
            ),
            Some(list) if list.hashed => reader.each_row(&list.query(&source)?, |row: IndexRow| {
                referenced.insert(key_of(&store.prefix, &row.sha256, &row.media_format)?);
                keys += 1;
                Ok(())
            }),
            Some(list) => reader.each_row(&list.query(&source)?, |row: ListedRow| {
                match listed_key(&store.prefix, &row.key)? {
                    Some(key) => {
                        referenced.insert(key);
                        keys += 1;
                    }
                    None => foreign += 1,
                }
                Ok(())
            }),
        }
        .with_context(|| format!("failed to read the media keys of {table}"))?;
        tables.insert(table.clone(), json!({"snapshot_id": head, "keys": keys}));
    }
    // Listed after the indexes were read, so a key a load named before the listing is in it.
    let objects = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("the media store is listed with the lane's read pair")?,
    );
    let listing = objects
        .inventory_audit(R2InventoryRequest::new(Some(&store.prefix), Some(1000))?)
        .await
        .with_context(|| format!("failed to list {}", store.prefix))?;
    let kept = objects
        .inventory_audit(R2InventoryRequest::new(
            Some(&store.received_prefix),
            Some(1000),
        )?)
        .await
        .with_context(|| format!("failed to list {}", store.received_prefix))?;
    let Received { owed, missing } = received(&store, &names, kept.objects(), listing.objects())?;
    let owed_files = owed.len();
    let failed = copy_owed(owed).await?;
    let copied = owed_files - failed.len();
    // A file kept as received that no table shows is no orphan of the served store: its copy there is left as it is.
    let (left, listed): (Vec<_>, Vec<_>) = listing.objects().iter().partition(|object| {
        !referenced.contains(&object.key)
            && object
                .key
                .strip_prefix(&store.prefix)
                .is_some_and(|name| names.contains(name))
    });
    let cutoff = Utc::now() - Duration::hours(store.orphan_min_age_hours);
    let mut verdict = compare(&referenced, listed, cutoff)?;
    let received_only = leave_received(&store, &mut verdict.missing, kept.objects());
    verdict.missing.extend(missing);
    verdict.missing.extend(failed);
    let mut summary = json!({
        "prefix": store.prefix,
        "tables": tables,
        "referenced_keys": referenced.len(),
        "keys_of_other_stores": foreign,
        "listed_objects": listing.objects().len(),
        "received_keys": names.len(),
        "received_objects": kept.objects().len(),
        "received_only": received_only,
        "copied": copied,
        "served_copies_left": left.len(),
        "list_requests": listing.list_request_count() + kept.list_request_count(),
        "missing": verdict.missing.len(),
        "orphans": verdict.orphans.len(),
        "orphans_new": verdict.orphans.len().saturating_sub(store.kept_orphans),
        "orphan_bytes": verdict.orphan_bytes,
        "orphans_by_day": verdict.orphans_by_day,
        "orphan_sample_by_day": verdict.orphan_sample_by_day,
        "young_unreferenced": verdict.young_unreferenced,
        "orphan_min_age_hours": store.orphan_min_age_hours,
        "missing_sample": verdict.missing.iter().take(SAMPLE).collect::<Vec<_>>(),
        "orphan_sample": verdict.orphans.iter().take(SAMPLE).collect::<Vec<_>>(),
    });
    if let (Some(version), JsonValue::Object(fields)) = (rebuild, &mut summary) {
        fields.insert(code_change::REBUILT_UNDER.to_owned(), json!(version));
    }
    println!("media-reconcile {summary}");
    let outcome = if copied == 0 { "unchanged" } else { "changed" };
    foundation_publisher_core::pipes::outcome(outcome, Some(&summary));
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn hash(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn object(key: &str, modified: Option<&str>) -> R2InventoryObject {
        R2InventoryObject {
            key: key.to_owned(),
            size_bytes: 10,
            e_tag: None,
            last_modified: modified.map(str::to_owned),
        }
    }

    #[test]
    fn the_store_and_its_indexes_come_from_the_collector_contract() {
        let store = store().unwrap();
        assert_eq!(store.prefix, "media/display/sha256/");
        assert_eq!(store.received_prefix, "media/received/sha256/");
        assert_eq!(
            store.received_tables,
            [
                "silver.industrial_complex_notice_attachment",
                "silver.industrial_land_sale_notice_attachment"
            ]
        );
        assert!(store
            .index_tables
            .contains(&"silver.onbid_real_estate_item_photo".to_owned()));
        assert_eq!(store.orphan_min_age_hours, 48);
    }

    #[test]
    fn a_row_that_names_no_media_key_is_refused() {
        let prefix = "media/display/sha256/";
        assert_eq!(
            key_of(prefix, &hash('a'), "jpg").unwrap(),
            format!("{prefix}{}.jpg", hash('a'))
        );
        assert!(key_of(prefix, "not-a-hash", "jpg").is_err());
        assert!(key_of(prefix, &hash('A'), "jpg").is_err());
        assert!(key_of(prefix, &hash('a'), "").is_err());
        assert!(key_of(prefix, &hash('a'), "../x").is_err());
    }

    #[test]
    fn a_listed_key_is_a_media_key_of_this_store_or_not_its_own() {
        let prefix = "media/display/sha256/";
        let key = format!("{prefix}{}.jpg", hash('e'));
        assert_eq!(listed_key(prefix, &key).unwrap(), Some(key));
        assert_eq!(
            listed_key(prefix, "media/received/sha256/x.bmp").unwrap(),
            None
        );
        assert!(listed_key(prefix, "media/display/sha256/stray").is_err());
    }

    #[test]
    fn a_key_list_reads_one_column_s_list_and_nothing_else() {
        let list = KeyList {
            column: "listing_json".to_owned(),
            path: "$.photos".to_owned(),
            hashed: false,
        };
        assert!(list
            .query("t")
            .unwrap()
            .contains("json_extract_string(listing_json, '$.photos[*]')"));
        let bad = KeyList {
            column: "listing_json".to_owned(),
            path: "$.photos') --".to_owned(),
            hashed: false,
        };
        assert!(bad.query("t").is_err());
        let bad = KeyList {
            column: "a; DROP".to_owned(),
            path: "$.photos".to_owned(),
            hashed: false,
        };
        assert!(bad.query("t").is_err());
        let attachments = KeyList {
            column: "atch_file_list_json".to_owned(),
            path: "$".to_owned(),
            hashed: true,
        };
        let query = attachments.query("t").unwrap();
        assert!(query.contains("json_extract(atch_file_list_json, '$[*]')"));
        assert!(query.contains("AS sha256") && query.contains("AS media_format"));
    }

    #[test]
    fn a_paper_only_the_received_store_holds_is_not_missing() {
        let store = store().unwrap();
        let name = |c| key_of("", &hash(c), "pdf").unwrap();
        let mut missing = ['a', 'b']
            .map(|c| format!("{}{}", store.prefix, name(c)))
            .to_vec();
        let held = [object(
            &format!("{}{}", store.received_prefix, name('a')),
            None,
        )];
        assert_eq!(leave_received(&store, &mut missing, &held), 1);
        assert_eq!(missing, [format!("{}{}", store.prefix, name('b'))]);
    }

    #[test]
    fn a_received_file_is_copied_once_from_the_served_store_or_missing() {
        let store = store().unwrap();
        let name = |c| key_of("", &hash(c), "pdf").unwrap();
        let names = BTreeSet::from([name('a'), name('b'), name('c')]);
        let at = |prefix: &str, c| object(&format!("{prefix}{}", name(c)), None);
        let held = [at(&store.received_prefix, 'a')];
        let served = [
            at(&store.prefix, 'a'),
            at(&store.prefix, 'b'),
            at(&store.prefix, 'd'),
        ];
        let found = received(&store, &names, &held, &served).unwrap();
        assert_eq!(
            found.owed,
            [CreateOnlyCopyObjectRequest {
                source_key: format!("media/display/sha256/{}", name('b')),
                destination_key: format!("media/received/sha256/{}", name('b')),
                size_bytes: 10,
                single_copy_max_bytes: SINGLE_COPY_MAX_BYTES,
            }]
        );
        assert_eq!(
            found.missing,
            [format!("media/received/sha256/{}", name('c'))]
        );
    }

    #[test]
    fn missing_keys_and_old_orphans_are_counted_and_young_ones_wait() {
        let prefix = "media/display/sha256/";
        let named = key_of(prefix, &hash('a'), "jpg").unwrap();
        let lost = key_of(prefix, &hash('b'), "pdf").unwrap();
        let old = key_of(prefix, &hash('c'), "png").unwrap();
        let young = key_of(prefix, &hash('d'), "png").unwrap();
        let referenced = BTreeSet::from([named.clone(), lost.clone()]);
        let cutoff: DateTime<Utc> = "2026-12-17T00:00:00Z".parse().unwrap();
        let listed = [
            object(&named, Some("2026-01-01T00:00:00Z")),
            object(&old, Some("2026-12-16T23:59:59Z")),
            object(&young, Some("2026-12-17T00:00:01.5Z")),
            object("media/display/sha256/stray", None),
        ];
        let verdict = compare(&referenced, &listed, cutoff).unwrap();
        assert_eq!(verdict.missing, [lost]);
        assert_eq!(
            verdict.orphans,
            [old, "media/display/sha256/stray".to_owned()]
        );
        assert_eq!(verdict.orphan_bytes, 20);
        assert_eq!(
            verdict.orphans_by_day,
            BTreeMap::from([
                ("2026-12-16 png".to_owned(), 1),
                ("unknown none".to_owned(), 1)
            ])
        );
        assert_eq!(
            verdict.orphan_sample_by_day["2026-12-16 png"],
            [key_of(prefix, &hash('c'), "png").unwrap()]
        );
        assert_eq!(verdict.young_unreferenced, 1);
        assert!(compare(&referenced, &[object(&young, Some("yesterday"))], cutoff).is_err());
    }
}
