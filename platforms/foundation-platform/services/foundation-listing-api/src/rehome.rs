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

/// The public keys whose bytes do not hash to their name.
async fn mismatched(
    photos: &Photos,
    keys: impl Iterator<Item = &String>,
) -> anyhow::Result<Vec<String>> {
    let (client, bucket) = (photos.storage().client(), photos.storage().bucket_name());
    let mut mismatched = Vec::new();
    for key in keys {
        let object = client
            .get_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await
            .with_context(|| format!("reading {key}"))?;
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
        if named != Some(format!("{:x}", Sha256::digest(&bytes)).as_str()) {
            mismatched.push(key.clone());
        }
    }
    Ok(mismatched)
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
    let mismatched = mismatched(photos, plan.moves.keys()).await?;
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
        client
            .copy_object()
            .bucket(bucket)
            .key(new)
            .copy_source(format!("{bucket}/{old}"))
            .send()
            .await
            .with_context(|| format!("copying {old}"))?;
        copied += 1;
    }
    summary["copied"] = json!(copied);
    for next in &plan.next {
        append(pool, contract, next)
            .await
            .with_context(|| format!("listing {}", next["listing_id"]))?;
    }
    summary["written"] = json!(plan.next.len());
    Ok(summary)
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
