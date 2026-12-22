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
//!   With `media.reconcile.delete_orphans` the run deletes them, only when it read every index.
//!
//! - retired: a key whose object left this store for a store of `media.reconcile.retired_to` (the
//!   old listing import's customer photos, item 12): a copy of the same name is there. The run
//!   deletes it from this public store once no index names it (a content key may be an auction
//!   photo's too); while an index is unread it keeps it and counts it as referenced.
//!
//! Every run reads the indexes at their heads (a few hundred thousand keys, one `DuckDB` query each)
//! and lists the prefix (about one call per thousand objects; the keys are hashes, so the listing
//! cannot be narrowed). It keeps nothing between runs and writes nothing but those deletes: the
//! outcome is `unchanged` unless it deleted one, and the counts are the lane's summary checks.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use chrono::{DateTime, Duration, Utc};
use foundation_outbox::object_storage::{
    R2InventoryObject, R2InventoryRequest, R2ObjectStorageConfig,
};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::code_change;
use foundation_publisher_core::lakehouse_catalog::contract_table;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use crate::lakehouse_reader::LakehouseReader;

/// How many missing and orphan keys a run's summary names (the counts are whole).
const SAMPLE: usize = 20;
/// How many orphan keys a run's summary names for each day and extension, to open and tell whose.
const DAY_SAMPLE: usize = 3;

/// The store and its indexes, from the collector's contract.
#[derive(Debug, PartialEq, Eq)]
struct Store {
    prefix: String,
    index_tables: Vec<String>,
    key_list_tables: BTreeMap<String, KeyList>,
    retired_to: Vec<String>,
    orphan_min_age_hours: i64,
    delete_orphans: bool,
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
        #[serde(default)]
        key_list_tables: BTreeMap<String, KeyList>,
        #[serde(default)]
        retired_to: Vec<String>,
        orphan_min_age_hours: i64,
        #[serde(default)]
        delete_orphans: bool,
    }
    let contract: Contract = serde_json::from_str(crate::data_go_kr_onbid_collect::CONTRACT_JSON)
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
        index_tables: media.reconcile.index_tables,
        key_list_tables: media.reconcile.key_list_tables,
        retired_to: media.reconcile.retired_to,
        orphan_min_age_hours: media.reconcile.orphan_min_age_hours,
        delete_orphans: media.reconcile.delete_orphans,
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

/// Of the listed keys of this store, the ones that left it: no index or key list names them and a
/// copy of the same name is among `moved` (names, without their store's prefix), and R2 says it was
/// written before `cutoff`: a younger one's line may still be on its way, and one with no time waits.
fn retirable(
    prefix: &str,
    listed: &[R2InventoryObject],
    referenced: &BTreeSet<String>,
    moved: &BTreeSet<String>,
    cutoff: DateTime<Utc>,
) -> BTreeSet<String> {
    listed
        .iter()
        .filter(|object| {
            object
                .last_modified
                .as_deref()
                .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
                .is_some_and(|modified| modified <= cutoff)
        })
        .map(|object| &object.key)
        .filter(|key| {
            !referenced.contains(*key)
                && key
                    .strip_prefix(prefix)
                    .is_some_and(|name| moved.contains(name))
        })
        .cloned()
        .collect()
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
fn compare(
    referenced: &BTreeSet<String>,
    listed: &[R2InventoryObject],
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
    let mut foreign = 0_usize;
    let mut tables = serde_json::Map::new();
    let mut unread_indexes = 0_usize;
    let lists = store
        .key_list_tables
        .iter()
        .map(|(table, list)| (table, Some(list)));
    for (table, list) in store
        .index_tables
        .iter()
        .map(|table| (table, None))
        .chain(lists)
    {
        let Some(head) = reader
            .main_snapshot(contract_table(table)?)
            .await?
            .flatten()
        else {
            unread_indexes += usize::from(list.is_none());
            tables.insert(table.clone(), json!({"snapshot_id": null, "keys": 0}));
            continue;
        };
        let source = foundation_publisher_silver::duckdb_parquet_stage::table_at(
            table,
            lakehouse_infrastructure::SnapshotPin::head(head),
        )?;
        let mut keys = 0_usize;
        match list {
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
    let mut moved = BTreeSet::new();
    for moved_to in &store.retired_to {
        let copies = objects
            .inventory_audit(R2InventoryRequest::new(Some(moved_to), Some(1000))?)
            .await
            .with_context(|| format!("failed to list {moved_to}"))?;
        moved.extend(
            copies
                .objects()
                .iter()
                .filter_map(|object| object.key.strip_prefix(moved_to.as_str()))
                .map(str::to_owned),
        );
    }
    let cutoff = Utc::now() - Duration::hours(store.orphan_min_age_hours);
    let mut retire = retirable(
        &store.prefix,
        listing.objects(),
        &referenced,
        &moved,
        cutoff,
    );
    // An index without a snapshot named nothing this run, so none of its keys may be retired.
    let kept = if unread_indexes == 0 {
        0
    } else {
        let kept = retire.len();
        referenced.append(&mut retire);
        kept
    };
    let (gone, present): (Vec<_>, Vec<_>) = listing
        .objects()
        .iter()
        .cloned()
        .partition(|object| retire.contains(&object.key));
    // A retired key is deleted only here: no index named it when they were read, and its copy is kept.
    let (retired, retire_failed) = delete(gone.into_iter().map(|object| object.key)).await?;
    let verdict = compare(&referenced, &present, cutoff)?;
    // An orphan goes only when every index was read: an unread one may name it.
    let delete_orphans = store.delete_orphans && unread_indexes == 0;
    let (orphans_deleted, orphan_delete_failed) = if delete_orphans {
        delete(verdict.orphans.iter().cloned()).await?
    } else {
        (Vec::new(), Vec::new())
    };
    let mut summary = json!({
        "prefix": store.prefix,
        "tables": tables,
        "referenced_keys": referenced.len(),
        "keys_of_other_stores": foreign,
        "listed_objects": listing.objects().len(),
        "list_requests": listing.list_request_count(),
        "missing": verdict.missing.len(),
        // What is left of them: the deleted ones are counted in orphans_deleted.
        "orphans": verdict.orphans.len() - orphans_deleted.len(),
        "orphan_bytes": verdict.orphan_bytes,
        "orphans_by_day": verdict.orphans_by_day,
        "orphan_sample_by_day": verdict.orphan_sample_by_day,
        "delete_orphans": delete_orphans,
        "orphans_deleted": orphans_deleted.len(),
        "orphan_delete_failed": orphan_delete_failed.len(),
        "young_unreferenced": verdict.young_unreferenced,
        "orphan_min_age_hours": store.orphan_min_age_hours,
        "missing_sample": verdict.missing.iter().take(SAMPLE).collect::<Vec<_>>(),
        "orphan_sample": verdict.orphans.iter().take(SAMPLE).collect::<Vec<_>>(),
        "retired": retired.len(),
        "retire_failed": retire_failed.len(),
        "retire_kept": kept,
        "retired_to_listed": moved.len(),
        "retired_sample": retired.iter().take(SAMPLE).collect::<Vec<_>>(),
        "retire_failed_sample": retire_failed.iter().take(SAMPLE).collect::<Vec<_>>(),
    });
    if let (Some(version), JsonValue::Object(fields)) = (rebuild, &mut summary) {
        fields.insert(code_change::REBUILT_UNDER.to_owned(), json!(version));
    }
    println!("media-reconcile {summary}");
    let outcome = if retired.is_empty() && orphans_deleted.is_empty() {
        "unchanged"
    } else {
        "changed"
    };
    foundation_publisher_core::pipes::outcome(outcome, Some(&summary));
    Ok(())
}

/// Deletes `keys` with the lane's write pair: those it deleted and those it could not.
async fn delete(
    keys: impl ExactSizeIterator<Item = String>,
) -> anyhow::Result<(Vec<String>, Vec<String>)> {
    let (mut deleted, mut failed) = (Vec::new(), Vec::new());
    if keys.len() == 0 {
        return Ok((deleted, failed));
    }
    let writer = R2ObjectStorage::from_env().context("deletes go with the lane's write pair")?;
    for key in keys {
        match writer.delete_object(&key).await {
            Ok(()) => deleted.push(key),
            Err(error) => {
                eprintln!("media-reconcile: delete {key}: {error}");
                failed.push(key);
            }
        }
    }
    Ok((deleted, failed))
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
        assert!(store
            .index_tables
            .contains(&"silver.onbid_real_estate_item_photo".to_owned()));
        assert_eq!(store.orphan_min_age_hours, 48);
        assert_eq!(store.retired_to, ["media/listing-photo/sha256/"]);
        assert!(!store.delete_orphans);
    }

    #[test]
    fn a_key_goes_only_when_no_index_names_it_and_its_copy_is_kept() {
        let prefix = "media/display/sha256/";
        let moved_one = key_of(prefix, &hash('a'), "jpg").unwrap();
        let shared = key_of(prefix, &hash('b'), "jpg").unwrap();
        let unmoved = key_of(prefix, &hash('c'), "jpg").unwrap();
        let other_format = key_of(prefix, &hash('d'), "png").unwrap();
        let young = key_of(prefix, &hash('e'), "jpg").unwrap();
        let untimed = key_of(prefix, &hash('f'), "jpg").unwrap();
        let old = Some("2026-12-01T00:00:00Z");
        let mut listed: Vec<_> = [&moved_one, &shared, &unmoved, &other_format]
            .into_iter()
            .map(|key| object(key, old))
            .collect();
        listed.push(object(&young, Some("2026-12-18T00:00:00Z")));
        listed.push(object(&untimed, None));
        let referenced = BTreeSet::from([shared]);
        let moved: BTreeSet<_> = ['a', 'b', 'd', 'e', 'f']
            .into_iter()
            .map(|c| format!("{}.jpg", hash(c)))
            .collect();
        let cutoff: DateTime<Utc> = "2026-12-17T00:00:00Z".parse().unwrap();
        assert_eq!(
            retirable(prefix, &listed, &referenced, &moved, cutoff),
            BTreeSet::from([moved_one])
        );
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
