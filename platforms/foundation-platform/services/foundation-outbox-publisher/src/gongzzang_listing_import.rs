//! One-off (one-off: 옛 공짱 매물 이전 완료): the old Gongzzang's published listings into
//! the listing store, and each read back through the listing API's own read and compared.
//!
//! It reads the old public API and nothing else (owner 2026-12-17: read-only, the old account's settings and
//! deployments untouched): the markers name the parcels with a public listing, and one request a parcel
//! returns its listings whole. The personal fields are dropped where they are read. What to drop, what to
//! rename and which values are codes is `config/gongzzang-listing-import.contract.json`; no listing field is
//! spelled here, and no official fact is copied (an asset keeps its PNU for the resolver; its place joins
//! the official values). A mapped listing the contract refuses fails the run, so an old field nothing names never
//! passes unseen. A listing the store holds unchanged is not written again; a changed one is its next
//! version. Its result is the run's outcome (`changed` when it wrote a version, else `unchanged`) with the
//! counts as its summary; a listing the store serves otherwise than it was written fails the run.
//!
//! Its photos are the old site's public files (the declaration's `photos`): each is fetched and stored once, as
//! received, at the customers' listing photo key of its bytes (the naming contract's form the declaration names,
//! private, never the edge-served store), and the listing names the stored key in its place. A photo the old site
//! no longer serves, or that is no image a screen reads, is left out and counted.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use anyhow::{bail, ensure, Context};
use chrono::DateTime;
use foundation_listing_api::{append, newest, published, Contract};
use foundation_outbox::ObjectStorageService;
use foundation_publisher_core::code_change;
use foundation_shared_kernel::{settings, MediaFormat, ObjectKey, Sha256Hex};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::bronze_object_storage::live_write_bronze_object_storage_from_env;
use collect::media_store::put_once;

const IMPORT: &str = include_str!("../../../config/gongzzang-listing-import.contract.json");
const NAMING: &str = include_str!("../../../config/naming.contract.json");

/// What the import reads of its declaration.
#[derive(Debug, Deserialize)]
struct Import {
    base_url: String,
    markers_path: String,
    marker_type: String,
    listings_at_parcel_path: String,
    user_agent: String,
    request_timeout_seconds: u64,
    published_when: Map<String, Value>,
    personal_fields: BTreeSet<String>,
    ignored_fields: BTreeSet<String>,
    official_asset_fields: BTreeSet<String>,
    renamed: BTreeMap<String, String>,
    lowercased: BTreeSet<String>,
    verbatim: BTreeSet<String>,
    visibility: Visibility,
    photos: Photos,
}

/// The old flag `from` as the contract's visibility: `when_true` where it is true, `otherwise` where not or absent.
#[derive(Debug, Deserialize)]
struct Visibility {
    from: String,
    when_true: String,
    otherwise: String,
}

/// Where the old photos are served and where they are stored (the declaration's `photos`).
#[derive(Debug, Deserialize)]
struct Photos {
    base_url: String,
    key_form_from: String,
    max_file_bytes: u64,
}

impl Photos {
    /// The old photo `key`'s public address: a plain relative object path, so no key reaches past `base_url`.
    fn url(&self, key: &str) -> anyhow::Result<String> {
        ensure!(
            !key.is_empty()
                && !key.starts_with('/')
                && !key.contains("..")
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b)),
            "an old photo key is not a plain object path: {key}"
        );
        Ok(format!("{}{key}", self.base_url))
    }

    /// The key form a photo is stored at: the naming contract's string `key_form_from` (`<file>#<pointer>`) names.
    fn key_form(&self) -> anyhow::Result<String> {
        let (file, pointer) = self
            .key_form_from
            .split_once('#')
            .context("photos.key_form_from is <file>#<pointer>")?;
        ensure!(
            file == "naming.contract.json",
            "photos.key_form_from names {file}; the key forms are naming.contract.json's"
        );
        let naming: Value = serde_json::from_str(NAMING).context(
            "config/naming.contract.json does not parse (run declared_definitions.py generate)",
        )?;
        let form = naming
            .pointer(pointer)
            .and_then(Value::as_str)
            .with_context(|| format!("naming.contract.json has no string at {pointer}"))?;
        ensure!(
            form.contains("{sha256}") && form.contains("{extension}"),
            "the photo key form {form} names no {{sha256}} and {{extension}}"
        );
        Ok(form.to_owned())
    }
}

/// The key of a photo's bytes in `form`.
fn photo_key(form: &str, hash: &Sha256Hex, format: MediaFormat) -> anyhow::Result<ObjectKey> {
    ObjectKey::parse(
        &form
            .replace("{sha256}", hash.as_str())
            .replace("{extension}", format.extension()),
    )
    .context("the photo key is not a valid object key")
}

/// Stores `bytes` once, as received, at its key in `form`; `None` when over the cap or no image a screen reads.
async fn store_photo(
    bytes: &[u8],
    form: &str,
    storage: &dyn ObjectStorageService,
    max_file_bytes: u64,
) -> anyhow::Result<Option<String>> {
    let Some(format) = MediaFormat::sniff(bytes).filter(|f| f.is_image() && f.is_served()) else {
        return Ok(None);
    };
    if bytes.len() as u64 > max_file_bytes {
        return Ok(None);
    }
    let hash = Sha256Hex::of(bytes);
    let key = photo_key(form, &hash, format)?;
    put_once(storage, &key, bytes.to_vec(), format, &hash).await?;
    Ok(Some(key.as_str().to_owned()))
}

/// `listing`'s old photo keys replaced, in order, by the stored keys of the same files; a photo the old site
/// no longer serves (4xx), over the cap or no image is left out and counted in `missing`.
async fn carry_photos(
    http: &reqwest::Client,
    photos: &Photos,
    form: &str,
    storage: &dyn ObjectStorageService,
    listing: &mut Value,
    missing: &mut u64,
) -> anyhow::Result<()> {
    let Some(old) = listing.get("photos").and_then(Value::as_array).cloned() else {
        return Ok(());
    };
    let mut keys = Vec::with_capacity(old.len());
    for key in old.iter().filter_map(Value::as_str) {
        let url = photos.url(key)?;
        let response = http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        if response.status().is_client_error() {
            *missing += 1;
            continue;
        }
        let bytes = response
            .error_for_status()
            .with_context(|| format!("GET {url}"))?
            .bytes()
            .await
            .with_context(|| format!("GET {url} broke off"))?;
        match store_photo(&bytes, form, storage, photos.max_file_bytes).await? {
            Some(stored) => keys.push(stored),
            None => *missing += 1,
        }
    }
    listing["photos"] = json!(keys);
    Ok(())
}

impl Import {
    fn declared() -> anyhow::Result<Self> {
        serde_json::from_str(IMPORT)
            .context("config/gongzzang-listing-import.contract.json is not the import's shape")
    }

    /// `old` in the listing contract's shape, at version 1; `None` for a listing that is not published.
    fn to_contract(&self, old: Map<String, Value>) -> Option<Value> {
        if self
            .published_when
            .iter()
            .any(|(key, value)| old.get(key) != Some(value))
        {
            return None;
        }
        let mut listing = Map::new();
        let visibility = if old.get(&self.visibility.from) == Some(&Value::Bool(true)) {
            &self.visibility.when_true
        } else {
            &self.visibility.otherwise
        };
        listing.insert("visibility".to_owned(), json!(visibility));
        for (key, value) in old {
            if self.personal_fields.contains(&key)
                || self.ignored_fields.contains(&key)
                || key == self.visibility.from
            {
                continue;
            }
            let name = self
                .renamed
                .get(&key)
                .cloned()
                .unwrap_or_else(|| snake(&key));
            let value = if self.verbatim.contains(&key) {
                Some(value)
            } else {
                self.shaped(&name, value)
            };
            if let Some(value) = value.filter(|value| !value.is_null()) {
                listing.insert(name, value);
            }
        }
        let official: BTreeSet<String> = self
            .official_asset_fields
            .iter()
            .map(|name| snake(name))
            .collect();
        if let Some(Value::Array(assets)) = listing.get_mut("assets") {
            for asset in assets.iter_mut().filter_map(Value::as_object_mut) {
                asset.retain(|key, _| !official.contains(key));
            }
        }
        let deal = if listing.contains_key("deposit_krw") {
            "lease"
        } else {
            "sale"
        };
        let primary_pnu = listing
            .get("assets")
            .and_then(Value::as_array)
            .and_then(|assets| assets.iter().find(|asset| asset["is_primary"] == true))
            .and_then(|asset| asset.get("pnu").cloned());
        listing.insert("status".to_owned(), json!("published"));
        listing.insert("deal_type".to_owned(), json!(deal));
        listing.insert("version".to_owned(), json!(1));
        if let Some(pnu) = primary_pnu {
            listing.insert("primary_pnu".to_owned(), pnu);
        }
        Some(Value::Object(listing))
    }

    /// A value by the generic rule: nulls and nested ids dropped, names in snake case, codes in lower case.
    fn shaped(&self, name: &str, value: Value) -> Option<Value> {
        match value {
            Value::Null => None,
            Value::Object(map) => Some(Value::Object(
                map.into_iter()
                    .filter(|(key, _)| key != "id")
                    .filter_map(|(key, value)| {
                        let key = snake(&key);
                        self.shaped(&key, value).map(|value| (key, value))
                    })
                    .collect(),
            )),
            Value::Array(items) => Some(Value::Array(
                items
                    .into_iter()
                    .filter_map(|item| self.shaped(name, item))
                    .collect(),
            )),
            Value::String(text) if self.lowercased.contains(name) => {
                Some(Value::String(text.to_lowercase()))
            }
            other => Some(other),
        }
    }
}

/// `camelCase` as `snake_case`, a square-metre suffix (`Sqm`) as the contract's `m2`.
fn snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (index, character) in name.chars().enumerate() {
        if character.is_ascii_uppercase() && index > 0 {
            out.push('_');
        }
        out.push(character.to_ascii_lowercase());
    }
    match out.strip_suffix("_sqm") {
        Some(stem) => format!("{stem}_m2"),
        None => out,
    }
}

/// The top-level fields where `served` differs from `written`: an absent field is a null, two times are
/// the same instant, and the version is the store's.
fn differences(served: &Value, written: &Value) -> Vec<String> {
    let empty = Map::new();
    let served = served.as_object().unwrap_or(&empty);
    let written = written.as_object().unwrap_or(&empty);
    served
        .keys()
        .chain(written.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| key.as_str() != "version")
        .filter(|key| {
            let (left, right) = (
                served.get(*key).unwrap_or(&Value::Null),
                written.get(*key).unwrap_or(&Value::Null),
            );
            left != right && !same_instant(left, right)
        })
        .cloned()
        .collect()
}

fn same_instant(left: &Value, right: &Value) -> bool {
    match (left.as_str(), right.as_str()) {
        (Some(left), Some(right)) => matches!(
            (DateTime::parse_from_rfc3339(left), DateTime::parse_from_rfc3339(right)),
            (Ok(left), Ok(right)) if left == right
        ),
        _ => false,
    }
}

async fn get(http: &reqwest::Client, url: &str) -> anyhow::Result<Value> {
    http.get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .with_context(|| format!("GET {url}"))?
        .json()
        .await
        .with_context(|| format!("GET {url} is not JSON"))
}

/// Imports the old published listings and compares what the listing API serves with what was written.
///
/// # Errors
/// Refuses a declaration or contract that does not read, a failed request, a listing the contract
/// refuses, a failed write, and a listing served otherwise than it was written.
pub async fn run() -> anyhow::Result<()> {
    let import = Import::declared()?;
    let contract = Contract::load()?;
    let pool =
        foundation_publisher_core::ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await?;
    let http = reqwest::Client::builder()
        .user_agent(import.user_agent.clone())
        .timeout(Duration::from_secs(import.request_timeout_seconds))
        .build()
        .context("failed to build the listing import's HTTP client")?;
    let storage = live_write_bronze_object_storage_from_env()
        .await
        .context("failed to configure the photo store for the listing import")?;
    let form = import.photos.key_form()?;
    let markers = get(
        &http,
        &format!("{}{}", import.base_url, import.markers_path),
    )
    .await?;
    let parcels: BTreeSet<String> = markers["markers"]
        .as_array()
        .context("the markers answer holds no markers")?
        .iter()
        .filter(|marker| marker["type"] == import.marker_type.as_str())
        .filter_map(|marker| marker["details"]["pnu"].as_str().map(str::to_owned))
        .collect();
    let (mut read, mut skipped, mut written, mut unchanged, mut photos_missing) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let mut differing: BTreeMap<String, u64> = BTreeMap::new();
    for pnu in &parcels {
        let path = import.listings_at_parcel_path.replace("{pnu}", pnu);
        let answer = get(&http, &format!("{}{path}", import.base_url)).await?;
        let olds: Vec<Map<String, Value>> = serde_json::from_value(answer)
            .with_context(|| format!("{path} is not a list of listings"))?;
        for old in olds {
            read += 1;
            let Some(mut listing) = import.to_contract(old) else {
                skipped += 1;
                continue;
            };
            let id: Uuid = serde_json::from_value(listing["listing_id"].clone())
                .context("an old listing's id is not a UUID")?;
            carry_photos(
                &http,
                &import.photos,
                &form,
                storage.as_ref(),
                &mut listing,
                &mut photos_missing,
            )
            .await
            .with_context(|| format!("listing {id}'s photos"))?;
            let current = newest(&pool, id).await?;
            if current
                .as_ref()
                .is_some_and(|current| differences(current, &listing).is_empty())
            {
                unchanged += 1;
            } else {
                let next = current
                    .as_ref()
                    .and_then(|current| current["version"].as_i64())
                    .map_or(1, |version| version + 1);
                listing["version"] = json!(next);
                append(&pool, &contract, &listing)
                    .await
                    .with_context(|| format!("listing {id}"))?;
                written += 1;
            }
            let served = published(&pool, id)
                .await?
                .with_context(|| format!("listing {id} is not served after its write"))?;
            for field in differences(&served, &listing) {
                *differing.entry(field).or_default() += 1;
            }
        }
    }
    let summary = json!({
        "parcels": parcels.len(), "read": read, "not_published": skipped,
        "written": written, "unchanged": unchanged, "photos_missing": photos_missing,
        "differing_fields": differing,
        // Every run reads every listing, so one under a new code version rebuilt what it owes.
        code_change::REBUILT_UNDER: code_change::rebuild()?,
    });
    if !differing.is_empty() {
        bail!("the listing API serves listings otherwise than they were written: {summary}");
    }
    foundation_publisher_core::pipes::outcome(
        if written > 0 { "changed" } else { "unchanged" },
        Some(&summary),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old() -> Map<String, Value> {
        let value = json!({
            "id": "019e244b-3bcb-72f3-9b1e-d7ee187fed7f", "version": 3, "active": true,
            "reviewStatus": "APPROVED", "realOwnershipVerified": true, "createdAt": "2026-05-14T02:22:50.891518Z",
            "lastModifiedAt": "2026-05-14T05:27:44.568777Z", "contactPhone": "010-0000-0000",
            "createdBy": { "id": "x", "nickname": "y" }, "assetType": "LAND", "category": null,
            "transactionMethod": "DIRECT", "deposit": 1000, "monthlyRent": 10, "isPriceNegotiable": true,
            "descriptionJson": { "type": "doc", "content": [{ "type": "paragraph", "attrs": { "textAlign": "left", "id": "p1" } }] },
            "assets": [{ "id": "a1", "assetType": "LAND", "isPrimary": true, "orderNumber": 1,
                         "pnu": "9999910100100010000", "areaSqm": 12.5,
                         "landOptions": { "waterAvailable": true } }]
        });
        match value {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    #[test]
    fn an_old_listing_becomes_the_contracts_shape_without_its_person() -> anyhow::Result<()> {
        let listing = Import::declared()?
            .to_contract(old())
            .context("published")?;
        assert_eq!(Contract::load()?.violations(&listing), Vec::<String>::new());
        assert_eq!(
            listing["listing_id"],
            "019e244b-3bcb-72f3-9b1e-d7ee187fed7f"
        );
        assert_eq!(listing["version"], 1);
        assert_eq!(listing["deal_type"], "lease");
        assert_eq!(listing["visibility"], "public");
        let mut members_only = old();
        members_only.insert("businessMemberOnly".to_owned(), json!(true));
        let members_only = Import::declared()?
            .to_contract(members_only)
            .context("published")?;
        assert_eq!(members_only["visibility"], "verified_business");
        assert!(members_only.get("business_member_only").is_none());
        assert_eq!(listing["deposit_krw"], 1000);
        assert_eq!(listing["primary_pnu"], "9999910100100010000");
        assert!(
            listing["assets"][0].get("area_m2").is_none(),
            "an official area was copied"
        );
        assert_eq!(
            listing["assets"][0]["land_options"]["water_available"],
            true
        );
        assert_eq!(listing["assets"][0]["asset_type"], "land");
        assert!(listing["assets"][0].get("id").is_none());
        assert_eq!(
            listing["description"]["content"][0]["attrs"]["textAlign"],
            "left"
        );
        for gone in [
            "contactPhone",
            "contact_phone",
            "createdBy",
            "created_by",
            "category",
            "active",
            // Only a review of ours says it: staff opened the 등기부.
            "real_ownership_verified",
        ] {
            assert!(listing.get(gone).is_none(), "{gone} was carried");
        }
        Ok(())
    }

    #[test]
    fn a_listing_not_approved_is_not_imported() -> anyhow::Result<()> {
        let mut pending = old();
        pending.insert("reviewStatus".to_owned(), json!("PENDING"));
        assert!(Import::declared()?.to_contract(pending).is_none());
        Ok(())
    }

    #[test]
    fn an_old_photo_key_is_a_path_under_the_old_site_and_nothing_else() -> anyhow::Result<()> {
        let photos = Import::declared()?.photos;
        let url = photos.url("media/images/019f88dd-8846-7286-91b2-d38a0a0ad788.jpg")?;
        assert_eq!(
            url,
            format!(
                "{}media/images/019f88dd-8846-7286-91b2-d38a0a0ad788.jpg",
                photos.base_url
            )
        );
        for bad in [
            "",
            "/etc/x.jpg",
            "a/../b.jpg",
            "a.jpg?x=1",
            "//evil.example/a.jpg",
            "a b.jpg",
        ] {
            assert!(photos.url(bad).is_err(), "{bad} passed");
        }
        Ok(())
    }

    #[test]
    fn a_stored_photo_is_a_private_listing_photo_named_by_its_content() -> anyhow::Result<()> {
        let form = Import::declared()?.photos.key_form()?;
        let hash = Sha256Hex::parse(&"ab".repeat(32))?;
        assert_eq!(
            photo_key(&form, &hash, MediaFormat::Jpeg)?.as_str(),
            format!("media/listing-photo/sha256/{}.jpg", hash.as_str())
        );
        Ok(())
    }

    #[test]
    fn served_and_written_differ_only_by_value_not_by_null_or_time_spelling() {
        let written =
            json!({ "updated_at": "2026-05-14T05:27:44.568777Z", "version": 1, "tags": ["a"] });
        let served = json!({ "updated_at": "2026-05-14T05:27:44.568777+00:00", "version": 2, "place_id": null, "tags": ["b"] });
        assert_eq!(differences(&served, &written), vec!["tags".to_owned()]);
    }
}
