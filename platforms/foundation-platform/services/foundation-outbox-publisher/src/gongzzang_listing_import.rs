//! One-off (one-off: 옛 공짱 매물 이전 완료): the old Gongzzang's published listings into
//! the listing store, and each read back as the listing service reads it and compared.
//!
//! It reads the old public API and nothing else (owner 2026-12-17: read-only, the old account's settings and
//! deployments untouched): the markers name the parcels with a public listing, and one request a parcel
//! returns its listings whole. The old server gives a few markers at most an answer and says nothing of the rest, so an
//! answer that holds as many is asked again in quarters ([`markers`]), and nothing is written unless the listings read
//! are as many as the markers count ([`tally`]). The personal fields are dropped where they are read. What to drop, what to
//! rename and which values are codes is `config/gongzzang-listing-import.contract.json`; no listing field is
//! spelled here, and no official fact is copied (an asset keeps its PNU for the resolver; its place joins
//! the official values). What the declaration says the contract has no word for (`left_empty`) is left empty and counted;
//! anything else the contract refuses, of every listing, is told at once and stops a run before it writes ([`checked`]),
//! so an old field nothing names never passes unseen. A listing the store holds unchanged is not written again; a
//! changed one is its next version, but not one a member has written since it came: that one is theirs. Its result is
//! the run's outcome (`changed` when it wrote a version, else `unchanged`) with the counts as its summary; a listing the
//! store serves otherwise than it was written fails the run.
//!
//! The listings the old site showed business members alone it only counts: the members' import reads them in the copy of
//! the old database it restores, and this writes them ([`from_copy`]).
//!
//! Its photos are the old site's public files (the declaration's `photos`): each is fetched and stored once, as
//! received, at the customers' listing photo key of its bytes (the naming contract's form the declaration names,
//! private, never the edge-served store), and the listing names the stored key in its place. An image no screen reads
//! (a BMP under a .jpg name) is stored as its lossless PNG. A photo the old site no longer serves, or that is no image,
//! is left out and counted.
//!
//! A listing whose land is no longer there is imported all the same, and counted by what its land is now ([`land`]): a
//! number the registry could not carry on to today's stands on ended land, and nobody would see it.
//!
//! A rehearsal ([`REHEARSAL_ENV`], the lane's `rehearsal` job) writes and reads back each listing the same way and takes
//! each write back, so it leaves no row and no photo.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use anyhow::{ensure, Context};
use catalog_domain::building_unit_id_for_register_pk;
use chrono::{DateTime, Utc};
use foundation_listing_api::{
    fields::{lines, lines_mut, Contract, Fields},
    listing::{
        state::{Publication, Revision, State},
        store::{commit_in, load, load_to_write, Listing, Write},
    },
    place,
};
use foundation_outbox::ObjectStorageService;
use foundation_publisher_core::code_change;
use foundation_shared_kernel::{settings, MediaFormat, ObjectKey, Sha256Hex};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use collect::{
    bronze_object_storage::live_write_bronze_object_storage_from_env,
    media_store::{put_once, shown_master},
};

const IMPORT: &str = include_str!("../../../config/gongzzang-listing-import.contract.json");
const NAMING: &str = include_str!("../../../config/naming.contract.json");
/// Set by the lane's `rehearsal` job (`rehearsal_lane.py`), which reads the counts in this work directory.
const REHEARSAL_ENV: &str = "FOUNDATION_PLATFORM_GONGZZANG_LISTING_IMPORT_REHEARSAL";
const WORK_ENV: &str = "FOUNDATION_PLATFORM_GONGZZANG_LISTING_IMPORT_OUTPUT_DIR";

/// What the import reads of its declaration.
#[derive(Debug, Deserialize)]
struct Import {
    base_url: String,
    places_url: String,
    markers_path: String,
    markers_within: Area,
    markers_at_most: usize,
    marker_type: String,
    listings_at_parcel_path: String,
    user_agent: String,
    request_timeout_seconds: u64,
    published_when: Map<String, Value>,
    personal_fields: BTreeSet<String>,
    ignored_fields: BTreeSet<String>,
    official_asset_fields: BTreeSet<String>,
    renamed: BTreeMap<String, String>,
    /// The old API's name of an option its database calls by another word ([`Import::named_options`]).
    renamed_options: BTreeMap<String, String>,
    lowercased: BTreeSet<String>,
    /// The contract's word for an old code, by the field that holds it.
    renamed_codes: BTreeMap<String, BTreeMap<String, String>>,
    left_empty: LeftEmpty,
    not_carried_without: BTreeSet<String>,
    verbatim: BTreeSet<String>,
    visibility: Visibility,
    photos: Photos,
}

/// What an old listing says that the contract has no word of the same meaning for.
#[derive(Debug, Deserialize)]
struct LeftEmpty {
    fields: BTreeSet<String>,
    /// The codes, by the field that holds them.
    codes: BTreeMap<String, BTreeSet<String>>,
}

/// A box of the map, in degrees.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
struct Area {
    south: f64,
    west: f64,
    north: f64,
    east: f64,
}

impl Area {
    fn quarters(self) -> [Self; 4] {
        let (lat, lon) = (
            f64::midpoint(self.south, self.north),
            f64::midpoint(self.west, self.east),
        );
        let (low, high) = (Self { north: lat, ..self }, Self { south: lat, ..self });
        [
            Self { east: lon, ..low },
            Self { west: lon, ..low },
            Self { east: lon, ..high },
            Self { west: lon, ..high },
        ]
    }

    /// `path` with this box in it.
    fn asked(self, path: &str) -> String {
        [
            ("{south}", self.south),
            ("{west}", self.west),
            ("{north}", self.north),
            ("{east}", self.east),
        ]
        .into_iter()
        .fold(path.to_owned(), |path, (name, at)| {
            path.replace(name, &at.to_string())
        })
    }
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

/// Stores `bytes` once at its key in `form`: as received, or the lossless PNG of an image no screen reads. `None` when
/// over the cap or no image. Without a `storage` it names the key alone.
async fn store_photo(
    bytes: &[u8],
    form: &str,
    storage: Option<&dyn ObjectStorageService>,
    max_file_bytes: u64,
) -> anyhow::Result<Option<String>> {
    let Some(received) = MediaFormat::sniff(bytes).filter(|format| format.is_image()) else {
        return Ok(None);
    };
    if bytes.len() as u64 > max_file_bytes {
        return Ok(None);
    }
    let (bytes, format) = if received.is_served() {
        (Cow::Borrowed(bytes), received)
    } else {
        let Some(shown) = shown_master(bytes).await? else {
            return Ok(None);
        };
        (Cow::Owned(shown), MediaFormat::Png)
    };
    let hash = Sha256Hex::of(&bytes);
    let key = photo_key(form, &hash, format)?;
    if let Some(storage) = storage {
        put_once(storage, &key, bytes.into_owned(), format, &hash).await?;
    }
    Ok(Some(key.as_str().to_owned()))
}

/// `listing`'s old photo keys replaced, in order, by the stored keys of the same files; a photo the old site
/// no longer serves, over the cap or no image is left out and counted in `missing`.
async fn carry_photos(
    http: &reqwest::Client,
    photos: &Photos,
    form: &str,
    storage: Option<&dyn ObjectStorageService>,
    listing: &mut Fields,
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
        // The old store answers 403 for a file it does not hold.
        if matches!(response.status().as_u16(), 403 | 404 | 410) {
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
    listing.insert("photos".to_owned(), json!(keys));
    Ok(())
}

/// An old listing, read.
#[derive(Debug)]
struct Old {
    listing_id: Uuid,
    published_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    fields: Fields,
    /// What it says that was left empty ([`LeftEmpty`]), each `<field> <value>`.
    left_empty: BTreeSet<String>,
}

/// Says the old listing's `assets` as the contract does: a line of land is its parcel's, a building's or a unit's a space,
/// the first the old listing's own. Whether the land goes with the buildings is said when a sale has a line of land
/// wherever a building stands, that it is a part when units are all it has, and otherwise is its lister's to say.
fn says_what_it_offers(listing: &mut Fields) {
    let Some(Value::Array(assets)) = listing.remove("assets") else {
        return;
    };
    let mut assets: Vec<Fields> = assets
        .into_iter()
        .filter_map(|asset| match asset {
            Value::Object(asset) => Some(asset),
            _ => None,
        })
        .collect();
    assets.sort_by_key(|asset| {
        let first = asset.get("is_primary") == Some(&Value::Bool(true));
        (!first, asset.get("order_number").and_then(Value::as_i64))
    });
    let is = |asset: &Fields, kind: &str| asset.get("asset_type").is_some_and(|is| is == kind);
    let mut parcels: Vec<Fields> = Vec::new();
    let mut spaces: Vec<Fields> = Vec::new();
    for mut asset in assets.clone() {
        let Some(pnu) = asset.remove("pnu") else {
            continue;
        };
        let at = parcels.iter().position(|parcel| parcel["pnu"] == pnu);
        let at = at.unwrap_or_else(|| {
            parcels.push(Fields::from_iter([("pnu".to_owned(), pnu.clone())]));
            parcels.len() - 1
        });
        if is(&asset, "land") {
            if let Some(Value::Object(utilities)) = asset.remove("land_options") {
                parcels[at].extend(utilities);
            }
            continue;
        }
        let mut space = Fields::from_iter([("pnu".to_owned(), pnu)]);
        for name in ["building_register_key", "facility_type"] {
            if let Some(said) = asset.remove(name) {
                space.insert(name.to_owned(), said);
            }
        }
        if is(&asset, "unit") {
            if let Some(key) = space.get("building_register_key").and_then(Value::as_str) {
                let unit = json!(building_unit_id_for_register_pk(key));
                space.insert("unit_id".to_owned(), unit);
            }
            for (name, said) in [("name", "ho_name"), ("area_m2", "exclusive_area_m2")] {
                if let Some(said) = asset.remove(said) {
                    space.insert(name.to_owned(), said);
                }
            }
            // Which way its floor counts is said of a unit typed by hand alone.
            let number = asset.get("floor_number").and_then(Value::as_i64);
            if let (Some(kind), Some(number)) = (asset.get("floor_type"), number) {
                let floor = json!({ "floor_kind": kind, "floor_number": number.unsigned_abs() });
                space.insert("floors".to_owned(), json!([floor]));
            }
        }
        let mut facilities = Fields::new();
        for options in ["building_options", "unit_options"] {
            if let Some(Value::Object(options)) = asset.remove(options) {
                facilities.extend(options);
            }
        }
        facilities.remove("is_knowledge_center");
        if !facilities.is_empty() {
            space.insert("facilities".to_owned(), Value::Object(facilities));
        }
        spaces.push(space);
    }
    let land_at = |pnu: &Value| {
        assets
            .iter()
            .any(|asset| is(asset, "land") && asset.get("pnu") == Some(pnu))
    };
    let any = |kind: &str| assets.iter().any(|asset| is(asset, kind));
    let land_only = spaces.is_empty() || listing.get("category").is_some_and(|is| is == "land");
    let scope = if land_only {
        None
    } else if any("unit") && !any("building") {
        Some("part")
    } else if listing["deal_type"] == "sale"
        && !any("unit")
        && spaces.iter().all(|space| land_at(&space["pnu"]))
    {
        Some("all")
    } else {
        None
    };
    if let Some(scope) = scope {
        listing.insert("scope".to_owned(), json!(scope));
    }
    listing.insert("parcels".to_owned(), json!(parcels));
    listing.insert("spaces".to_owned(), json!(spaces));
}

/// Names each unit of `fields` by the register, or as its lister wrote it, and says which.
///
/// The old site gives a unit picked from the register that unit's number, and one typed by hand its building's or one of
/// the site's own, so until here its line has the id its number would give it ([`says_what_it_offers`]). An id the
/// register knows says all of the unit. Any other goes with the number, and the ho, the area and the floor its lister
/// wrote tell the unit, never the register's unit of that ho: they are often of a part of it.
async fn name_units(
    places: &place::Places,
    fields: &mut Fields,
) -> anyhow::Result<Vec<&'static str>> {
    let mut named = Vec::new();
    let is_unit = |space: &&mut Fields| {
        let said = ["unit_id", "name", "area_m2"];
        said.iter().any(|name| space.contains_key(*name))
    };
    for space in lines_mut(fields, "spaces").filter(is_unit) {
        let text = |name: &str| space.get(name).and_then(Value::as_str);
        let known = match (text("pnu"), text("unit_id")) {
            (Some(pnu), Some(unit)) => places.named(pnu).await?.contains(unit),
            _ => false,
        };
        let otherwise: &[&str] = if known {
            &["name", "area_m2", "floors"]
        } else {
            &["unit_id"]
        };
        for name in otherwise.iter().chain(&["building_register_key"]) {
            space.remove(*name);
        }
        named.push(if known { "registered" } else { "as_written" });
    }
    Ok(named)
}

/// `fields` as they are written over `before`: each parcel's place and each space's id the ones it had.
async fn as_written(mut fields: Fields, before: Option<&Listing>) -> Fields {
    let before = before.map(|before| &before.standing);
    place::on_write(None, &mut fields, before).await;
    let mut had: Vec<Fields> = before
        .into_iter()
        .flat_map(|before| lines(before, "spaces").cloned())
        .collect();
    for space in lines_mut(&mut fields, "spaces") {
        let same = had.iter().position(|had| {
            let mut had = had.clone();
            had.remove("space_id");
            had == *space
        });
        let id = same.and_then(|at| had.swap_remove(at).remove("space_id"));
        let id = id.unwrap_or_else(|| json!(Uuid::now_v7()));
        space.insert("space_id".to_owned(), id);
    }
    fields
}

impl Import {
    fn declared() -> anyhow::Result<Self> {
        serde_json::from_str(IMPORT)
            .context("config/gongzzang-listing-import.contract.json is not the import's shape")
    }

    fn client(&self) -> anyhow::Result<reqwest::Client> {
        reqwest::Client::builder()
            .user_agent(self.user_agent.clone())
            .timeout(Duration::from_secs(self.request_timeout_seconds))
            .build()
            .context("failed to build the listing import's HTTP client")
    }

    /// The `options` the old database keeps of an asset of `kind`, by the names its API answers them under.
    fn named_options(&self, kind: &str, options: Map<String, Value>) -> Map<String, Value> {
        let kind = format!("{}_", kind.to_uppercase());
        options
            .into_iter()
            .map(|(name, said)| {
                let own = name.strip_prefix(&kind).unwrap_or(&name);
                let renamed = self.renamed_options.get(own).cloned();
                let named = renamed.unwrap_or_else(|| camel(&own.to_lowercase()));
                (named, said)
            })
            .collect()
    }

    /// `old` in the listing contract's shape; `None` for a listing that is not published.
    fn to_contract(&self, old: Map<String, Value>) -> anyhow::Result<Option<Old>> {
        if self
            .published_when
            .iter()
            .any(|(key, value)| old.get(key) != Some(value))
        {
            return Ok(None);
        }
        let (mut listing, mut left_empty) = (Map::new(), BTreeSet::new());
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
                self.shaped(&name, value, &mut left_empty)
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
                // A building typed by hand has a number of the old site's own: the register's are digits alone.
                let key = asset.get("building_register_key").and_then(Value::as_str);
                if key.is_some_and(|key| !key.bytes().all(|byte| byte.is_ascii_digit())) {
                    asset.remove("building_register_key");
                    left_empty.insert("building_register_key of the old site's own".to_owned());
                }
            }
        }
        let deal = if listing.contains_key("deposit_krw") {
            "lease"
        } else {
            "sale"
        };
        listing.insert("deal_type".to_owned(), json!(deal));
        listing.remove("asset_type");
        if let Some(kind) = listing.remove("occupancy_status") {
            listing.insert("occupancy".to_owned(), json!({ "kind": kind }));
        }
        says_what_it_offers(&mut listing);
        let mut row = |name: &str| {
            let said = listing
                .remove(name)
                .with_context(|| format!("an old listing says no {name}"))?;
            anyhow::Ok(said)
        };
        Ok(Some(Old {
            listing_id: serde_json::from_value(row("listing_id")?)
                .context("an old listing's id is not a UUID")?,
            published_at: serde_json::from_value(row("published_at")?)
                .context("an old listing's day is no time")?,
            updated_at: serde_json::from_value(row("updated_at")?)
                .context("an old listing's last change is no time")?,
            fields: listing,
            left_empty,
        }))
    }

    /// A value by the generic rule: nulls and nested ids dropped, names in snake case, codes in lower case and by the
    /// contract's word, and what is left empty (`left_empty`) told there.
    fn shaped(&self, name: &str, value: Value, left_empty: &mut BTreeSet<String>) -> Option<Value> {
        match value {
            Value::Null => None,
            said if self.left_empty.fields.contains(name) => {
                let said = said
                    .as_str()
                    .map_or_else(|| said.to_string(), str::to_lowercase);
                left_empty.insert(format!("{name} {said}"));
                None
            }
            Value::Object(map) => Some(Value::Object(
                map.into_iter()
                    .filter(|(key, _)| key != "id")
                    .filter_map(|(key, value)| {
                        let key = snake(&key);
                        self.shaped(&key, value, left_empty)
                            .map(|value| (key, value))
                    })
                    .collect(),
            )),
            Value::Array(items) => {
                let empty = items.is_empty();
                let kept: Vec<Value> = items
                    .into_iter()
                    .filter_map(|item| self.shaped(name, item, left_empty))
                    .collect();
                (empty || !kept.is_empty()).then_some(Value::Array(kept))
            }
            Value::String(text) if self.lowercased.contains(name) => {
                let code = text.to_lowercase();
                let codes = self.left_empty.codes.get(name);
                if codes.is_some_and(|codes| codes.contains(&code)) {
                    left_empty.insert(format!("{name} {code}"));
                    return None;
                }
                let ours = self
                    .renamed_codes
                    .get(name)
                    .and_then(|codes| codes.get(&code));
                Some(Value::String(ours.unwrap_or(&code).clone()))
            }
            other => Some(other),
        }
    }

    /// What the contract refuses of `old`: each field and what it says there. A number, a yes or no and a code are told
    /// as they are; another text may be a person's. The photos are named by the old site's keys until they are carried,
    /// so a key is refused only when it could not be asked for.
    fn refusals(&self, contract: &Contract, old: &Old) -> BTreeMap<String, String> {
        let mut fields = old.fields.clone();
        let photos = fields.remove("photos");
        let wrong = contract.violations(&fields);
        let fields = Value::Object(fields);
        let keys = photos.iter().filter_map(Value::as_array).flatten();
        let unasked = keys
            .enumerate()
            .filter(|(_, key)| key.as_str().is_none_or(|key| self.photos.url(key).is_err()))
            .map(|(at, _)| (format!("photos[{at}]"), "no plain object path".to_owned()));
        wrong
            .into_iter()
            .map(|wrong| {
                let at = format!("/{}", wrong.field.replace(['.', '['], "/").replace(']', ""));
                let mut names = at.rsplit('/').filter(|part| part.parse::<usize>().is_err());
                let name = names.next().unwrap_or_default();
                let coded = name == "kind" || self.lowercased.contains(name);
                let told = match fields.pointer(&at) {
                    None => "nothing".to_owned(),
                    Some(said @ (Value::Bool(_) | Value::Number(_))) => said.to_string(),
                    Some(Value::String(said)) if coded || is_old_code(said) => said.clone(),
                    Some(_) => "no code".to_owned(),
                };
                (wrong.field, told)
            })
            .chain(unasked)
            .collect()
    }
}

/// Whether `said` is written as the old site writes a code: a person's name is not.
fn is_old_code(said: &str) -> bool {
    !said.is_empty() && said.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
}

/// Old listings, and what of them our contract does not take.
#[derive(Debug, Default)]
struct Checked {
    /// Those to write.
    olds: Vec<Old>,
    /// How many of them say each thing that was left empty ([`LeftEmpty`]).
    left_empty: BTreeMap<String, u64>,
    /// Those not written for want of a field no value is made up for (`not_carried_without`), by the field.
    not_carried: BTreeMap<String, Vec<Uuid>>,
    /// What else the contract refuses, by the listing ([`Import::refusals`]).
    refused: BTreeMap<Uuid, BTreeMap<String, String>>,
}

impl Checked {
    fn told(&self) -> Value {
        json!({"left_empty": self.left_empty, "not_carried_without": self.not_carried, "refused": self.refused})
    }
}

/// Every one of `olds` held against the contract, to the last, so one run tells all there is to decide.
fn checked(import: &Import, contract: &Contract, olds: Vec<Old>) -> Checked {
    let mut read = Checked::default();
    for old in olds {
        let refused = import.refusals(contract, &old);
        let lacks = |field: &String| {
            import.not_carried_without.contains(field) && !old.fields.contains_key(field)
        };
        if let Some(lacking) = refused.keys().next().filter(|_| refused.keys().all(lacks)) {
            let of_it = read.not_carried.entry(lacking.clone()).or_default();
            of_it.push(old.listing_id);
        } else if refused.is_empty() {
            for said in &old.left_empty {
                *read.left_empty.entry(said.clone()).or_default() += 1;
            }
            read.olds.push(old);
        } else {
            read.refused.insert(old.listing_id, refused);
        }
    }
    read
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

/// The fields where `served` differs from `written`.
fn differences(served: &Fields, written: &Fields) -> Vec<String> {
    served
        .keys()
        .chain(written.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| served.get(*key) != written.get(*key))
        .cloned()
        .collect()
}

/// Whether a member or a reviewer wrote a version of the listing, or one ended it: it is ours from then on.
async fn written_here(at: impl sqlx::PgExecutor<'_>, listing_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM listing.listing_version WHERE listing_id = $1 \
         AND (written_by IS NOT NULL OR written_as = 'staff' OR publication = 'closed'))",
    )
    .bind(listing_id)
    .fetch_one(at)
    .await
}

/// The listing `old` is now, over `before` when the store has it.
fn listed(old: &Old, fields: Fields, before: Option<&Listing>, contract: &Contract) -> Listing {
    let out = (Publication::Published, Revision::None);
    let now = before.map_or_else(
        || Listing {
            listing_id: old.listing_id,
            version: 1,
            state: State::MADE.after(1, out.0, out.1),
            organization: None,
            owner: None,
            standing: fields.clone(),
            body: fields.clone(),
            contract: contract.id.clone(),
            published_at: None,
            co_brokerage: false,
            updated_at: old.updated_at,
        },
        |before| before.next(out, fields.clone()),
    );
    Listing {
        contract: contract.id.clone(),
        published_at: Some(old.published_at),
        updated_at: old.updated_at,
        ..now
    }
}

/// What a run did with an old listing.
#[derive(Debug, PartialEq, Eq)]
enum Carried {
    /// Someone here has written it since it came: it is theirs.
    Held,
    Unchanged,
    /// A rehearsal's write of a listing that did not change.
    Tried,
    Written,
}

/// Writes `old` as its next version where it differs and reads it back as the listing service does: what was done, and
/// the fields served otherwise than written. A rehearsal takes the write back, each listing's in its own short
/// transaction; with `try_same` it writes one that did not change, too.
async fn carry(
    pool: &sqlx::PgPool,
    contract: &Contract,
    old: &Old,
    rehearsal: bool,
    try_same: bool,
) -> anyhow::Result<(Carried, Vec<String>)> {
    let id = old.listing_id;
    let mut tx = pool.begin().await?;
    let before = load_to_write(&mut tx, id).await?;
    // Asked again now that no one else writes it: someone may have while its photos were carried.
    if written_here(&mut *tx, id).await? {
        return Ok((Carried::Held, Vec::new()));
    }
    let fields = as_written(old.fields.clone(), before.as_ref()).await;
    let same = before.as_ref().is_some_and(|before| {
        before.standing == fields
            && before.published_at == Some(old.published_at)
            && before.updated_at == old.updated_at
    });
    let done = match (same, rehearsal && try_same) {
        (false, _) => Carried::Written,
        (true, true) => Carried::Tried,
        (true, false) => Carried::Unchanged,
    };
    if done != Carried::Unchanged {
        let violations = contract.violations(&fields);
        ensure!(
            violations.is_empty(),
            "listing {id} breaks the contract: {violations:?}"
        );
        let now = listed(old, fields.clone(), before.as_ref(), contract);
        let write = Write {
            action: "import",
            actor: None,
            member: None,
            written_as: "system",
            reason: None,
            beside: None,
        };
        commit_in(&mut tx, contract, before.as_ref(), &now, None, &write)
            .await
            .with_context(|| format!("listing {id}"))?;
    }
    let served = if rehearsal {
        let served = load(&mut tx, id).await?;
        tx.rollback().await?;
        served
    } else {
        tx.commit().await?;
        load(&mut *pool.acquire().await?, id).await?
    };
    let served = served
        .filter(|served| served.state.publication == Publication::Published)
        .with_context(|| format!("listing {id} is not out after its write"))?
        .standing;
    Ok((done, differences(&served, &fields)))
}

/// What the old site's markers say is out.
#[derive(Debug, Default, PartialEq, Eq)]
struct Marked {
    /// Each parcel with a public listing, and how many it has.
    parcels: BTreeMap<String, u64>,
    /// Listings the markers only count: those for business members alone.
    business_only: u64,
}

/// Adds `answer`'s markers to `marked`; `false`, and nothing added, when it holds as many as the old server gives at
/// most: it names no one it left out.
fn add_markers(import: &Import, answer: &Value, marked: &mut Marked) -> anyhow::Result<bool> {
    let listings: Vec<&Value> = answer["markers"]
        .as_array()
        .context("the markers answer holds no markers")?
        .iter()
        .filter(|marker| marker["type"] == import.marker_type.as_str())
        .collect();
    if listings.len() >= import.markers_at_most {
        return Ok(false);
    }
    for marker in listings {
        let at = &marker["details"];
        let pnu = at["pnu"].as_str().context("a marker names no parcel")?;
        let count = at["pnuPropertyCount"]
            .as_u64()
            .context("a marker counts no listing")?;
        marked.parcels.insert(pnu.to_owned(), count);
    }
    marked.business_only += answer["metadata"]["hiddenBusinessMemberOnlyCount"]
        .as_u64()
        .context("the markers answer does not count the listings it hides")?;
    Ok(true)
}

/// Every parcel with a public listing, by the old site's markers: a full answer's area is asked again in quarters.
async fn markers(http: &reqwest::Client, import: &Import) -> anyhow::Result<Marked> {
    let mut marked = Marked::default();
    let mut areas = vec![import.markers_within];
    while let Some(area) = areas.pop() {
        let url = format!("{}{}", import.base_url, area.asked(&import.markers_path));
        if !add_markers(import, &get(http, &url).await?, &mut marked)? {
            // Some 100 m: that many parcels are not in it.
            ensure!(
                area.north - area.south > 0.001,
                "an area too small to be full is: the old server's answers cannot be told apart"
            );
            areas.extend(area.quarters());
        }
    }
    Ok(marked)
}

/// The published listings of the old database's copy, each as the old public API answers it but for the case of its names:
/// what the listing says and its photos. No person is read, and `gz_core.sale_property`'s other columns are not asked.
///
/// The options (`options`, `multi_select_options`) have the database's own names here: [`beside`] gives them the API's.
pub const COPIED: &str = "SELECT p.id, p.active, p.review_status, p.business_member_only, p.category, p.transaction_method, \
     p.occupancy_status, p.sale_price, p.deposit, p.monthly_rent, p.management_fee, p.is_price_negotiable, \
     p.description_json, p.available_from, p.listing_source, p.is_move_in_date_negotiable, p.move_in_type, \
     p.created_at, p.last_modified_at, \
     ARRAY(SELECT f.file_key FROM gz_core.sale_property_photo f WHERE f.sale_property_id = p.id ORDER BY f.order_number) \
         AS photos, \
     ARRAY(SELECT t.tag FROM gz_core.sale_property_tag t WHERE t.sale_property_id = p.id ORDER BY t.order_number) AS tags, \
     (SELECT jsonb_agg(jsonb_build_object('asset_type', a.asset_type, 'is_primary', a.is_primary, \
          'order_number', a.order_number, 'pnu', a.pnu, 'building_register_key', a.building_register_key, \
          'building_register_type', a.building_register_type, 'facility_type', a.category, 'ho_name', a.ho_name, \
          'exclusive_area_sqm', a.exclusive_area_sqm, 'floor_type', a.floor_type, 'floor_number', a.floor_number, \
          lower(a.asset_type::text) || '_options', coalesce(a.options, '{}') || coalesce(a.multi_select_options, '{}') || \
              coalesce((SELECT jsonb_build_object('hoist_cranes', jsonb_agg(jsonb_build_object( \
                  'capacity_ton', c.capacity_ton, 'structure_type', c.structure_type, 'operation_type', c.operation_type, \
                  'lifting_height_m', c.lifting_height_m, 'installation_type', c.installation_type, \
                  'order_number', c.order_number, 'lifting_type', c.lifting_type) ORDER BY c.order_number)) \
                  FROM gz_core.sale_property_asset_hoist_crane c WHERE c.sale_property_asset_id = a.id HAVING count(*) > 0), \
                  '{}')) ORDER BY a.order_number) \
      FROM gz_core.sale_property_asset a WHERE a.sale_property_id = p.id) AS assets \
     FROM gz_core.sale_property p WHERE p.active AND p.review_status::text = 'APPROVED' AND p.deleted_at IS NULL \
         AND p.archived_at IS NULL AND p.transaction_completed_at IS NULL ORDER BY p.id";

/// `snake_case` as `camelCase`; a name without an underscore as it is.
fn camel(name: &str) -> String {
    let mut words = name.split('_');
    let mut out = words.next().unwrap_or_default().to_owned();
    for word in words {
        let mut letters = word.chars();
        out.extend(letters.next().map(|first| first.to_ascii_uppercase()));
        out.push_str(letters.as_str());
    }
    out
}

/// `value` with every name in the API's case; what `verbatim` names is left as it is.
fn as_answered(value: Value, verbatim: &BTreeSet<String>) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(name, value)| {
                    let name = camel(&name);
                    let value = if verbatim.contains(&name) {
                        value
                    } else {
                        as_answered(value, verbatim)
                    };
                    (name, value)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| as_answered(item, verbatim))
                .collect(),
        ),
        other => other,
    }
}

/// Whether nothing is said: the API answers an empty list where the copy has no such option.
fn says_nothing(said: &Value) -> bool {
    said.is_null() || said.as_array().is_some_and(Vec::is_empty)
}

/// Counts in `found` the names under which `here` and `there` differ: never a value.
fn paths(at: &str, here: &Value, there: &Value, found: &mut BTreeSet<String>) {
    match (here, there) {
        (Value::Object(here), Value::Object(there)) => {
            for name in here.keys().chain(there.keys()) {
                let (one, other) = (here.get(name), there.get(name));
                let none = Value::Null;
                paths(
                    &format!("{at}.{name}"),
                    one.unwrap_or(&none),
                    other.unwrap_or(&none),
                    found,
                );
            }
        }
        (Value::Array(here), Value::Array(there)) if here.len() == there.len() => {
            for (one, other) in here.iter().zip(there) {
                paths(at, one, other, found);
            }
        }
        _ if here == there || (says_nothing(here) && says_nothing(there)) => {}
        // The same number, kept once with a fraction and once without.
        _ if here.as_f64().is_some() && here.as_f64() == there.as_f64() => {}
        _ => {
            found.insert(at.trim_start_matches('.').to_owned());
        }
    }
}

/// The copy's listings for business members alone that the contract takes, and how the copy's published listings
/// (`copied`, the rows of [`COPIED`]) read beside those the old API `marked` and `answered`: by name, number and code
/// alone.
///
/// They agree when every listing the API counts is read, and those both hold say the same: only then is one written.
fn beside(
    import: &Import,
    contract: &Contract,
    copied: Vec<Map<String, Value>>,
    marked: &Marked,
    answered: &[Old],
) -> (Vec<Old>, Value) {
    let (mut copies, mut hidden) = (BTreeMap::new(), Vec::new());
    let (mut business_only, mut unread) = (0_u64, BTreeMap::<String, u64>::new());
    let mut options_said = BTreeSet::new();
    for mut row in copied {
        let assets = row.get_mut("assets").and_then(Value::as_array_mut);
        let assets = assets.into_iter().flatten();
        for (name, kept) in assets.filter_map(Value::as_object_mut).flatten() {
            let kind = name.strip_suffix("_options");
            if let (Some(kind), Some(options)) = (kind, kept.as_object_mut()) {
                options_said.extend(options.keys().map(|option| format!("{name}.{option}")));
                *options = import.named_options(kind, std::mem::take(options));
            }
        }
        let Value::Object(row) = as_answered(Value::Object(row), &import.verbatim) else {
            continue;
        };
        let business = row.get(&import.visibility.from) == Some(&Value::Bool(true));
        business_only += u64::from(business);
        // The error's own words alone: what it came of would name a value.
        let why = match import.to_contract(row) {
            Ok(Some(old)) if business => {
                hidden.push(old);
                continue;
            }
            Ok(Some(old)) => {
                copies.insert(old.listing_id, old);
                continue;
            }
            Ok(None) => "it is not published".to_owned(),
            Err(error) => error.to_string(),
        };
        *unread.entry(why).or_default() += 1;
    }
    let hidden = checked(import, contract, hidden);
    let (mut same, mut changed_since, mut not_copied) = (0_u64, 0_u64, 0_u64);
    let mut differing = BTreeMap::<String, u64>::new();
    let public = copies.len();
    for old in answered {
        match copies.remove(&old.listing_id) {
            None => not_copied += 1,
            Some(copy) if copy.updated_at != old.updated_at => changed_since += 1,
            Some(copy) => {
                let mut found = BTreeSet::new();
                paths(
                    "",
                    &Value::Object(copy.fields),
                    &Value::Object(old.fields.clone()),
                    &mut found,
                );
                same += u64::from(found.is_empty());
                for name in found {
                    *differing.entry(name).or_default() += 1;
                }
            }
        }
    }
    let said: u64 = marked.parcels.values().sum();
    let taken = hidden.olds.len() + hidden.not_carried.values().map(Vec::len).sum::<usize>();
    let agree = said == answered.len() as u64
        && marked.business_only == taken as u64
        && unread.is_empty()
        && differing.is_empty();
    let told = json!({
        "agree": agree, "answered": {"public": said, "business_only": marked.business_only},
        "copied": {"public": public, "business_only": business_only}, "unread": unread,
        "read_alike": same, "differing_fields": differing, "changed_since_the_copy": changed_since,
        "not_in_the_copy": not_copied, "out_in_the_copy_alone": copies.len(), "contract": hidden.told(),
        "options": options_said,
    });
    (hidden.olds, told)
}

/// Writes the copy's listings for business members alone, which the old API only counts, and says by name and number how
/// the copy (`copied`, the rows of [`COPIED`]) reads beside that API ([`beside`]).
///
/// Where the copy goes on to the members' import (`hands_on`), the public listings are written with them, so each listing
/// is here when its owner comes, and none is unless the two agree. Otherwise theirs alone are rehearsed.
///
/// # Errors
/// The old API cannot be read, a row or an answer is no listing, the two do not agree, or a write fails.
pub async fn from_copy(copied: Vec<Map<String, Value>>, hands_on: bool) -> anyhow::Result<Value> {
    let import = Import::declared()?;
    let contract = Contract::load()?;
    let http = import.client()?;
    let marked = markers(&http, &import).await?;
    let (answered, _) = listings(&http, &import, &marked).await?;
    let (mut olds, mut told) = beside(&import, &contract, copied, &marked, &answered);
    let answered = checked(&import, &contract, answered);
    told["contract_of_the_public"] = answered.told();
    if hands_on {
        ensure!(
            told["agree"] == true && answered.refused.is_empty(),
            "the copy does not tell the old listings as the old API does, or our contract refuses one, so none is \
             written: {told}"
        );
        olds.extend(answered.olds);
    }
    let done = Box::pin(carry_all(&import, &contract, &http, olds, !hands_on)).await?;
    told[if hands_on { "imported" } else { "rehearsed" }] = json!(done);
    Ok(told)
}

/// The listings the old site says are out against those `read` and out: as many, or the run stops before it writes.
fn tally(marked: &Marked, out: u64) -> anyhow::Result<Value> {
    let said: u64 = marked.parcels.values().sum();
    ensure!(
        said == out,
        "the old site counts {said} public listings and {out} were read"
    );
    Ok(json!({"said": said + marked.business_only, "read": out,
        "not_read": {"business_only": marked.business_only}}))
}

/// The listings out at the `marked` parcels, mapped, and how many were answered.
async fn listings(
    http: &reqwest::Client,
    import: &Import,
    marked: &Marked,
) -> anyhow::Result<(Vec<Old>, u64)> {
    let (mut out, mut read) = (Vec::new(), 0);
    for pnu in marked.parcels.keys() {
        let path = import.listings_at_parcel_path.replace("{pnu}", pnu);
        let answer = get(http, &format!("{}{path}", import.base_url)).await?;
        let olds: Vec<Map<String, Value>> = serde_json::from_value(answer)
            .with_context(|| format!("{path} is not a list of listings"))?;
        for old in olds {
            read += 1;
            out.extend(import.to_contract(old)?);
        }
    }
    Ok((out, read))
}

/// What the lands of a listing are now, each said once: `current` alone when all of them are.
async fn land(places: &place::Places, fields: &Fields) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for pnu in lines(fields, "parcels").filter_map(|parcel| parcel.get("pnu")?.as_str()) {
        found.insert(places.standing(pnu).await);
    }
    if found.len() > 1 {
        found.remove("current");
    }
    found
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

/// What a run did with the old listings it read.
#[derive(Debug, Default, serde::Serialize)]
struct Imported {
    /// In a rehearsal, those a run would write.
    written: u64,
    unchanged: u64,
    tried_unchanged: u64,
    /// Left as they are: someone here has written them since they came.
    a_members: u64,
    photos_missing: u64,
    differing_fields: BTreeMap<String, u64>,
    /// The listings by what their land is now ([`land`]).
    land: BTreeMap<String, u64>,
    /// The units by how they are named ([`name_units`]).
    units: BTreeMap<&'static str, u64>,
}

/// Writes each of `olds` and its photos into the listing store ([`carry`]); a rehearsal takes each write back.
async fn carry_all(
    import: &Import,
    contract: &Contract,
    http: &reqwest::Client,
    olds: Vec<Old>,
    rehearsal: bool,
) -> anyhow::Result<Imported> {
    let pool =
        foundation_publisher_core::ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await?;
    let storage = if rehearsal {
        None
    } else {
        Some(
            live_write_bronze_object_storage_from_env()
                .await
                .context("failed to configure the photo store for the listing import")?,
        )
    };
    let form = import.photos.key_form()?;
    let places = place::Places::new(&import.places_url, None)?;
    let mut done = Imported::default();
    for mut old in olds {
        let id = old.listing_id;
        for standing in land(&places, &old.fields).await {
            *done.land.entry(standing).or_default() += 1;
        }
        if written_here(&pool, id).await? {
            done.a_members += 1;
            continue;
        }
        let units = name_units(&places, &mut old.fields).await;
        for named in units.with_context(|| format!("listing {id}'s units"))? {
            *done.units.entry(named).or_default() += 1;
        }
        carry_photos(
            http,
            &import.photos,
            &form,
            storage.as_deref(),
            &mut old.fields,
            &mut done.photos_missing,
        )
        .await
        .with_context(|| format!("listing {id}'s photos"))?;
        let try_same = done.tried_unchanged == 0;
        let (carried, otherwise) = carry(&pool, contract, &old, rehearsal, try_same).await?;
        match carried {
            Carried::Held => done.a_members += 1,
            Carried::Unchanged => done.unchanged += 1,
            Carried::Tried => done.tried_unchanged += 1,
            Carried::Written => done.written += 1,
        }
        for field in otherwise {
            *done.differing_fields.entry(field).or_default() += 1;
        }
    }
    ensure!(
        done.differing_fields.is_empty(),
        "the listing store reads back otherwise than it was written: {done:?}"
    );
    Ok(done)
}

/// Imports the old public listings and compares what the listing service reads with what was written.
///
/// # Errors
/// Refuses a declaration or contract that does not read, a failed request, listings other in number than the old site
/// counts, a listing the contract refuses (a rehearsal tells them and tries the others), a failed write, a listing served
/// otherwise than it was written, and a rehearsal that wrote none.
pub async fn run() -> anyhow::Result<()> {
    let import = Import::declared()?;
    let contract = Contract::load()?;
    let http = import.client()?;
    let rehearsal = settings::one_switch(REHEARSAL_ENV)?.unwrap_or(false);
    let marked = markers(&http, &import).await?;
    let (olds, read) = listings(&http, &import, &marked).await?;
    let skipped = read - olds.len() as u64;
    let tally = tally(&marked, olds.len() as u64)?;
    let read_as = checked(&import, &contract, olds);
    let told = read_as.told();
    ensure!(
        rehearsal || read_as.refused.is_empty(),
        "the contract refuses what these old listings say, so none is written: {told}"
    );
    let done = Box::pin(carry_all(
        &import,
        &contract,
        &http,
        read_as.olds,
        rehearsal,
    ))
    .await?;
    let summary = json!({
        "parcels": marked.parcels.len(), "tally": tally, "read": read, "not_published": skipped, "contract": told,
        "listings": done,
        // Every run reads every listing, so one under a new code version rebuilt what it owes.
        code_change::REBUILT_UNDER: code_change::rebuild()?,
    });
    if rehearsal {
        ensure!(
            done.written + done.tried_unchanged > 0,
            "no listing was written: {summary}"
        );
        let said = std::path::Path::new(&settings::required(WORK_ENV)?).join("summary.json");
        std::fs::write(
            &said,
            json!({"outcome": "rehearsed", "diff": summary}).to_string(),
        )
        .with_context(|| format!("{} could not be written", said.display()))?;
        return Ok(());
    }
    foundation_publisher_core::pipes::outcome(
        if done.written > 0 {
            "changed"
        } else {
            "unchanged"
        },
        Some(&summary),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use foundation_listing_api::listing::state::ClosedReason;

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
        let read = |old| anyhow::Ok(Import::declared()?.to_contract(old)?.context("published")?);
        let Old {
            listing_id,
            fields: listing,
            ..
        } = read(old())?;
        assert_eq!(Contract::load()?.violations(&listing), []);
        assert_eq!(
            listing_id.to_string(),
            "019e244b-3bcb-72f3-9b1e-d7ee187fed7f"
        );
        assert_eq!(listing["deal_type"], "lease");
        assert_eq!(listing["visibility"], "public");
        let mut members_only = old();
        members_only.insert("businessMemberOnly".to_owned(), json!(true));
        let members_only = read(members_only)?.fields;
        assert_eq!(members_only["visibility"], "verified_business");
        assert!(members_only.get("business_member_only").is_none());
        assert_eq!(listing["deposit_krw"], 1000);
        assert_eq!(
            (&listing["parcels"], &listing["spaces"]),
            (
                &json!([{ "pnu": "9999910100100010000", "water_available": true }]),
                &json!([])
            ),
            "no official area, no id of the old site's"
        );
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
            "assets",
            "asset_type",
            "version",
            // Only a review of ours says it: staff opened the 등기부.
            "real_ownership_verified",
        ] {
            assert!(listing.get(gone).is_none(), "{gone} was carried");
        }
        Ok(())
    }

    #[test]
    fn what_the_contract_has_no_word_for_is_left_empty_and_every_other_refusal_told_at_once(
    ) -> anyhow::Result<()> {
        let (import, contract) = (Import::declared()?, Contract::load()?);
        let read = |last: u8, changed: Value| {
            let mut old = old();
            old.insert(
                "id".to_owned(),
                json!(format!("019e244b-3bcb-72f3-9b1e-d7ee187fed{last:02}")),
            );
            old.insert("photos".to_owned(), json!(["media/images/a.jpg"]));
            for (name, value) in changed.as_object().into_iter().flatten() {
                old.insert(name.clone(), value.clone());
            }
            import.to_contract(old)?.context("published")
        };
        let unit = |options: Value| {
            json!([{"assetType": "UNIT", "isPrimary": true, "orderNumber": 0, "pnu": "9999910100100010000",
                "unitOptions": options}])
        };
        let checked = checked(
            &import,
            &contract,
            vec![
                read(1, json!({}))?,
                read(
                    2,
                    json!({"occupancyStatus": "PARTIAL_OCCUPIED", "assets": unit(json!({"supplyVoltageV": 220,
                        "heatingType": "ELECTRIC", "hasParking": true, "warehousePurposes": ["BONDED_WAREHOUSE"]}))}),
                )?,
                read(
                    3,
                    json!({"assets": unit(json!({"warehousePurposes": ["COLD_STORAGE", "BONDED_WAREHOUSE",
                        "REFRIGERATED_STORAGE"]}))}),
                )?,
                read(4, json!({"monthlyRent": null}))?,
                read(
                    5,
                    json!({"monthlyRent": -1, "occupancyStatus": "SQUATTED", "photos": ["a b.jpg"], "memo": "a person",
                        "assets": unit(json!({"gasType": "LPG", "lamps": 3}))}),
                )?,
            ],
        );
        let id = |last: u8| format!("019e244b-3bcb-72f3-9b1e-d7ee187fed{last:02}");
        assert_eq!(
            checked.told(),
            json!({
                "left_empty": {"heating_type electric": 1, "supply_voltage_v 220": 1,
                    "warehouse_purposes bonded_warehouse": 2},
                "not_carried_without": {"monthly_rent_krw": [id(4)]},
                "refused": {id(5): {"monthly_rent_krw": "-1", "occupancy.kind": "squatted", "memo": "no code",
                    "photos[0]": "no plain object path", "spaces[0].facilities.gas_type": "LPG",
                    "spaces[0].facilities.lamps": "3"}},
            })
        );
        let kept: Vec<&Fields> = checked.olds.iter().map(|old| &old.fields).collect();
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[1]["occupancy"], json!({"kind": "partly_occupied"}));
        assert_eq!(
            kept[1]["spaces"][0]["facilities"],
            json!({"has_parking": true})
        );
        assert_eq!(
            kept[2]["spaces"][0]["facilities"],
            json!({"warehouse_purposes": ["frozen_storage", "refrigerated_storage"]}),
            "the two cold stores by the label their lister picked"
        );
        Ok(())
    }

    /// A code the contract takes is no longer one to leave empty.
    #[test]
    fn no_code_left_empty_is_one_the_contract_has() -> anyhow::Result<()> {
        fn codes(at: &Value, field: &str, found: &mut BTreeSet<String>) {
            for (name, inner) in at.as_object().into_iter().flatten() {
                if name == field {
                    for list in [inner, &inner["items"]] {
                        let codes = list["enum"].as_array().into_iter().flatten();
                        let named = list["oneOf"].as_array().into_iter().flatten();
                        let said = codes.chain(named.map(|code| &code["const"]));
                        found.extend(said.filter_map(Value::as_str).map(str::to_owned));
                    }
                }
                codes(inner, field, found);
            }
        }
        let contract = foundation_listing_api::fields::schema()?;
        for (field, left) in Import::declared()?.left_empty.codes {
            let mut ours = BTreeSet::new();
            let field = if field == "occupancy_status" {
                "kind"
            } else {
                &field
            };
            codes(&contract, field, &mut ours);
            assert!(!ours.is_empty(), "the contract has no codes of {field}");
            assert!(left.is_disjoint(&ours), "{field}: {left:?} {ours:?}");
        }
        Ok(())
    }

    #[test]
    fn a_listing_not_approved_is_not_imported() -> anyhow::Result<()> {
        let mut pending = old();
        pending.insert("reviewStatus".to_owned(), json!("PENDING"));
        assert!(Import::declared()?.to_contract(pending)?.is_none());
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
    fn a_full_answer_adds_nothing_and_its_area_is_asked_in_quarters() -> anyhow::Result<()> {
        let import = Import::declared()?;
        let answer = |markers: usize| {
            let listing = |at: usize| {
                json!({"type": "SALE_PROPERTY",
                    "details": {"pnu": format!("99999{at:014}"), "pnuPropertyCount": 2}})
            };
            let mut all: Vec<Value> = (0..markers).map(listing).collect();
            all.push(json!({"type": "ONBID", "details": {}}));
            json!({"markers": all, "metadata": {"hiddenBusinessMemberOnlyCount": 1}})
        };
        let mut marked = Marked::default();
        assert!(!add_markers(&import, &answer(100), &mut marked)?);
        assert_eq!(marked, Marked::default());
        assert!(add_markers(&import, &answer(99), &mut marked)?);
        assert_eq!((marked.parcels.len(), marked.business_only), (99, 1));

        let whole = import.markers_within;
        let quarters = whole.quarters();
        assert_eq!(
            quarters[0].asked("{south},{west},{north},{east}"),
            "33,124,36,128"
        );
        assert_eq!(
            quarters[3].asked("{south},{west},{north},{east}"),
            "36,128,39,132"
        );
        assert!(!whole.asked(&import.markers_path).contains('{'));

        assert_eq!(
            tally(&marked, 198)?,
            json!({"said": 199, "read": 198, "not_read": {"business_only": 1}})
        );
        assert!(tally(&marked, 197).is_err());
        Ok(())
    }

    #[test]
    fn a_row_of_the_copy_reads_as_the_answer_and_a_difference_is_said_by_name() -> anyhow::Result<()>
    {
        let import = Import::declared()?;
        let row = as_answered(
            json!({"sale_price": 1, "description_json": {"text_align": "left"},
                "assets": [{"land_options": {"waterAvailable": true}}]}),
            &import.verbatim,
        );
        assert_eq!(
            row,
            json!({"salePrice": 1, "descriptionJson": {"text_align": "left"},
                "assets": [{"landOptions": {"waterAvailable": true}}]})
        );
        let mut found = BTreeSet::new();
        paths(
            "",
            &json!({"spaces": [{"facilities": {"door_height_m": 4.0, "kind": "a"}}], "tags": ["x"]}),
            &json!({"spaces": [{"facilities": {"door_height_m": 4, "kind": "b"}}], "tags": []}),
            &mut found,
        );
        assert_eq!(
            found,
            BTreeSet::from(["spaces.facilities.kind".to_owned(), "tags".to_owned()])
        );
        Ok(())
    }

    #[test]
    fn the_copys_listings_for_business_members_are_taken_once_the_public_ones_read_alike(
    ) -> anyhow::Result<()> {
        let (import, contract) = (Import::declared()?, Contract::load()?);
        let row = |last: u8, business: bool, deposit: i64| {
            let mut row = old();
            let id = format!("019e244b-3bcb-72f3-9b1e-d7ee187fed{last:02}");
            row.insert("id".to_owned(), json!(id));
            row.insert("businessMemberOnly".to_owned(), json!(business));
            row.insert("deposit".to_owned(), json!(deposit));
            row
        };
        let marked = |business_only| Marked {
            parcels: BTreeMap::from([("9999910100100010000".to_owned(), 1)]),
            business_only,
        };
        let read = |copied, business_only, deposit| {
            let answered = import.to_contract(row(1, false, deposit))?;
            let answered = [answered.context("published")?];
            anyhow::Ok(beside(
                &import,
                &contract,
                copied,
                &marked(business_only),
                &answered,
            ))
        };
        let both = || vec![row(1, false, 1000), row(2, true, 1000)];
        let (hidden, told) = read(both(), 1, 1000)?;
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].fields["visibility"], "verified_business");
        assert_eq!(
            (&told["agree"], &told["read_alike"], &told["copied"]),
            (
                &json!(true),
                &json!(1),
                &json!({"public": 1, "business_only": 1})
            )
        );
        // The API counts one more than the copy holds; a public one says otherwise; the contract refuses one.
        assert_eq!(read(both(), 2, 1000)?.1["agree"], false);
        let told = read(both(), 1, 2000)?.1;
        assert_eq!(
            (&told["agree"], &told["differing_fields"]),
            (&json!(false), &json!({"deposit_krw": 1}))
        );
        let (hidden, told) = read(vec![row(1, false, 1000), row(2, true, -1)], 1, 1000)?;
        assert!(hidden.is_empty());
        assert_eq!(
            (&told["agree"], &told["contract"]["refused"]),
            (
                &json!(false),
                &json!({"019e244b-3bcb-72f3-9b1e-d7ee187fed02": {"deposit_krw": "-1"}})
            )
        );
        // One that names no day is told by that, and the others are read.
        let mut undated = row(2, true, 1000);
        undated.insert("createdAt".to_owned(), json!("a day"));
        let (hidden, told) = read(vec![row(1, false, 1000), undated], 1, 1000)?;
        assert!(hidden.is_empty());
        assert_eq!(
            (&told["agree"], &told["read_alike"], &told["unread"]),
            (
                &json!(false),
                &json!(1),
                &json!({"an old listing's day is no time": 1})
            )
        );
        Ok(())
    }

    #[test]
    fn the_copys_options_read_as_the_api_answers_them_and_an_unknown_one_is_refused_by_name(
    ) -> anyhow::Result<()> {
        let (import, contract) = (Import::declared()?, Contract::load()?);
        let row = |last: u8, business: bool, assets: Value| {
            let mut row = old();
            let id = format!("019e244b-3bcb-72f3-9b1e-d7ee187fed{last:02}");
            row.insert("id".to_owned(), json!(id));
            row.insert("businessMemberOnly".to_owned(), json!(business));
            row.insert("assets".to_owned(), assets);
            row
        };
        let answered = json!([
            {"assetType": "BUILDING", "pnu": "9999910100100010000", "buildingOptions": {
                "contractPowerKw": 30, "floorLoadKgSqm": 2, "hasVehicleAccess": true, "directions": ["SOUTH", "EAST"],
                "vehicleAccessTypes": ["FIVE_TON"], "sewageTreatmentMethods": ["SEPTIC_TANK"],
                "warehousePurposes": ["GENERAL_STORAGE"], "insulationVentilationCooling": [], "hoistCranes": []}},
            {"assetType": "UNIT", "pnu": "9999910100100010000", "unitOptions": {
                "directions": ["NORTH"], "driveInVehicleType": "TON_5", "hoistCranes": [], "industryCodes": []}},
            {"assetType": "LAND", "pnu": "9999910100100010000", "landOptions": {"gasAvailable": false}}
        ]);
        let kept = json!([
            {"asset_type": "BUILDING", "pnu": "9999910100100010000", "building_options": {
                "BUILDING_CONTRACT_POWER_KW": 30, "BUILDING_FLOOR_LOAD_KG_SQM": 2, "BUILDING_HAS_VEHICLE_ACCESS": true,
                "BUILDING_DIRECTION": ["SOUTH", "EAST"], "VEHICLE_ACCESS": ["FIVE_TON"],
                "SEWAGE_TREATMENT_METHOD": ["SEPTIC_TANK"], "WAREHOUSE_PURPOSE": ["GENERAL_STORAGE"]}},
            {"asset_type": "UNIT", "pnu": "9999910100100010000", "unit_options": {
                "UNIT_DIRECTION": ["NORTH"], "UNIT_DRIVE_IN_VEHICLE_TYPE": "TON_5"}},
            {"asset_type": "LAND", "pnu": "9999910100100010000", "land_options": {"LAND_GAS_AVAILABLE": false}}
        ]);
        let answered = import.to_contract(row(1, false, answered))?;
        let answered = [answered.context("published")?];
        let marked = Marked {
            parcels: BTreeMap::from([("9999910100100010000".to_owned(), 1)]),
            business_only: 1,
        };
        let read = |business: &Value| {
            let both = vec![row(1, false, kept.clone()), row(2, true, business.clone())];
            beside(&import, &contract, both, &marked, &answered)
        };
        let (hidden, told) = read(&kept);
        assert_eq!(
            (&told["agree"], &told["differing_fields"]),
            (&json!(true), &json!({}))
        );
        assert_eq!(
            (&hidden[0].fields["parcels"], &hidden[0].fields["spaces"]),
            (
                &json!([{"pnu": "9999910100100010000", "gas_available": false}]),
                &json!([
                    {"pnu": "9999910100100010000", "facilities": {
                        "contract_power_kw": 30, "floor_load_kg_m2": 2, "has_vehicle_access": true,
                        "directions": ["south", "east"], "vehicle_access_types": ["five_ton"],
                        "sewage_treatment_methods": ["septic_tank"], "warehouse_purposes": ["general_storage"]}},
                    {"pnu": "9999910100100010000", "facilities": {
                        "directions": ["north"], "drive_in_vehicle_type": "ton_5"}}
                ])
            )
        );

        let mut unknown = kept.clone();
        unknown[0]["building_options"]["BUILDING_HAS_ROOF"] = json!(true);
        let (hidden, told) = read(&unknown);
        assert!(hidden.is_empty());
        assert_eq!(
            told["contract"]["refused"],
            json!({"019e244b-3bcb-72f3-9b1e-d7ee187fed02": {"spaces[0].facilities.has_roof": "true"}})
        );
        Ok(())
    }

    /// The old site holds photos named .jpg whose bytes are a BMP.
    #[tokio::test]
    async fn a_photo_no_screen_reads_is_kept_as_a_png() -> anyhow::Result<()> {
        let form = Import::declared()?.photos.key_form()?;
        let mut bmp = b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0".to_vec();
        for word in [40_u32, 1, 1, 1 | (24 << 16), 0, 4, 0, 0, 0, 0, 0x0033_2211] {
            bmp.extend_from_slice(&word.to_le_bytes());
        }
        let key = store_photo(&bmp, &form, None, 1_000).await?;
        assert!(
            key.is_some_and(|key| key.starts_with("media/listing-photo/sha256/")
                && std::path::Path::new(&key)
                    .extension()
                    .is_some_and(|is| is == "png"))
        );
        assert_eq!(store_photo(&bmp, &form, None, 10).await?, None);
        assert_eq!(
            store_photo(b"<html>gone</html>", &form, None, 1_000).await?,
            None
        );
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
    fn an_old_sale_of_buildings_says_the_land_goes_when_its_land_was_a_line_of_its_own() {
        let line = |kind: &str, pnu: &str| json!({ "asset_type": kind, "pnu": pnu, "building_register_key": "7" });
        for (deal, assets, scope, parcels, spaces) in [
            (
                "sale",
                json!([line("building", "1"), line("land", "1")]),
                Some("all"),
                1,
                1,
            ),
            (
                "sale",
                json!([line("building", "1"), line("land", "2")]),
                None,
                2,
                1,
            ),
            (
                "lease",
                json!([line("building", "1"), line("land", "1")]),
                None,
                1,
                1,
            ),
            (
                "sale",
                json!([line("unit", "1"), line("unit", "1")]),
                Some("part"),
                1,
                2,
            ),
            ("sale", json!([line("land", "1")]), None, 1, 0),
        ] {
            let mut listing = Fields::from_iter([
                ("deal_type".to_owned(), json!(deal)),
                ("assets".to_owned(), assets.clone()),
            ]);
            says_what_it_offers(&mut listing);
            assert_eq!(
                listing.get("scope").and_then(Value::as_str),
                scope,
                "{assets}"
            );
            let said = |name: &str| lines(&listing, name).count();
            assert_eq!((said("parcels"), said("spaces")), (parcels, spaces));
        }
    }

    /// Two units typed by hand under their building's number read as one unit said twice, and the listing was refused.
    #[tokio::test]
    async fn a_unit_is_named_by_the_register_or_told_as_its_lister_wrote_it() -> anyhow::Result<()>
    {
        use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};
        let pnu = "9999910100100010000";
        let register = MockServer::start().await;
        let unit = building_unit_id_for_register_pk("702");
        Mock::given(path(format!("/v1/buildings/by-pnu/{pnu}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "buildings": [{ "register_pk": "7", "units": [{ "id": unit }] }]
            })))
            .mount(&register)
            .await;
        let line = |key: &str, ho: &str, floor: Value| {
            let mut line = json!({ "assetType": "UNIT", "pnu": pnu, "buildingRegisterKey": key,
                "hoName": ho, "exclusiveAreaSqm": 26.4 });
            for (name, said) in floor.as_object().into_iter().flatten() {
                line[name] = said.clone();
            }
            line
        };
        let typed = |kind: &str, number: i64| json!({ "floorType": kind, "floorNumber": number });
        let mut old = old();
        let assets = json!([
            line("702", "702", json!({ "floorNumber": 7 })),
            line("7", "801호", typed("GROUND", 8)),
            line("7", "801", typed("UNDERGROUND", -1)),
            line("m-7", "901호 B", typed("GROUND", 9)),
        ]);
        old.insert("assets".to_owned(), assets);
        let contract = Contract::load()?;
        let mut old = Import::declared()?.to_contract(old)?.context("published")?;
        assert_eq!(contract.violations(&old.fields), []);
        let places = place::Places::new(&register.uri(), Some(&register.uri()))?;
        assert_eq!(
            name_units(&places, &mut old.fields).await?,
            ["registered", "as_written", "as_written", "as_written"]
        );
        assert_eq!(contract.violations(&old.fields), []);
        let told = |ho: &str, kind: &str, number: u64| {
            json!({ "pnu": pnu, "name": ho, "area_m2": 26.4,
                "floors": [{ "floor_kind": kind, "floor_number": number }] })
        };
        assert_eq!(
            old.fields["spaces"],
            json!([
                { "pnu": pnu, "unit_id": unit },
                told("801호", "above_ground", 8),
                told("801", "basement", 1),
                told("901호 B", "above_ground", 9),
            ])
        );
        assert_eq!(old.fields["scope"], "part");
        assert_eq!(
            old.left_empty.into_iter().collect::<Vec<_>>(),
            ["building_register_key of the old site's own"]
        );
        Ok(())
    }

    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_listing_is_written_and_rehearsed_by_the_imports_own_login(
    ) -> foundation_disposable_database::TestResult {
        use foundation_disposable_database::{login, run_in_production_database};
        run_in_production_database("listing_import", |admin| async move {
            let pool = login(&admin, "foundation_listing_import").await?;
            let contract = Contract::load()?;
            let mut old = Import::declared()?
                .to_contract(old())?
                .context("published")?;
            // Every row of every table a write could reach, so whatever a rehearsal leaves shows.
            let rows = async || {
                sqlx::query_scalar::<_, String>(
                    "SELECT c.oid::regclass || ' ' || query_to_xml(
                         format('SELECT * FROM %s t ORDER BY t::text', c.oid::regclass), true, true, '')::text
                     FROM pg_class c WHERE c.relkind = 'r'
                         AND c.relnamespace::regnamespace::text IN ('listing', 'member', 'audit') ORDER BY 1",
                )
                .fetch_all(&admin)
                .await
            };
            let empty = rows().await?;
            assert_eq!(
                carry(&pool, &contract, &old, true, true).await?,
                (Carried::Written, Vec::new())
            );
            assert_eq!(rows().await?, empty);
            for done in [Carried::Written, Carried::Unchanged] {
                assert!(!written_here(&pool, old.listing_id).await?);
                assert_eq!(
                    carry(&pool, &contract, &old, false, true).await?,
                    (done, Vec::new())
                );
            }
            let kept = rows().await?;
            assert_ne!(kept, empty);
            for (try_same, done) in [(true, Carried::Tried), (false, Carried::Unchanged)] {
                assert_eq!(
                    carry(&pool, &contract, &old, true, try_same).await?,
                    (done, Vec::new())
                );
                assert_eq!(rows().await?, kept);
            }
            old.updated_at += chrono::Duration::days(1);
            assert_eq!(
                carry(&pool, &contract, &old, false, true).await?.0,
                Carried::Written
            );
            let served = load(&mut *pool.acquire().await?, old.listing_id)
                .await?
                .context("written")?;
            assert_eq!(served.version, 2);
            let write = Write {
                action: "import",
                actor: None,
                member: None,
                written_as: "system",
                reason: None,
                beside: None,
            };
            // What a reviewer wrote, and what one of our programs ended, the import leaves as it is.
            for (written_as, publication) in [
                ("staff", Publication::Published),
                ("system", Publication::Closed(ClosedReason::Withdrawn)),
            ] {
                let mut tx = pool.begin().await?;
                let before = load_to_write(&mut tx, old.listing_id)
                    .await?
                    .context("written")?;
                let next = before.next((publication, Revision::None), before.body.clone());
                let write = Write {
                    written_as,
                    ..write
                };
                commit_in(&mut tx, &contract, Some(&before), &next, None, &write).await?;
                assert!(written_here(&mut *tx, old.listing_id).await?);
            }
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_listing_on_ended_land_is_told_by_what_became_of_it() -> anyhow::Result<()> {
        use wiremock::{
            matchers::{path, query_param},
            Mock, MockServer, ResponseTemplate,
        };
        let registry = MockServer::start().await;
        for (pnu, place, status) in [
            ("9999910100100010000", "here", "current"),
            ("9999910100100020000", "ended", "historic"),
        ] {
            Mock::given(path("/v1/places:lookup"))
                .and(query_param("pnu", pnu))
                .respond_with(
                    ResponseTemplate::new(303)
                        .insert_header("location", format!("/v1/places/{place}")),
                )
                .mount(&registry)
                .await;
            Mock::given(path(format!("/v1/places/{place}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": status })))
                .mount(&registry)
                .await;
        }
        let places = foundation_listing_api::place::Places::new(&registry.uri(), None)?;
        for (pnus, said) in [
            (vec!["9999910100100010000"], vec!["current"]),
            (
                vec!["9999910100100010000", "9999910100100020000"],
                vec!["historic"],
            ),
            // No place ever had it: the registry answers 404.
            (vec!["9999910100100030000"], vec!["no_place_id"]),
        ] {
            let parcels: Vec<Value> = pnus.iter().map(|pnu| json!({ "pnu": pnu })).collect();
            let fields = Fields::from_iter([("parcels".to_owned(), json!(parcels))]);
            let found: Vec<String> = super::land(&places, &fields).await.into_iter().collect();
            assert_eq!(found, said);
        }
        Ok(())
    }

    #[test]
    fn served_and_written_differ_by_field() {
        let said = |tag: &str| Fields::from_iter([("tags".to_owned(), json!([tag]))]);
        assert_eq!(differences(&said("a"), &said("b")), ["tags"]);
        assert_eq!(differences(&said("a"), &said("a")), Vec::<String>::new());
    }
}
