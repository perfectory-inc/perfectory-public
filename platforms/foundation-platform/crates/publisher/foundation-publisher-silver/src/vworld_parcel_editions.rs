//! Root ADR-0148, ADR-0490 §5; W101c 2026-12-02.
//!
//! The cadastral editions of the parcel source contract, as the collector on AWS proposes and
//! accepts them.
//!
//! `vworld-parcel-source-objects.json` lists each provider edition (`YYYYMM`) with its Bronze
//! objects. A person used to add a new edition's entry by pull request; the collector proposed it
//! and stopped. Now the contract states the rule (`new_edition_bounds` and the shape [`validate`]
//! checks) and an edition that passes it is accepted with no hand step: the collector writes the
//! entry as one create-only object under `accepted_editions.prefix`, and every reader lays those
//! entries after the contract's `editions` ([`with_accepted`]), as the readers lay the host's
//! promotions after `promotions`. The contract keeps the rule, the history and the served
//! edition; serving an accepted edition is still a promotion.
//!
//! An accepted entry adds an edition the contract does not hold, or replaces an earlier accepted
//! entry of such an edition (the provider re-uploaded it); it never replaces an edition the
//! contract holds. This is the Python `vworld_parcel_editions` rule set
//! (`provider_edition`, `held_reuploads`, `select_inventory`, `check_not_partial`, `propose`,
//! and the edition checks of `validate`), which the host's copy of the collector still runs.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest as _, Sha256};

/// The source contract, embedded.
pub const CONTRACT_JSON: &str =
    include_str!("../../../../datasets/silver/parcel-boundary/vworld-parcel-source-objects.json");
/// The contract version this module reads.
pub const SCHEMA_VERSION: u64 = 2;
/// The endpoint catalog's parcel dataset.
pub const PROVIDER_ENDPOINT: &str = "vworld-dataset-parcel";
/// The schema of an accepted-edition object.
pub const ACCEPTED_SCHEMA: &str = "foundation-platform.vworld_parcel_accepted_edition.v1";
const GRANULARITIES: [&str; 2] = ["sido", "sigungu"];

fn edition_pattern() -> anyhow::Result<Regex> {
    Ok(Regex::new(r"^(\d{4})(0[1-9]|1[0-2])$")?)
}

fn base_month_pattern() -> anyhow::Result<Regex> {
    Ok(Regex::new(r"^(\d{4})-(0[1-9]|1[0-2])$")?)
}

fn member_pattern() -> anyhow::Result<Regex> {
    Ok(Regex::new(r"^LSMD_CONT_LDREG_(\d{2}|\d{5})_(\d{6})\.shp$")?)
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

fn editions(contract: &Value) -> anyhow::Result<&Map<String, Value>> {
    contract
        .get("editions")
        .and_then(Value::as_object)
        .filter(|editions| !editions.is_empty())
        .context("the source contract names no editions")
}

/// The editions the contract holds, oldest first.
///
/// # Errors
/// The contract names no editions.
pub fn names(contract: &Value) -> anyhow::Result<Vec<String>> {
    let mut names = editions(contract)?.keys().cloned().collect::<Vec<_>>();
    names.sort();
    Ok(names)
}

/// The contract entry of edition `name`.
fn edition<'a>(contract: &'a Value, name: &str) -> anyhow::Result<&'a Value> {
    editions(contract)?
        .get(name)
        .with_context(|| format!("the source contract holds no edition {name:?}"))
}

/// The `source_snapshot_id` of edition `name`.
///
/// The contract's `snapshot_id_prefix` and the name, as `vworld_parcel_editions.snapshot_id` spells it.
///
/// # Errors
/// The contract holds no such edition or names no prefix.
pub fn snapshot_id(contract: &Value, name: &str) -> anyhow::Result<String> {
    edition(contract, name)?;
    let prefix = contract
        .get("snapshot_id_prefix")
        .and_then(Value::as_str)
        .filter(|prefix| !prefix.is_empty())
        .context("the source contract names no snapshot_id_prefix")?;
    Ok(format!("{prefix}{name}"))
}

/// The 시도 the served parcel set carries: its 시도 objects (`vworld_parcel_editions.cadastral_sido`).
///
/// # Errors
/// The contract holds no served edition or it lists no objects.
pub fn cadastral_sido(contract: &Value) -> anyhow::Result<Vec<String>> {
    let served = text(contract, "served_edition");
    let mut sido = edition(contract, served)?["objects"]
        .as_array()
        .with_context(|| format!("the served edition {served:?} lists no objects"))?
        .iter()
        .filter(|object| text(object, "granularity") == "sido")
        .map(|object| {
            text(object, "region_code")
                .chars()
                .take(2)
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    sido.sort();
    sido.dedup();
    Ok(sido)
}

/// (The latest edition wholly extracted before `effective`, the earliest wholly extracted after it).
///
/// `effective` is a change's day (`YYYYMMDD` or `YYYY-MM-DD`; a code abolished that day stops on it).
/// An edition extracted on the day itself, or across it, could hold either side and is neither.
/// `None` where the contract holds no such edition yet (`vworld_parcel_editions.bracketing`).
///
/// # Errors
/// The day or an edition's `extracted_on` is not a date.
pub fn bracketing(
    contract: &Value,
    effective: &str,
) -> anyhow::Result<(Option<String>, Option<String>)> {
    let day = if effective.contains('-') {
        effective.to_owned()
    } else {
        let digits = effective.get(..8).unwrap_or(effective);
        format!(
            "{}-{}-{}",
            digits.get(..4).unwrap_or_default(),
            digits.get(4..6).unwrap_or_default(),
            digits.get(6..).unwrap_or_default()
        )
    };
    let parse = |value: &str, what: &str| {
        NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .with_context(|| format!("{what} is not a YYYY-MM-DD date: {value:?}"))
    };
    let day = parse(&day, "change date")?;
    let (mut before, mut after) = (None, None);
    for name in names(contract)? {
        let extracted = &edition(contract, &name)?["extracted_on"];
        if parse(text(extracted, "latest"), &name)? < day {
            before = Some(name);
        } else if after.is_none() && parse(text(extracted, "earliest"), &name)? > day {
            after = Some(name);
        }
    }
    Ok((before, after))
}

/// The instant edition `name` is valid from.
///
/// The first of its month, UTC (`vworld_parcel_editions.valid_from_utc`).
///
/// # Errors
/// The name is not `YYYYMM`.
pub fn valid_from_utc(name: &str) -> anyhow::Result<chrono::DateTime<chrono::Utc>> {
    ensure!(
        edition_pattern()?.is_match(name),
        "edition {name:?} is not YYYYMM"
    );
    let day = NaiveDate::parse_from_str(&format!("{}-01", base_month(name)), "%Y-%m-%d")
        .with_context(|| format!("edition {name:?} names no month"))?;
    Ok(day.and_hms_opt(0, 0, 0).context("midnight")?.and_utc())
}

/// The objects of edition `name` at the contract's `load_granularity`.
///
/// The other covering would double every parcel (`vworld_parcel_editions.load_objects`).
///
/// # Errors
/// The contract holds no such edition or names no load granularity.
pub fn load_objects<'a>(contract: &'a Value, name: &str) -> anyhow::Result<Vec<&'a Value>> {
    let want = text(contract, "load_granularity");
    ensure!(
        GRANULARITIES.contains(&want),
        "load_granularity must be one of {GRANULARITIES:?}, not {want:?}"
    );
    Ok(edition(contract, name)?
        .get("objects")
        .and_then(Value::as_array)
        .with_context(|| format!("edition {name} lists no objects"))?
        .iter()
        .filter(|object| text(object, "granularity") == want)
        .collect())
}

/// `YYYY-MM` of edition `name`.
fn base_month(name: &str) -> String {
    format!(
        "{}-{}",
        name.get(..4).unwrap_or_default(),
        name.get(4..).unwrap_or_default()
    )
}

/// The prefix the collector writes accepted editions under (`accepted_editions.prefix`).
///
/// # Errors
/// The contract names none, or one that does not end in `/`.
pub fn accepted_prefix(contract: &Value) -> anyhow::Result<String> {
    let prefix = contract
        .pointer("/accepted_editions/prefix")
        .and_then(Value::as_str)
        .context("the source contract names no accepted_editions.prefix")?;
    ensure!(
        prefix.ends_with('/') && !prefix.starts_with('/'),
        "accepted_editions.prefix {prefix:?} must be a relative prefix ending in /"
    );
    Ok(prefix.to_owned())
}

/// The contract and its shape-level checks: what Python's `validate` asks of every edition (the
/// promotions ledger is the readers' own check).
///
/// # Errors
/// The contract could let one edition be mistaken for another: an edition named other than
/// `YYYYMM` or with another base month, extraction dates out of order, a shared or missing handoff
/// prefix, an object named twice, an object whose dataset is not of its edition, counts that
/// disagree with the objects, or a province whose districts are missing.
#[allow(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "the provider's names, compared as vworld_parcel_editions.py compares them"
)]
pub fn validate(contract: &Value) -> anyhow::Result<()> {
    ensure!(
        contract.get("schema_version").and_then(Value::as_u64) == Some(SCHEMA_VERSION),
        "source object contract schema_version {:?} is not {SCHEMA_VERSION}",
        contract.get("schema_version")
    );
    let editions = editions(contract)?;
    ensure!(
        GRANULARITIES.contains(&text(contract, "load_granularity")),
        "load_granularity must be one of {GRANULARITIES:?}"
    );
    let served = text(contract, "served_edition");
    ensure!(
        editions.contains_key(served),
        "served_edition {served:?} is not one of the editions {:?}",
        editions.keys().collect::<Vec<_>>()
    );
    ensure!(
        !text(contract, "snapshot_id_prefix").is_empty()
            && !text(contract, "handoff_suffix").is_empty(),
        "the source contract must name snapshot_id_prefix and handoff_suffix"
    );
    let pattern = edition_pattern()?;
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut prefixes: BTreeMap<&str, &str> = BTreeMap::new();
    for (name, edition) in editions {
        ensure!(pattern.is_match(name), "edition {name:?} is not YYYYMM");
        ensure!(
            text(edition, "provider_base_month") == base_month(name),
            "edition {name} names provider_base_month {:?}",
            edition.get("provider_base_month")
        );
        let day = |which: &str| -> anyhow::Result<NaiveDate> {
            let value = edition
                .pointer(&format!("/extracted_on/{which}"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            NaiveDate::parse_from_str(value, "%Y-%m-%d").with_context(|| {
                format!("{name} extracted_on.{which} is not a YYYY-MM-DD date: {value:?}")
            })
        };
        ensure!(
            day("earliest")? <= day("latest")?,
            "edition {name} was extracted from a day after its latest"
        );
        let prefix = text(edition, "handoff_prefix");
        ensure!(!prefix.is_empty(), "edition {name} names no handoff_prefix");
        if let Some(other) = prefixes.insert(prefix, name) {
            bail!("editions {other} and {name} share the handoff prefix {prefix}; one would read the other's handoffs");
        }
        let objects = edition
            .get("objects")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut covered: BTreeMap<&str, BTreeSet<String>> = GRANULARITIES
            .iter()
            .map(|granularity| (*granularity, BTreeSet::new()))
            .collect();
        for object in objects {
            let key = text(object, "object_key");
            let base = key.rsplit('/').next().unwrap_or(key);
            for name_of in [key.to_owned(), format!("leaf:{base}")] {
                if let Some(other) = seen.insert(name_of, name.clone()) {
                    bail!("{key} is named by editions {other} and {name}");
                }
            }
            ensure!(base.ends_with(".zip"), "{key} is not a .zip");
            let granularity = text(object, "granularity");
            let region = text(object, "region_code");
            let Some(covers) = covered.get_mut(granularity) else {
                bail!("{key} has granularity {granularity:?}");
            };
            ensure!(
                text(object, "dataset_name") == format!("LSMD_CONT_LDREG_{region}_{name}"),
                "{key} holds {}, not edition {name} of {region}",
                text(object, "dataset_name")
            );
            covers.insert(region.chars().take(2).collect());
        }
        for granularity in GRANULARITIES {
            let held = objects
                .iter()
                .filter(|object| text(object, "granularity") == granularity)
                .count();
            let counted = edition
                .pointer(&format!("/granularity_counts/{granularity}"))
                .and_then(Value::as_u64);
            ensure!(
                counted == Some(u64::try_from(held)?),
                "edition {name} counts {counted:?} {granularity} objects and lists {held}"
            );
        }
        // Every province a province object covers needs its district objects; the reverse need not
        // hold (the largest province files come only through the provider's download agent).
        ensure!(
            !covered["sigungu"].is_empty() && covered["sido"].is_subset(&covered["sigungu"]),
            "edition {name}: its sido objects cover {:?} and its sigungu objects {:?}; every province needs its districts",
            covered["sido"],
            covered["sigungu"]
        );
    }
    Ok(())
}

/// The contract with the accepted editions laid after its `editions`, checked.
///
/// `accepted` holds the accepted-edition objects, each `{"schema_version", "edition",
/// "accepted_at_utc", "entry"}`. An edition the contract holds stays the contract's; of several
/// accepted entries of one edition the latest accepted wins (a re-upload accepted again).
///
/// # Errors
/// An accepted object is not of this schema, or the contract with them fails [`validate`].
pub fn with_accepted(contract: &Value, accepted: &[Value]) -> anyhow::Result<Value> {
    let held: BTreeSet<String> = editions(contract)?.keys().cloned().collect();
    let mut latest: BTreeMap<String, (&str, &Value)> = BTreeMap::new();
    for object in accepted {
        ensure!(
            text(object, "schema_version") == ACCEPTED_SCHEMA,
            "an accepted edition object is not {ACCEPTED_SCHEMA}"
        );
        let name = text(object, "edition");
        let at = text(object, "accepted_at_utc");
        let entry = object
            .get("entry")
            .filter(|entry| entry.is_object())
            .with_context(|| format!("the accepted edition {name} holds no entry"))?;
        if held.contains(name) {
            continue;
        }
        if latest.get(name).is_none_or(|(before, _)| at > *before) {
            latest.insert(name.to_owned(), (at, entry));
        }
    }
    let mut merged = contract.clone();
    if let Some(editions) = merged.get_mut("editions").and_then(Value::as_object_mut) {
        for (name, (_, entry)) in latest {
            editions.insert(name, entry.clone());
        }
    }
    validate(&merged)?;
    Ok(merged)
}

/// The accepted-edition object for `entry`, and its key under `prefix`: the edition, then the
/// sha256 of its objects (keys and sizes), so a re-upload is a new object and the same upload the
/// same key.
///
/// # Errors
/// The entry has no objects.
pub fn accepted_object(
    prefix: &str,
    name: &str,
    entry: &Value,
    accepted_at_utc: &str,
) -> anyhow::Result<(String, Value)> {
    let objects = entry
        .get("objects")
        .and_then(Value::as_array)
        .filter(|objects| !objects.is_empty())
        .context("an accepted edition holds objects")?;
    let mut digest = Sha256::new();
    for object in objects {
        digest.update(text(object, "object_key").as_bytes());
        digest.update(b"\0");
        digest.update(
            object
                .get("bytes")
                .and_then(Value::as_u64)
                .unwrap_or_default()
                .to_string(),
        );
        digest.update(b"\n");
    }
    let key = format!("{prefix}{name}/{:x}.json", digest.finalize());
    Ok((
        key,
        json!({
            "schema_version": ACCEPTED_SCHEMA,
            "edition": name,
            "accepted_at_utc": accepted_at_utc,
            "rule": "vworld-parcel-source-objects.json new_edition_bounds and the edition checks (vworld_parcel_editions::validate)",
            "entry": entry,
        }),
    ))
}

fn parcel_files(inventory: &Value) -> anyhow::Result<&[Value]> {
    let jobs = inventory
        .get("jobs")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|job| text(job, "endpoint_slug") == PROVIDER_ENDPOINT)
        .collect::<Vec<_>>();
    ensure!(
        jobs.len() == 1,
        "the inventory holds {} {PROVIDER_ENDPOINT} jobs, expected one",
        jobs.len()
    );
    let files = jobs[0]
        .get("files")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    ensure!(
        !files.is_empty(),
        "the provider lists no parcel files: an empty page is not 'no new edition'"
    );
    Ok(files)
}

/// The newest edition the provider lists, and whether the contract holds it.
///
/// The provider keeps files of an abolished 시군구 at their last edition beside the current ones,
/// so its edition is the newest base month it lists. An edition older than one the contract holds
/// is refused: the provider went back, or the page is not what it was.
///
/// # Errors
/// The inventory lists no parcel file, none with a base month, or an edition older than the
/// contract's newest.
pub fn provider_edition(contract: &Value, inventory: &Value) -> anyhow::Result<(String, bool)> {
    let pattern = base_month_pattern()?;
    let months: BTreeSet<String> = parcel_files(inventory)?
        .iter()
        .filter_map(|file| {
            pattern
                .captures(text(file, "base_ym").trim())
                .map(|found| format!("{}{}", &found[1], &found[2]))
        })
        .collect();
    let newest = months
        .last()
        .cloned()
        .context("no parcel file lists a base month (YYYY-MM)")?;
    let held = names(contract)?;
    if let Some(last) = held.last() {
        ensure!(
            newest >= *last,
            "the provider's newest edition {newest} is older than the contract's {last}"
        );
    }
    let holds = held.contains(&newest);
    Ok((newest, holds))
}

/// Files of a held edition the provider updated after the edition was extracted, as
/// `<file name> <갱신일>`.
///
/// # Errors
/// The contract does not hold `name`, or the inventory lists no parcel file.
pub fn held_reuploads(
    contract: &Value,
    inventory: &Value,
    name: &str,
) -> anyhow::Result<Vec<String>> {
    let month = base_month(name);
    let latest = editions(contract)?
        .get(name)
        .and_then(|edition| edition.pointer("/extracted_on/latest"))
        .and_then(Value::as_str)
        .with_context(|| format!("the source contract holds no edition {name}"))?;
    let mut found = parcel_files(inventory)?
        .iter()
        .filter(|file| text(file, "base_ym").trim() == month)
        .filter_map(|file| {
            let updated = text(file, "updated_at").get(..10).unwrap_or_default();
            (updated > latest).then(|| format!("{} {updated}", text(file, "provider_file_name")))
        })
        .collect::<Vec<_>>();
    found.sort();
    Ok(found)
}

/// The inventory cut to the directly downloadable files of edition `name`, and their count.
///
/// The files the provider serves only through its download agent (`selection_archive`) are left
/// out; every other file of the edition must then be collected, or nothing is proposed.
///
/// # Errors
/// The inventory lists no file of the edition.
pub fn select_inventory(inventory: &Value, name: &str) -> anyhow::Result<(Value, usize)> {
    let month = base_month(name);
    let mut cut = inventory.clone();
    let mut count = 0;
    if let Some(jobs) = cut.get_mut("jobs").and_then(Value::as_array_mut) {
        for job in jobs.iter_mut() {
            let ours = text(job, "endpoint_slug") == PROVIDER_ENDPOINT;
            let kept = job
                .get("files")
                .and_then(Value::as_array)
                .map(|files| {
                    files
                        .iter()
                        .filter(|file| {
                            ours && text(file, "base_ym").trim() == month
                                && text(file, "download_kind") == "single_resource_file"
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if ours {
                count = kept.len();
                job["discovered_file_count"] = json!(kept.len());
            }
            job["files"] = Value::Array(kept);
        }
        jobs.retain(|job| {
            job["files"]
                .as_array()
                .is_some_and(|files| !files.is_empty())
        });
    }
    ensure!(count > 0, "the inventory lists no file of edition {name}");
    Ok((cut, count))
}

/// Refuses a proposal that covers less of the country than the edition before it.
///
/// Against `new_edition_bounds`: the 시도 its 시군구 objects cover may change only by a merger (a
/// 시도 leaves only while another appears, at most `max_sido_set_difference` codes in all), and its
/// 시군구 count by at most `max_sigungu_count_change_share`.
///
/// # Errors
/// The proposal is a partial collection, or the contract names no bounds.
pub fn check_not_partial(contract: &Value, name: &str, objects: &[Value]) -> anyhow::Result<()> {
    let held = names(contract)?;
    let Some(previous) = held.iter().rev().find(|held| held.as_str() < name) else {
        return Ok(());
    };
    let bounds = contract
        .get("new_edition_bounds")
        .filter(|bounds| bounds.is_object())
        .context("the source contract names no new_edition_bounds; a proposal cannot be checked against its predecessor")?;
    let max_difference = bounds
        .get("max_sido_set_difference")
        .and_then(Value::as_u64)
        .context("new_edition_bounds.max_sido_set_difference")?;
    let max_share = bounds
        .get("max_sigungu_count_change_share")
        .and_then(Value::as_f64)
        .context("new_edition_bounds.max_sigungu_count_change_share")?;
    let districts = |objects: &[Value]| {
        let codes = objects
            .iter()
            .filter(|object| text(object, "granularity") == "sigungu")
            .map(|object| {
                text(object, "region_code")
                    .chars()
                    .take(2)
                    .collect::<String>()
            })
            .collect::<Vec<_>>();
        (codes.iter().cloned().collect::<BTreeSet<_>>(), codes.len())
    };
    let before = editions(contract)?[previous.as_str()]
        .get("objects")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let (was, was_count) = districts(before);
    let (now, now_count) = districts(objects);
    let left = was.difference(&now).collect::<Vec<_>>();
    let appeared = now.difference(&was).collect::<Vec<_>>();
    ensure!(
        (left.is_empty() || !appeared.is_empty())
            && u64::try_from(left.len() + appeared.len())? <= max_difference,
        "edition {name} covers the 시도 {now:?} where {previous} covered {was:?} (left {left:?}, appeared {appeared:?}): a partial collection, not a new edition"
    );
    #[allow(clippy::cast_precision_loss)]
    let moved = (now_count as f64 - was_count as f64).abs() > was_count as f64 * max_share;
    ensure!(
        !moved,
        "edition {name} holds {now_count} 시군구 objects where {previous} held {was_count} (bound {max_share}): a partial collection, not a new edition"
    );
    Ok(())
}

/// One collected object as its ZIP central directory was read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Measured {
    /// Its Bronze key.
    pub object_key: String,
    /// Its size.
    pub bytes: u64,
    /// Its members' names.
    pub members: Vec<String>,
    /// Its members' dates, `YYYY-MM-DD`.
    pub member_dates: Vec<String>,
}

/// The handoff prefix of a new edition: the served edition's, up to `/edition=`, then this one's.
///
/// # Errors
/// The contract's served edition names no handoff prefix.
pub fn handoff_prefix(contract: &Value, name: &str) -> anyhow::Result<String> {
    let served = text(contract, "served_edition");
    let prefix = editions(contract)?
        .get(served)
        .map(|edition| text(edition, "handoff_prefix"))
        .filter(|prefix| !prefix.is_empty())
        .with_context(|| format!("the served edition {served} names no handoff_prefix"))?;
    let base = prefix.split("/edition=").next().unwrap_or(prefix);
    Ok(format!("{base}/edition={name}"))
}

/// The contract entry for edition `name`, from its objects as they were measured.
///
/// It is checked against the contract as it would stand with it ([`validate`]) and against the
/// edition before it ([`check_not_partial`]): the rule an edition passes to be accepted.
///
/// # Errors
/// An object holds other than one shapefile of this edition, nothing was measured, or the entry
/// fails the rule.
#[allow(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "the provider's member names, compared as vworld_parcel_editions.py compares them"
)]
pub fn propose(
    contract: &Value,
    name: &str,
    measured: &[Measured],
    measured_on: NaiveDate,
) -> anyhow::Result<Value> {
    let pattern = member_pattern()?;
    let mut objects = Vec::with_capacity(measured.len());
    let mut dates = BTreeSet::new();
    for row in measured {
        let shapes = row
            .members
            .iter()
            .filter(|member| member.ends_with(".shp"))
            .collect::<Vec<_>>();
        let found = match shapes.as_slice() {
            [shape] => pattern.captures(shape).filter(|found| &found[2] == name),
            _ => None,
        };
        let Some(found) = found else {
            bail!(
                "{} holds {shapes:?}, not one shapefile of edition {name}",
                row.object_key
            );
        };
        let code = found[1].to_owned();
        let shape = shapes[0];
        objects.push(json!({
            "object_key": row.object_key,
            "bytes": row.bytes,
            "dataset_name": shape.strip_suffix(".shp").unwrap_or(shape),
            "granularity": if code.len() == 2 { "sido" } else { "sigungu" },
            "region_code": code,
        }));
        dates.extend(row.member_dates.iter().cloned());
    }
    ensure!(
        !objects.is_empty(),
        "nothing was measured for edition {name}"
    );
    objects.sort_by(|a, b| {
        (text(a, "granularity") != "sido", text(a, "region_code"))
            .cmp(&(text(b, "granularity") != "sido", text(b, "region_code")))
    });
    let count = |granularity: &str| {
        objects
            .iter()
            .filter(|object| text(object, "granularity") == granularity)
            .count()
    };
    let entry = json!({
        "provider_base_month": base_month(name),
        // Every member's date: an edition is wholly after a change only when its earliest member is.
        "extracted_on": {"earliest": dates.first(), "latest": dates.last()},
        "handoff_prefix": handoff_prefix(contract, name)?,
        "measured_at_utc": measured_on.format("%Y-%m-%d").to_string(),
        "how_measured": "Each object's ZIP central directory was read by ranged request (collect-vworld-parcel-edition, bronze_object_members::measure); the region code is the .shp member's, the extraction dates every member's timestamp.",
        "granularity_counts": {"sido": count("sido"), "sigungu": count("sigungu")},
        "objects": objects,
    });
    let mut merged = contract.clone();
    if let Some(editions) = merged.get_mut("editions").and_then(Value::as_object_mut) {
        editions.insert(name.to_owned(), entry.clone());
    }
    validate(&merged)?;
    check_not_partial(
        contract,
        name,
        entry["objects"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default(),
    )?;
    Ok(entry)
}

/// The endpoint catalog cut to the parcel dataset, so the plan and the inventory read one
/// dataset's pages a day.
///
/// # Errors
/// The catalog lists other than one parcel endpoint.
pub fn endpoint_catalog(catalog: &Value) -> anyhow::Result<Value> {
    let kept = catalog
        .get("endpoints")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|endpoint| text(endpoint, "endpoint_slug") == PROVIDER_ENDPOINT)
        .cloned()
        .collect::<Vec<_>>();
    ensure!(
        kept.len() == 1,
        "the endpoint catalog lists {} {PROVIDER_ENDPOINT} endpoints, expected one",
        kept.len()
    );
    let mut cut = catalog.clone();
    cut["endpoints"] = Value::Array(kept);
    Ok(cut)
}

/// The one-dataset summary the plan reads beside the catalog: the newest held edition's counts
/// are the expected ones (a difference is a warning there, not a refusal).
///
/// # Errors
/// The catalog lists other than one parcel endpoint, or the contract names no editions.
pub fn inventory_summary_csv(contract: &Value, catalog: &Value) -> anyhow::Result<String> {
    let cut = endpoint_catalog(catalog)?;
    let selector = &cut["endpoints"][0]["provider_dataset_selector"];
    let held = names(contract)?;
    let newest = held
        .last()
        .context("the source contract names no editions")?;
    let objects = editions(contract)?[newest.as_str()]
        .get("objects")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let count = objects.len();
    let bytes: u64 = objects
        .iter()
        .filter_map(|object| object.get("bytes").and_then(Value::as_u64))
        .sum();
    #[allow(clippy::cast_precision_loss)]
    let gib = bytes as f64 / f64::from(1_u32 << 30);
    Ok(format!(
        "module,svc_cde,ds_id,file_pages,file_count,large_file_count,listed_gib\nvworld_dataset,{},{},{},{count},0,{gib:.2}\n",
        text(selector, "svc_cde"),
        text(selector, "ds_id"),
        count.div_ceil(10),
    ))
}

#[cfg(test)]
mod tests;
