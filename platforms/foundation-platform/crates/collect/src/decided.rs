//! What we decide ourselves, as a source of its own: a decision is in Bronze before any table or file says it, so one of
//! those that is lost is built again from what was decided.
//!
//! `perfectory__<dataset>` holds one kind of decision, a line each. No file of it changes or goes: a later decision is
//! another file, and which of two stands is their reader's to say. What is decided at once, as of one map and one region,
//! is one file called after it, and that stands.

use std::{collections::BTreeMap, io::BufRead as _};

use anyhow::{ensure, Context as _};
use chrono::{DateTime, Utc};
use collection_domain::source_slug;
use flate2::read::MultiGzDecoder;
use foundation_outbox::ObjectStorageService;
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde_json::Value as JsonValue;
use sqlx::PgPool;

use crate::{
    bronze_line_objects::{gzipped, land},
    received::Ledger,
};

/// Our own domain, as the naming registry has it (`config/naming.contract.json` providers).
const PROVIDER: &str = "perfectory.io";
/// What a decision is called, and its file less its bytes.
const DECISION: &str = "decision";
const FILES_AT_ONCE: usize = 16;

/// Writes `line`, decided `at`, as a file of `dataset` named by its bytes, and that it came. Written again, as by the run
/// after one that was cut short, it is the same file.
///
/// # Errors
/// The store or the database refuses.
pub async fn write(
    tables: Option<PgPool>,
    storage: &dyn ObjectStorageService,
    dataset: &str,
    line: &str,
    at: DateTime<Utc>,
) -> anyhow::Result<()> {
    let file = gzipped(&[line.to_owned()])?;
    write_file(tables, storage, dataset, DECISION, file, at).await
}

/// Writes `file`, gzip JSON Lines decided `at`, as the one of `dataset` called `name`, and that it came. [`files`] finds
/// it by that.
///
/// # Errors
/// `name` makes no key, or the store or the database refuses.
pub async fn write_file(
    tables: Option<PgPool>,
    storage: &dyn ObjectStorageService,
    dataset: &str,
    name: &str,
    file: Vec<u8>,
    at: DateTime<Utc>,
) -> anyhow::Result<()> {
    let ledger = Ledger {
        source: source_slug(PROVIDER, dataset)?,
        storage,
        tables,
        rule: None,
        at,
    };
    ledger.open().await?;
    let item = Some(name.to_owned());
    land(&ledger, dataset, name, item, JsonValue::Null, file).await?;
    Ok(())
}

/// The key of each file of `dataset` whose name ([`write_file`]) begins with `begins`, by that name. The store is asked
/// and not the ledger, which may be the one that was lost.
///
/// # Errors
/// The store cannot be listed, or two files have one name: one of them was written over a decision that stood.
pub async fn files(
    storage: &dyn ObjectStorageService,
    dataset: &str,
    begins: &str,
) -> anyhow::Result<BTreeMap<String, String>> {
    let folder = format!("bronze/source={}/", source_slug(PROVIDER, dataset)?);
    let beginning = format!("{folder}{begins}");
    let mut found = BTreeMap::new();
    for key in storage.list_keys_after(&beginning, &beginning).await? {
        let named = key
            .strip_prefix(&folder)
            .and_then(|file| file.split_once("--"));
        let (name, _) = named.with_context(|| format!("{key} is no decision's file"))?;
        let other = found.insert(name.to_owned(), key.clone());
        ensure!(other.is_none(), "{dataset} has two files of {name}");
    }
    Ok(found)
}

/// Every line `dataset` holds, in no order. The store is asked and not the ledger, which may be the one that was lost.
///
/// # Errors
/// The store cannot be listed or read, or a file is none of [`write`]'s.
pub async fn read(
    storage: &dyn ObjectStorageService,
    dataset: &str,
) -> anyhow::Result<Vec<String>> {
    // By their own name: the records that they came lie in the same folder.
    let decisions = format!(
        "bronze/source={}/{DECISION}--",
        source_slug(PROVIDER, dataset)?
    );
    let keys = storage.list_keys_after(&decisions, &decisions).await?;
    let files: Vec<Vec<u8>> = stream::iter(keys)
        .map(|key| async move { storage.read_object_bytes(&key).await })
        .buffer_unordered(FILES_AT_ONCE)
        .try_collect()
        .await?;
    files
        .iter()
        .flat_map(|file| std::io::BufReader::new(MultiGzDecoder::new(file.as_slice())).lines())
        .collect::<Result<_, _>>()
        .context("a decision's file holds no gzip JSON Lines")
}

#[cfg(test)]
mod tests {
    use foundation_outbox::FileObjectStorage;

    use super::*;
    use crate::received::lines_of;

    const LINE: &str = r#"{"cltr_mng_no":"9999-1","row_state":"closed"}"#;

    #[tokio::test]
    async fn a_file_is_found_by_its_name_and_no_other_takes_it() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let store = FileObjectStorage::new(root.path())?;
        let at = DateTime::from_timestamp_millis(4_070_908_800_123).context("a time")?;
        let put = |name: &'static str, line: &'static str| {
            let store = &store;
            async move {
                let file = gzipped(&[line.to_owned()])?;
                write_file(None, store, "parcel_link", name, file, at).await
            }
        };
        for name in ["209909-97_98", "209909-97_98", "209909-99", "209912-99"] {
            put(name, LINE).await?;
        }
        let found = files(&store, "parcel_link", "209909-").await?;
        assert_eq!(
            found.keys().collect::<Vec<_>>(),
            ["209909-97_98", "209909-99"]
        );
        let held = store.read_object_bytes(&found["209909-99"]).await?;
        assert_eq!(held, gzipped(&[LINE.to_owned()])?);
        assert!(files(&store, "parcel_link", "210001-").await?.is_empty());

        put("209909-99", "{}").await?;
        assert!(files(&store, "parcel_link", "209909-").await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn a_decision_is_one_file_however_often_it_is_written() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let store = FileObjectStorage::new(root.path())?;
        let at = DateTime::from_timestamp_millis(4_070_908_800_123).context("a time")?;
        for _ in 0..2 {
            write(None, &store, "public_closing", LINE, at).await?;
        }
        let another = LINE.replace("closed", "removed");
        write(None, &store, "public_closing", &another, at).await?;

        let mut decided = read(&store, "public_closing").await?;
        decided.sort();
        assert_eq!(decided, [LINE, another.as_str()]);

        let came = lines_of(&store, "perfectory__public_closing").await?;
        assert_eq!(came.len(), 3);
        for line in &came {
            assert_eq!(line["item"], DECISION);
            let key = line["object"]["key"].as_str().context("a key")?;
            assert!(key.starts_with("bronze/source=perfectory__public_closing/decision--sha256-"));
            // What was decided is in the file alone.
            assert!(!line.to_string().contains("9999-1"));
        }
        Ok(())
    }
}
