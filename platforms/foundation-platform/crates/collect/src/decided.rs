//! What we decide ourselves, as a source of its own: a decision is in Bronze before any table or file says it, so one of
//! those that is lost is built again from what was decided.
//!
//! `perfectory__<dataset>` holds one kind of decision, a line each. No file of it changes or goes: a later decision is
//! another file, and which of two stands is their reader's to say.

use std::io::BufRead as _;

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use collection_domain::{build_bronze_file_key, source_slug};
use flate2::read::MultiGzDecoder;
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::Sha256Hex;
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use crate::{
    bronze_line_objects::{gzipped, land},
    put::put_bytes,
    received::{Came, Ledger},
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
    let ledger = Ledger {
        source: source_slug(PROVIDER, dataset)?,
        storage,
        tables,
        rule: None,
        at,
    };
    ledger.open().await?;
    let file = gzipped(&[line.to_owned()])?;
    let item = Some(DECISION.to_owned());
    land(&ledger, dataset, DECISION, item, JsonValue::Null, file).await?;
    Ok(())
}

/// Writes `line`, decided `at`, as the file of `dataset` called `name`, unless another is called so: a name is given to what
/// may be decided once, and then it is, however many write it together. Returns whether `line` is what the file holds.
///
/// # Errors
/// `name` makes no key, or the store refuses.
pub async fn write_once(
    storage: &dyn ObjectStorageService,
    dataset: &str,
    name: &str,
    line: &str,
    at: DateTime<Utc>,
) -> anyhow::Result<bool> {
    let source = source_slug(PROVIDER, dataset)?;
    let id = format!("{DECISION}--{name}");
    let key = build_bronze_file_key(&source, dataset, &id, "gz", None)?;
    let key = key.as_str().to_owned();
    let file = gzipped(&[line.to_owned()])?;
    let sha256 = String::from(Sha256Hex::of(&file));
    let content_type = "application/gzip".to_owned();
    let put = match put_bytes(storage, &key, &content_type, file).await {
        Ok(put) => put,
        Err(error) => {
            let held = storage.read_object_sha256(&key).await?;
            return match held {
                Some(held) if held != sha256 => Ok(false),
                _ => Err(error),
            };
        }
    };
    let ledger = Ledger {
        source,
        storage,
        tables: None,
        rule: None,
        at,
    };
    let came = Came {
        item: Some(DECISION.to_owned()),
        key,
        content_type,
        day: None,
        said: json!({ "operation": dataset }),
    };
    ledger.came(came, put, None).await?;
    Ok(true)
}

/// Every line `dataset` holds, in no order. The store is asked and not the ledger, which may be the one that was lost.
///
/// # Errors
/// The store cannot be listed or read, or a file is none of [`write`]'s.
pub async fn read(
    storage: &dyn ObjectStorageService,
    dataset: &str,
) -> anyhow::Result<Vec<String>> {
    let decisions = decisions_of(dataset)?;
    let keys = storage.list_keys_after(&decisions, &decisions).await?;
    lines(storage, keys).await
}

/// What the files of `dataset` are called that [`write_once`] wrote.
///
/// # Errors
/// The store cannot be listed.
pub async fn names(
    storage: &dyn ObjectStorageService,
    dataset: &str,
) -> anyhow::Result<Vec<String>> {
    let decisions = decisions_of(dataset)?;
    let keys = storage.list_keys_after(&decisions, &decisions).await?;
    Ok(keys
        .iter()
        .filter_map(|key| key.strip_prefix(&decisions)?.strip_suffix(".gz"))
        .map(str::to_owned)
        .collect())
}

/// The lines of the files of `dataset` that are called `names`, in no order.
///
/// # Errors
/// One cannot be read.
pub async fn read_named(
    storage: &dyn ObjectStorageService,
    dataset: &str,
    names: &[String],
) -> anyhow::Result<Vec<String>> {
    let decisions = decisions_of(dataset)?;
    let keys = names.iter().map(|name| format!("{decisions}{name}.gz"));
    lines(storage, keys.collect()).await
}

/// How the keys of `dataset`'s decisions start, which the records that they came, in the same folder, do not.
fn decisions_of(dataset: &str) -> anyhow::Result<String> {
    let source = source_slug(PROVIDER, dataset)?;
    Ok(format!("bronze/source={source}/{DECISION}--"))
}

async fn lines(
    storage: &dyn ObjectStorageService,
    keys: Vec<String>,
) -> anyhow::Result<Vec<String>> {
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

    #[tokio::test]
    async fn a_name_is_decided_once() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let store = FileObjectStorage::new(root.path())?;
        let at = DateTime::from_timestamp_millis(4_070_908_800_123).context("a time")?;
        let another = LINE.replace("closed", "removed");
        let of = "map_edit";
        assert!(write_once(&store, of, "99999-1", LINE, at).await?);
        assert!(
            write_once(&store, of, "99999-1", LINE, at).await?,
            "the same line again"
        );
        assert!(!write_once(&store, of, "99999-1", &another, at).await?);
        assert!(write_once(&store, of, "99999-2", &another, at).await?);

        let mut named = names(&store, of).await?;
        named.sort();
        assert_eq!(named, ["99999-1", "99999-2"]);
        assert_eq!(read_named(&store, of, &named[..1]).await?, [LINE]);
        assert_eq!(read(&store, of).await?.len(), 2);
        let came = lines_of(&store, "perfectory__map_edit").await?;
        assert_eq!(came.len(), 3, "the line that was not kept did not come");
        Ok(())
    }
}
