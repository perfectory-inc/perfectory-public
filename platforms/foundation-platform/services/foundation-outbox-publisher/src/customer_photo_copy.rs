//! `copy-customer-photos`: the second copy of a customer's listing photos, as the Dagster lane
//! `customer_photo_copy` (aws-platform.contract.json `customer_photos`).
//!
//! A listing photo is kept once in R2 under its content hash (naming form `listing_photo`,
//! `media/listing-photo/sha256/<sha256>.<extension>`), the only copy of a file a customer gave us.
//! Every run lists that prefix with the lane's read pair and the copy bucket (S3 in the account's
//! Region, versioned, reached with the task role), and copies each key the bucket lacks. Before
//! writing, a copy's bytes must hash to the key's name: a mismatch is a damaged original, never
//! copied. Writes are create-only and the role holds no delete, so a run can only add.
//!
//! - mismatched: an original whose bytes do not hash to its name.
//! - failed: a key that could not be read or written this run; the next run tries it again.
//! - foreign: a listed key that is no photo key of this form.

use std::collections::BTreeSet;

use anyhow::{ensure, Context};
use foundation_outbox::object_storage::{
    ObjectStorageService, ObjectWriteMode, PutObjectRequest, R2InventoryRequest,
    R2ObjectStorageConfig, WorkStoreSettings,
};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::code_change;
use foundation_shared_kernel::{settings, MediaFormat};
use futures_util::StreamExt as _;
use serde_json::{json, Value as JsonValue};
use sha2::{Digest, Sha256};

/// The lane's environment prefix (contract collect.command_env_prefixes).
const PREFIX: &str = "FOUNDATION_PLATFORM_CUSTOMER_PHOTO_COPY";

/// How many keys of each finding a run's summary names (the counts are whole).
const SAMPLE: usize = 20;

/// How many photos are copied at once, each held whole in memory: an upload is at most 50 MiB, the lane's task 1 GiB.
const AT_ONCE: usize = 4;

/// The hash and the format a photo key names; `None` for a key that is no photo key under `prefix`.
fn named<'a>(prefix: &str, key: &'a str) -> Option<(&'a str, MediaFormat)> {
    let (sha256, extension) = key.strip_prefix(prefix)?.split_once('.')?;
    let hex = sha256.len() == 64
        && sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !hex {
        return None;
    }
    Some((sha256, MediaFormat::from_extension(extension)?))
}

/// What one run did.
#[derive(Debug, Default)]
struct Tally {
    copied: Vec<String>,
    copied_bytes: usize,
    mismatched: Vec<String>,
    failed: Vec<String>,
    foreign: Vec<String>,
}

fn sample(keys: &[String]) -> &[String] {
    &keys[..keys.len().min(SAMPLE)]
}

/// Copies the photo `key`, which names its hash and format: its bytes' count, or `None` when they do not hash to it.
async fn copy(
    originals: &R2ObjectStorage,
    copies: &R2ObjectStorage,
    key: &str,
    (sha256, format): (&str, MediaFormat),
) -> anyhow::Result<Option<usize>> {
    let body = originals.get_object_bytes(key).await.context("read")?;
    if format!("{:x}", Sha256::digest(&body)) != sha256 {
        return Ok(None);
    }
    let bytes = body.len();
    copies
        .put_object(PutObjectRequest {
            key: key.to_owned(),
            body,
            content_type: format.content_type().to_owned(),
            cache_control: "private, max-age=0".to_owned(),
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: Some(sha256.to_owned()),
        })
        .await
        .context("write")?;
    Ok(Some(bytes))
}

/// Copies every photo the copy bucket lacks.
///
/// # Errors
/// A setting is missing, or either side cannot be listed. A photo that cannot be read or written is
/// counted (`failed`), not an error, so one bad object does not stop the rest.
pub async fn run() -> anyhow::Result<()> {
    let prefix = settings::required(&format!("{PREFIX}_PREFIX"))?;
    ensure!(
        prefix.ends_with("/sha256/"),
        "{PREFIX}_PREFIX must be a photo form's sha256/ head: {prefix:?}"
    );
    // Every run lists both sides whole, so a code change owes nothing more than a run.
    let rebuild = code_change::rebuild()?;
    let originals = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("the photos are read with the lane's read pair")?,
    );
    let copies = R2ObjectStorage::work_store(&WorkStoreSettings {
        bucket: settings::required(&format!("{PREFIX}_BUCKET"))?,
        region: settings::required(&format!("{PREFIX}_REGION"))?,
    })
    .await?;
    let listed = originals
        .inventory_audit(R2InventoryRequest::new(Some(&prefix), Some(1000))?)
        .await
        .with_context(|| format!("failed to list the photos under {prefix}"))?;
    let held = copies
        .inventory_audit(R2InventoryRequest::new(Some(&prefix), Some(1000))?)
        .await
        .context("failed to list the copy bucket")?;
    let held: BTreeSet<&str> = held
        .objects()
        .iter()
        .map(|object| object.key.as_str())
        .collect();
    let mut tally = Tally::default();
    let mut owed = Vec::new();
    for object in listed.objects() {
        match named(&prefix, &object.key) {
            None => tally.foreign.push(object.key.clone()),
            Some((sha256, format)) if !held.contains(object.key.as_str()) => {
                owed.push((object.key.clone(), sha256.to_owned(), format));
            }
            Some(_) => {}
        }
    }
    // In the listing's order, so a run's samples do not depend on which copy ended first.
    let mut done = futures_util::stream::iter(owed)
        .map(|(key, sha256, format)| {
            let (originals, copies) = (&originals, &copies);
            async move {
                let copied = copy(originals, copies, &key, (&sha256, format)).await;
                (key, copied)
            }
        })
        .buffered(AT_ONCE);
    while let Some((key, copied)) = done.next().await {
        match copied {
            Ok(Some(bytes)) => {
                tally.copied.push(key);
                tally.copied_bytes += bytes;
            }
            Ok(None) => tally.mismatched.push(key),
            Err(error) => {
                eprintln!("customer-photo-copy: {key}: {error:#}");
                tally.failed.push(key);
            }
        }
    }
    drop(done);
    let mut summary = json!({
        "prefix": prefix,
        "listed_photos": listed.objects().len(),
        "held_copies": held.len(),
        "list_requests": listed.list_request_count(),
        "copied": tally.copied.len(),
        "copied_bytes": tally.copied_bytes,
        "mismatched": tally.mismatched.len(),
        "failed": tally.failed.len(),
        "foreign": tally.foreign.len(),
        "copied_sample": sample(&tally.copied),
        "mismatched_sample": sample(&tally.mismatched),
        "failed_sample": sample(&tally.failed),
        "foreign_sample": sample(&tally.foreign),
    });
    if let (Some(version), JsonValue::Object(fields)) = (rebuild, &mut summary) {
        fields.insert(code_change::REBUILT_UNDER.to_owned(), json!(version));
    }
    println!("customer-photo-copy {summary}");
    let outcome = if tally.copied.is_empty() {
        "unchanged"
    } else {
        "changed"
    };
    foundation_publisher_core::pipes::outcome(outcome, Some(&summary));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "media/listing-photo/sha256/";

    #[test]
    fn a_photo_key_names_its_hash_and_format() {
        let hash = "a".repeat(64);
        let key = format!("{HEAD}{hash}.jpg");
        assert_eq!(named(HEAD, &key), Some((hash.as_str(), MediaFormat::Jpeg)));
    }

    #[test]
    fn anything_else_is_foreign() {
        let hash = "a".repeat(64);
        for key in [
            format!("{HEAD}{hash}"),
            format!("{HEAD}{hash}.exe"),
            format!("{HEAD}{}.jpg", "A".repeat(64)),
            format!("{HEAD}{}.jpg", "a".repeat(63)),
            format!("media/listing-photo/pending/{hash}.jpg"),
        ] {
            assert_eq!(named(HEAD, &key), None, "{key}");
        }
    }
}
