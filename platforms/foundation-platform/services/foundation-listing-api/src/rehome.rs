//! One-off (shortcut: item 12's move of the old listings' photos; deleted once their public copies are gone).
//!
//! The photos the old listings' import stored on the public media store (`media/display/sha256/`) move to the
//! customers' private photo form (`listing_photo`), and each listing that names one gets a next version naming the
//! moved keys, written as the import (system). The bytes are read from our own store, never the old site.
//!
//! Every photo is read and its bytes must hash to its name before anything is written; a mismatch or a next version
//! the contract refuses writes nothing at all. `dry-run` reads and reports the same and writes nothing. Run again, a
//! listing whose photos are all private already is left alone.

use std::collections::BTreeMap;

use anyhow::Context as _;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use foundation_outbox::R2ObjectStorage;

use crate::{append, held, photo::Photos, Contract};

/// Where the import put them: the shared public media store.
const PUBLIC: &str = "media/display/sha256/";

/// The listing's next version naming `private` for each photo under [`PUBLIC`], or `None` when it names none.
fn next_version(document: &Value, private: &str) -> Option<Value> {
    let photos = document["photos"].as_array()?;
    if !photos
        .iter()
        .any(|key| key.as_str().is_some_and(|key| key.starts_with(PUBLIC)))
    {
        return None;
    }
    let mut next = document.clone();
    next["photos"] = photos
        .iter()
        .map(|key| {
            key.as_str()
                .and_then(|key| key.strip_prefix(PUBLIC))
                .map_or_else(|| key.clone(), |name| json!(format!("{private}{name}")))
        })
        .collect();
    next["version"] = json!(document["version"].as_i64()? + 1);
    Some(next)
}

/// The top-level fields two versions differ in.
fn differing(before: &Value, after: &Value) -> Vec<String> {
    let (Some(before), Some(after)) = (before.as_object(), after.as_object()) else {
        return vec!["(not an object)".to_owned()];
    };
    let mut fields: Vec<String> = before
        .keys()
        .chain(after.keys())
        .filter(|field| before.get(*field) != after.get(*field))
        .cloned()
        .collect();
    fields.sort();
    fields.dedup();
    fields
}

/// What a run would write: each next version, the fields they change, the versions the contract refuses and every
/// public key with its private one.
#[derive(Default)]
struct Plan {
    listings: usize,
    next: Vec<Value>,
    fields: BTreeMap<String, usize>,
    refused: Vec<Value>,
    moves: BTreeMap<String, String>,
}

async fn plan(pool: &PgPool, contract: &Contract, private: &str) -> anyhow::Result<Plan> {
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT listing_id FROM listing.listing_current ORDER BY listing_id")
            .fetch_all(pool)
            .await?;
    let mut plan = Plan {
        listings: ids.len(),
        ..Plan::default()
    };
    for id in ids {
        let Some(current) = held(pool, id).await? else {
            continue;
        };
        let Some(next) = next_version(&current.document, private) else {
            continue;
        };
        for field in differing(&current.document, &next) {
            *plan.fields.entry(field).or_default() += 1;
        }
        let violations = contract.violations(&next);
        if !violations.is_empty() {
            plan.refused
                .push(json!({"listing_id": id, "violations": violations}));
        }
        let pairs = current.document["photos"]
            .as_array()
            .into_iter()
            .flatten()
            .zip(next["photos"].as_array().into_iter().flatten());
        for (old, new) in pairs {
            if let (Some(old), Some(new)) = (old.as_str(), new.as_str()) {
                if old != new {
                    plan.moves.insert(old.to_owned(), new.to_owned());
                }
            }
        }
        plan.next.push(next);
    }
    Ok(plan)
}

/// The bytes and type of the public photo `key`, read with the vendor's read-only keys, and whether they hash to its
/// name.
async fn fetch(
    reader: &R2ObjectStorage,
    key: &str,
) -> anyhow::Result<(aws_sdk_s3::primitives::ByteStream, Option<String>, bool)> {
    let object = reader
        .client()
        .get_object()
        .bucket(reader.bucket_name())
        .key(key)
        .send()
        .await
        .with_context(|| format!("reading {key}"))?;
    let content_type = object.content_type;
    let bytes = object
        .body
        .collect()
        .await
        .with_context(|| format!("reading {key}"))?
        .into_bytes();
    let named = key
        .strip_prefix(PUBLIC)
        .and_then(|name| name.split_once('.'))
        .map(|(hash, _)| hash);
    let same = named == Some(format!("{:x}", Sha256::digest(&bytes)).as_str());
    Ok((bytes.into(), content_type, same))
}

/// Moves the public photos when `apply`, or only reports what it would do; one JSON summary either way.
///
/// # Errors
/// The store or R2 cannot be read, or a write fails part way (a run again finishes it).
pub async fn run(
    photos: &Photos,
    pool: &PgPool,
    contract: &Contract,
    apply: bool,
) -> anyhow::Result<Value> {
    let plan = plan(pool, contract, &photos.photo_head()).await?;
    let reader = photos
        .reader()
        .context("the vendor mints no read-only keys: the contract declares no rehome")?;
    let mut mismatched = Vec::new();
    for key in plan.moves.keys() {
        if !fetch(reader, key).await?.2 {
            mismatched.push(key.clone());
        }
    }
    let mut summary = json!({
        "mode": if apply { "apply" } else { "dry-run" },
        "listings": plan.listings,
        "changing": plan.next.len(),
        "photos": plan.moves.len(),
        "fields": plan.fields,
        "mismatched": mismatched,
        "refused": plan.refused,
        "copied": 0,
        "written": 0,
    });
    if !apply || !mismatched.is_empty() || !plan.refused.is_empty() {
        return Ok(summary);
    }
    let (client, bucket) = (photos.storage().client(), photos.storage().bucket_name());
    let mut copied = 0_usize;
    for (old, new) in &plan.moves {
        if client
            .head_object()
            .bucket(bucket)
            .key(new)
            .send()
            .await
            .is_ok()
        {
            continue;
        }
        // Read again and put, not a server-side copy: the writer's keys do not reach the public store.
        let (body, content_type, same) = fetch(reader, old).await?;
        anyhow::ensure!(same, "{old} no longer hashes to its name");
        client
            .put_object()
            .bucket(bucket)
            .key(new)
            .body(body)
            .set_content_type(content_type)
            .send()
            .await
            .with_context(|| format!("putting {new}"))?;
        copied += 1;
    }
    summary["copied"] = json!(copied);
    for next in &plan.next {
        append(pool, contract, next)
            .await
            .with_context(|| format!("listing {}", next["listing_id"]))?;
    }
    summary["written"] = json!(plan.next.len());
    let left = left_keys(pool, &photos.photo_head()).await?;
    photos.purge(&left).await?;
    summary["purged"] = json!(left.len());
    Ok(summary)
}

/// Every public key a version of a listing named, and the key it moved to under `private`.
///
/// The edge caches each a year, so the addresses the photos left are purged like a hidden photo's (a key purged again is
/// harmless). The keys they moved to are still shown; a purge has their sizes made again, which tells whether the edge
/// drops a size it is told to.
///
/// # Errors
/// The store refuses the read.
pub async fn left_keys(pool: &PgPool, private: &str) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT key FROM listing.listing_version, \
         jsonb_array_elements_text(coalesce(attributes->'photos', '[]')) AS photo, \
         unnest(ARRAY[photo, $2 || substr(photo, length($1) + 1)]) AS key WHERE starts_with(photo, $1) ORDER BY key",
    )
    .bind(PUBLIC)
    .bind(private)
    .fetch_all(pool)
    .await?)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn only_the_public_photos_and_the_version_change() {
        let private = "media/listing-photo/sha256/";
        let public = format!("{PUBLIC}{}.jpg", "a".repeat(64));
        let mine = format!("{private}{}.png", "b".repeat(64));
        let document =
            json!({"listing_id": "x", "version": 3, "price": 1, "photos": [public, mine]});
        let next = next_version(&document, private).unwrap();
        assert_eq!(
            next["photos"],
            json!([format!("{private}{}.jpg", "a".repeat(64)), mine])
        );
        assert_eq!(differing(&document, &next), ["photos", "version"]);
        assert!(next_version(&next, private).is_none());
        assert!(next_version(&json!({"version": 1, "photos": []}), private).is_none());
    }
}
