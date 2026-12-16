//! `media-index-delta`: the media keys the Silver photo indexes added since the reconciler's last run.
//!
//! The reconciler is scripts/ops/media_reconcile.py (root ADR-0387).
//!
//! The indexes (`data-go-kr-onbid.contract.json` `media.reconcile.index_tables`) are append-only, so
//! a key once named stays named. Every index is on the Lakekeeper catalog (root ADR-0624;
//! `config/lakekeeper-declaration.v1.json`), whose endpoint is private to the platform's VPC. Its load
//! on AWS writes, before each commit of new or changed index rows, the keys those rows name as one
//! object under `control/media_index/<namespace>/<table>/` ([`write_delta`], create-only, one per
//! commit: a pass's objects, root ADR-0631). This command reads the objects it has not read yet, with
//! the lakehouse reader key, and writes the `(sha256, media_format)` pairs they name, with every
//! object listed, for the comparison to keep once it succeeds. A state of another table set, or none,
//! reads every object once. An index the Lakekeeper catalog does not hold is refused: the host's
//! catalog reader it would need is gone (root ADR-0622 open question 1, closed 2026-12-16). Rows are
//! never decoded here. Writes nothing to R2.
//!
//! A delta written for a commit that then failed names keys the store holds (the collector stores a
//! file before its Bronze line), so it never makes a key "missing"; its retry writes the same object.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use foundation_outbox::object_storage::R2ObjectStorageConfig;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use crate::public_data_control_support::write_json_file;
use foundation_outbox::object_storage::R2InventoryRequest;
use foundation_outbox::R2ObjectStorage;
use foundation_shared_kernel::settings;
use sha2::{Digest as _, Sha256};

const PREFIX: &str = "FOUNDATION_PLATFORM_MEDIA_INDEX_DELTA";
/// Where a load on AWS leaves the keys of the index rows it commits.
const DELTA_ROOT: &str = "control/media_index/";
const DELTA_SCHEMA: &str = "foundation-platform.media_index_delta.v1";
/// What the Lakekeeper catalog holds (generated from the pipeline graph, root ADR-0418).
const LAKEKEEPER_DECLARATION: &str = include_str!("../../../config/lakekeeper-declaration.v1.json");

/// The tables of the Lakekeeper catalog.
pub(crate) fn lakekeeper_tables() -> anyhow::Result<BTreeSet<String>> {
    let declaration: JsonValue = serde_json::from_str(LAKEKEEPER_DECLARATION)
        .context("config/lakekeeper-declaration.v1.json is not valid")?;
    serde_json::from_value(declaration["tables"].clone())
        .context("config/lakekeeper-declaration.v1.json names no tables")
}

/// `control/media_index/<namespace>/<table>/` of `table`.
pub(crate) fn delta_prefix(table: &str) -> anyhow::Result<String> {
    let (namespace, name) = table
        .split_once('.')
        .with_context(|| format!("{table} is not <namespace>.<table>"))?;
    Ok(format!("{DELTA_ROOT}{namespace}/{name}/"))
}

/// The one delta object of `table` for the commit that records `batch` (its Bronze objects): the same
/// objects always name the same key.
pub(crate) fn delta_key(table: &str, batch: &[String]) -> anyhow::Result<String> {
    let digest = format!("{:x}", Sha256::digest(batch_text(batch).as_bytes()));
    Ok(format!("{}{}.json", delta_prefix(table)?, &digest[..32]))
}

/// `batch` sorted and distinct, one per line: the delta's record of its commit.
fn batch_text(batch: &[String]) -> String {
    batch
        .iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `table` is an index the reconciler reads (`media.reconcile.index_tables`).
pub(crate) fn is_index_table(table: &str) -> anyhow::Result<bool> {
    Ok(index_tables()?.iter().any(|indexed| indexed == table))
}

/// Writes the keys `keys` that the rows of `table`'s commit recording `batch` name, before it is
/// committed; an object already there (a retried commit) is kept.
///
/// # Errors
/// The key or the body cannot be made, or R2 refuses the write.
pub(crate) async fn write_delta(
    storage: &R2ObjectStorage,
    table: &str,
    batch: &[String],
    keys: &[(String, String)],
) -> anyhow::Result<()> {
    let body = serde_json::to_vec(&json!({
        "schema_version": DELTA_SCHEMA,
        "table": table,
        "batch": batch_text(batch),
        "keys": keys.iter().map(|(sha256, format)| [sha256, format]).collect::<Vec<_>>(),
    }))?;
    crate::bronze_epoch::put_create_only(
        storage,
        &delta_key(table, batch)?,
        body,
        "application/json",
    )
    .await?;
    Ok(())
}

/// The `(sha256, media_format)` keys a delta object names.
fn delta_keys(table: &str, bytes: &[u8]) -> anyhow::Result<Vec<(String, String)>> {
    let delta: JsonValue = serde_json::from_slice(bytes)?;
    anyhow::ensure!(
        delta["schema_version"] == DELTA_SCHEMA && delta["table"] == table,
        "a delta of {table} that is not a {DELTA_SCHEMA} of it"
    );
    delta["keys"]
        .as_array()
        .context("a delta without keys")?
        .iter()
        .map(|pair| -> anyhow::Result<(String, String)> {
            let pair: Vec<String> = serde_json::from_value(pair.clone())?;
            match pair.as_slice() {
                [sha256, format] => Ok((sha256.clone(), format.clone())),
                _ => anyhow::bail!("a delta key that is not [sha256, media_format]"),
            }
        })
        .collect()
}

/// What this command reads of the reconciler's state; anything else in it is the comparison's.
#[derive(Debug, Default, Deserialize)]
struct State {
    index_table: Option<String>,
    #[serde(default)]
    read_files: BTreeMap<String, BTreeSet<String>>,
}

fn index_tables() -> anyhow::Result<Vec<String>> {
    let contract: JsonValue = serde_json::from_str(crate::data_go_kr_onbid_collect::CONTRACT_JSON)
        .context("data-go-kr-onbid.contract.json is not valid")?;
    serde_json::from_value(contract["media"]["reconcile"]["index_tables"].clone())
        .context("data-go-kr-onbid.contract.json media.reconcile.index_tables does not parse")
}

fn load_state(path: &Path) -> anyhow::Result<State> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("{} is not a media reconciler state", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(error) => Err(error).with_context(|| format!("failed to read {}", path.display())),
    }
}

/// The set's identity, as the comparison keys its state: the configured tables joined, or, while a
/// table has no snapshot yet, the ones that have (the next run then reads them whole again).
fn identity(configured: &[String], present: &[String]) -> String {
    if present == configured {
        configured.join("+")
    } else {
        present.join("+")
    }
}

/// Reads the deltas and writes the keys they name.
///
/// # Errors
/// The contract does not parse, an index is not on the Lakekeeper catalog, a delta cannot be listed
/// or read, or the output cannot be written.
pub async fn run() -> anyhow::Result<()> {
    let state = load_state(&PathBuf::from(settings::required(&format!(
        "{PREFIX}_STATE"
    ))?))?;
    let output = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT"))?);
    let configured = index_tables()?;
    // Every index is on the Lakekeeper catalog (root ADR-0624), so every index is read from its
    // deltas. An index still on the host's catalog would have no reader here: refused, never skipped.
    let switched = lakekeeper_tables()?;
    let unswitched: Vec<&String> = configured
        .iter()
        .filter(|table| !switched.contains(*table))
        .collect();
    anyhow::ensure!(
        unswitched.is_empty(),
        "media.reconcile.index_tables names {unswitched:?}, which the Lakekeeper catalog does not hold"
    );

    let objects = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("the media index read lists the indexes' deltas with the reader key")?,
    );
    // An index's deltas, listed (a table with none is not there yet).
    let mut deltas = BTreeMap::new();
    for table in &configured {
        let listed = objects
            .inventory_audit(R2InventoryRequest::new(
                Some(&delta_prefix(table)?),
                Some(1000),
            )?)
            .await
            .with_context(|| format!("failed to list the deltas of {table}"))?;
        let keys: BTreeSet<String> = listed
            .objects()
            .iter()
            .map(|object| object.key.clone())
            .collect();
        if !keys.is_empty() {
            deltas.insert(table.clone(), keys);
        }
    }
    let present = configured
        .iter()
        .filter(|table| deltas.contains_key(*table))
        .cloned()
        .collect::<Vec<_>>();
    let identity = identity(&configured, &present);
    let empty = BTreeMap::new();
    let read_before = if state.index_table.as_deref() == Some(identity.as_str()) {
        &state.read_files
    } else {
        &empty
    };

    let mut keys = BTreeSet::new();
    let mut read_files = BTreeMap::new();
    let mut tables = serde_json::Map::new();
    for (table, listed) in &deltas {
        let before = read_before.get(table);
        let unread: Vec<&String> = listed
            .iter()
            .filter(|key| before.is_none_or(|read| !read.contains(*key)))
            .collect();
        let mut named = 0_usize;
        for key in &unread {
            let found = delta_keys(table, &objects.get_object_bytes(key).await?)
                .with_context(|| format!("failed to read the delta {key}"))?;
            named += found.len();
            keys.extend(found);
        }
        tables.insert(
            table.clone(),
            json!({"deltas": listed.len(), "read_deltas": unread.len(), "named_keys": named}),
        );
        read_files.insert(
            table.clone(),
            listed.iter().cloned().collect::<BTreeSet<_>>(),
        );
    }
    write_json_file(
        &output,
        &json!({
            "index_table": identity,
            "keys": keys.iter().map(|(sha256, format)| [sha256, format]).collect::<Vec<_>>(),
            "read_files": read_files,
            "tables": tables,
        }),
    )?;
    println!(
        "media-index-delta index_table={identity} keys={} tables={}",
        keys.len(),
        JsonValue::Object(tables)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_table_not_there_yet_changes_the_identity_so_the_next_run_reads_whole() {
        let configured = vec!["silver.a".to_owned(), "silver.b".to_owned()];
        assert_eq!(identity(&configured, &configured), "silver.a+silver.b");
        assert_eq!(identity(&configured, &configured[..1]), "silver.a");
    }

    /// W109e: a switched index is read from the deltas its AWS load writes; the writer and this reader
    /// name the same key for the same Bronze object, under the table's own prefix.
    #[test]
    fn a_switched_index_is_read_from_its_deltas() {
        let table = "silver.industrial_land_sale_notice_attachment";
        assert!(lakekeeper_tables().unwrap().contains(table));
        assert!(is_index_table(table).unwrap());
        let batch = [
            "bronze/source=x__y/b--sha256-01.gz",
            "bronze/source=x__y/a--sha256-00.gz",
        ]
        .map(str::to_owned);
        let key = delta_key(table, &batch).unwrap();
        assert!(
            key.starts_with("control/media_index/silver/industrial_land_sale_notice_attachment/")
        );
        let reordered = [batch[1].clone(), batch[0].clone()];
        assert_eq!(key, delta_key(table, &reordered).unwrap());
        let body = serde_json::to_vec(&json!({"schema_version": DELTA_SCHEMA, "table": table,
            "batch": "b", "keys": [["00", "pdf"]]}))
        .unwrap();
        assert_eq!(
            delta_keys(table, &body).unwrap(),
            [("00".to_owned(), "pdf".to_owned())]
        );
        assert!(delta_keys("silver.other", &body).is_err());
    }

    #[test]
    fn a_state_written_before_the_files_were_kept_reads_every_file() {
        let state: State = serde_json::from_str(
            r#"{"index_table": "silver.a", "watermark": "2026-11-15T00:00:00Z", "keys": []}"#,
        )
        .unwrap();
        assert!(state.read_files.is_empty());
    }
}
