//! Which Bronze objects a Silver load still owes, decided from the Bronze ledger
//! (it was decided from R2 alone).
//!
//! The record of what a table has loaded is the table itself: every `append_batch_once` commit
//! lists its Bronze objects in the snapshot summary (`foundation.ingest-batch-objects`), and the
//! catalog answers them without Spark (`load_ingested_batch_objects`, as the Silver refresh lanes
//! ask). What exists to load is the ledger's objects of each source
//! ([`crate::bronze_ledger_objects`]): each with when its run collected it, which the plan hands
//! the load as the object's snapshot (never parsed from the key), and when it
//! landed. So a load needs no queue beside them: it takes the sources' objects, takes away what the
//! table records under the object's key or a key the object had before (an in-place re-key keeps
//! the object's row and bytes), and fetches the rest into a directory of its
//! own run, which the load reads and the script removes.
//!
//! Two bounds. The horizon ([`horizon`]) is how far back a table's record can be believed: an expired snapshot
//! takes its record with it, so an unrecorded object that landed before the oldest snapshot the table keeps may
//! have been loaded, and would be appended again. One that landed since was not, however long no run came for it.
//! An object landed when its ledger row was written, which a re-key keeps (R2's
//! own modification time would restart with a copy). The window is how late an object may arrive in
//! a healthy pipeline. An unrecorded object inside the horizon but older than the window is still
//! owed and loaded, and is named `late` in the plan: the lane reports it beside what it loaded, a warning of its
//! own, so a load that had been failing for longer than the window cannot pass unseen (a check that sees
//! nothing happening must not read as green). Only an object whose window ran out while the table
//! already held a snapshot is late: a table born later (a component's switch rebuilds its tables from
//! Bronze) never had a load that could fail it, and its first fill would
//! otherwise fail every run that loads history.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Duration, Utc};
use foundation_outbox::object_storage::R2ObjectStorageConfig;
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::code_change;
use foundation_publisher_silver::silver_load_plan::PLAN_SCHEMA;
use lakehouse_infrastructure::IngestCommitLog;
use serde::Serialize;
use serde_json::{json, Value as JsonValue};

use crate::bronze_ledger_objects::{ledger_from_env, objects_of, LedgerObject};
use crate::public_data_control_support::write_json_file;
use foundation_shared_kernel::settings;

const PREFIX: &str = "FOUNDATION_PLATFORM_SILVER_LOAD";
const MAINTENANCE_CONTRACT: &str =
    include_str!("../../../contracts/lakehouse/lakehouse-maintenance.contract.json");
/// Days kept between the snapshot retention and what is taken for certainly kept, so a record about to expire is not
/// read as an answer.
const HORIZON_MARGIN_DAYS: i64 = 2;

/// What a load owes, and what it saw.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub(crate) struct Selection {
    pub(crate) owed: Vec<String>,
    pub(crate) listed: usize,
    pub(crate) recorded: usize,
    pub(crate) beyond_bound: usize,
    /// Owed objects older than the window, with when each one's window ran out: loaded, and reported late.
    pub(crate) late: BTreeMap<String, DateTime<Utc>>,
    /// Objects older than the horizon, whose record may have expired: neither compared nor loaded.
    pub(crate) beyond_horizon: usize,
    /// Under a re-derivation, the uploads of a provider file older than its newest.
    pub(crate) superseded: usize,
    /// Under a re-derivation, the newest uploads no commit records under the lane's code version.
    pub(crate) rederived: usize,
}

/// The snapshot retention the window must stay under.
pub(crate) fn snapshot_retain_days() -> anyhow::Result<i64> {
    let contract: JsonValue = serde_json::from_str(MAINTENANCE_CONTRACT)
        .context("lakehouse-maintenance.contract.json is not valid")?;
    find_retain_days(&contract).context("lakehouse-maintenance.contract.json names no retain_days")
}

fn find_retain_days(value: &JsonValue) -> Option<i64> {
    match value {
        JsonValue::Object(map) => map
            .get("retain_days")
            .and_then(JsonValue::as_i64)
            .or_else(|| map.values().find_map(find_retain_days)),
        JsonValue::Array(items) => items.iter().find_map(find_retain_days),
        _ => None,
    }
}

/// From when on an unrecorded object was certainly never loaded; `None` when that is so of every one.
///
/// What loaded it would be a snapshot committed after it landed, and `main` keeps all of those since the oldest it keeps
/// (`since`, with whether it is the table's first: [`kept_lineage`]), and all younger than the retention (`retained`).
/// The earlier of the two: a table no run came to for weeks keeps an old one, and owes what landed after it.
fn horizon(
    (since, first): (Option<DateTime<Utc>>, bool),
    retained: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    (!first).then(|| since.map_or(retained, |since| since.min(retained)))
}

/// Unrecorded objects inside the horizon, oldest first, at most `max_objects` of them; those older
/// than the window whose window ran out after the table's first snapshot (`born_at`) are also named
/// late.
///
/// A source's newest object is owed past the horizon too while the table still records an older one of the source:
/// records expire oldest first, so its own would be there. A file no load could take (`silver_load_lane`'s held) so
/// stays owed, and seen, until it loads or a later one takes its place.
pub(crate) fn select(
    listed: &[LedgerObject],
    recorded: &BTreeSet<String>,
    now: DateTime<Utc>,
    window_days: i64,
    horizon: Option<DateTime<Utc>>,
    max_objects: usize,
    born_at: Option<DateTime<Utc>>,
) -> Selection {
    let late_before = now - Duration::days(window_days);
    let mut newest: BTreeMap<&str, &LedgerObject> = BTreeMap::new();
    let mut oldest_recorded: BTreeMap<&str, DateTime<Utc>> = BTreeMap::new();
    for object in listed {
        let slug = object.source_slug.as_str();
        let held = newest.entry(slug).or_insert(object);
        if (object.landed_at, &object.key) > (held.landed_at, &held.key) {
            *held = object;
        }
        if !object.is_owed(recorded, None) {
            let oldest = oldest_recorded.entry(slug).or_insert(object.landed_at);
            *oldest = object.landed_at.min(*oldest);
        }
    }
    let told = |object: &LedgerObject| {
        let slug = object.source_slug.as_str();
        newest
            .get(slug)
            .is_some_and(|newest| newest.key == object.key)
            && oldest_recorded
                .get(slug)
                .is_some_and(|oldest| *oldest < object.landed_at)
    };
    let mut owed = Vec::new();
    let mut selection = Selection {
        listed: listed.len(),
        ..Selection::default()
    };
    for object in listed {
        if horizon.is_some_and(|horizon| object.landed_at < horizon) && !told(object) {
            selection.beyond_horizon += 1;
        } else if !object.is_owed(recorded, None) {
            selection.recorded += 1;
        } else {
            owed.push(object);
        }
    }
    owed.sort_by(|a, b| (a.landed_at, &a.key).cmp(&(b.landed_at, &b.key)));
    selection.beyond_bound = owed.len().saturating_sub(max_objects);
    for object in owed.into_iter().take(max_objects) {
        let window_end = object.landed_at + Duration::days(window_days);
        if object.landed_at < late_before && born_at.is_some_and(|born| born <= window_end) {
            selection.late.insert(object.key.clone(), window_end);
        }
        selection.owed.push(object.key.clone());
    }
    selection
}

/// What a re-derivation owes: what `new` owes (`select`'s
/// answer without its bound: the objects no commit records at all), and the newest upload of each
/// provider file ([`LedgerObject::file`]) that no commit records under the lane's code version
/// `version`, oldest first, at most `max_objects` of them.
///
/// The new objects stay in: one loaded under the version alone counts as loaded for every later
/// plain plan, and an older upload of a file loaded after its newest would append its stale rows.
/// An older upload already loaded is superseded, not read again: compared after the newest, it
/// would append its stale rows and remove them again. A file's newest upload is owed however old,
/// since the version's records are the re-derivation's own.
pub(crate) fn select_derived(
    listed: &[LedgerObject],
    recorded: &BTreeSet<String>,
    version: &str,
    new: Selection,
    max_objects: usize,
) -> Selection {
    let mut newest: BTreeMap<(&str, String), &LedgerObject> = BTreeMap::new();
    for object in listed {
        let held = newest
            .entry((object.source_slug.as_str(), object.file()))
            .or_insert(object);
        if (object.landed_at, &object.key) > (held.landed_at, &held.key) {
            *held = object;
        }
    }
    let rederived: BTreeSet<&str> = newest
        .values()
        .filter(|object| object.is_owed(recorded, Some(version)))
        .map(|object| object.key.as_str())
        .collect();
    let fresh: BTreeSet<&str> = new.owed.iter().map(String::as_str).collect();
    let mut owed: Vec<&LedgerObject> = listed
        .iter()
        .filter(|object| {
            fresh.contains(object.key.as_str()) || rederived.contains(object.key.as_str())
        })
        .collect();
    owed.sort_by(|a, b| (a.landed_at, &a.key).cmp(&(b.landed_at, &b.key)));
    owed.dedup_by(|a, b| a.key == b.key);
    let taken: Vec<String> = owed
        .iter()
        .take(max_objects)
        .map(|object| object.key.clone())
        .collect();
    Selection {
        late: new
            .late
            .into_iter()
            .filter(|(key, _)| taken.contains(key))
            .collect(),
        beyond_bound: owed.len().saturating_sub(max_objects),
        owed: taken,
        superseded: listed.len() - newest.len(),
        rederived: rederived.len(),
        ..new
    }
}

/// `main`'s lineage back to the oldest snapshot the table still keeps.
///
/// That snapshot's commit time (before it no load could have missed an object), and whether it is
/// the table's first (no parent), so that no snapshot, and no load record with it, has expired. A
/// table never written is complete.
pub(crate) fn kept_lineage(log: &IngestCommitLog) -> (Option<DateTime<Utc>>, bool) {
    let mut oldest = log.head.and_then(|head| log.snapshots.get(&head).copied());
    while let Some((Some(parent), _)) = oldest {
        match log.snapshots.get(&parent) {
            Some(next) => oldest = Some(*next),
            None => break,
        }
    }
    (
        oldest.and_then(|(_, at)| DateTime::<Utc>::from_timestamp_millis(at)),
        oldest.is_none_or(|(parent, _)| parent.is_none()),
    )
}

/// `bronze/source=<slug>/<leaf>` → `<slug>`.
pub(crate) fn source_of(key: &str) -> anyhow::Result<&str> {
    key.strip_prefix("bronze/source=")
        .and_then(|rest| rest.split_once('/'))
        .map(|(slug, _)| slug)
        .filter(|slug| {
            !slug.is_empty()
                && slug
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .with_context(|| format!("{key} is not a Bronze object key"))
}

fn local_path(output_dir: &Path, key: &str) -> anyhow::Result<PathBuf> {
    let leaf = key.rsplit('/').next().unwrap_or_default();
    ensure!(
        !leaf.is_empty()
            && leaf
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')),
        "{key} has an unexpected leaf"
    );
    Ok(output_dir.join("objects").join(source_of(key)?).join(leaf))
}

/// What one plan is asked for.
pub(crate) struct PlanRequest<'a> {
    pub(crate) table: &'a str,
    pub(crate) slugs: &'a [String],
    pub(crate) window_days: i64,
    pub(crate) max_objects: usize,
    pub(crate) output_dir: &'a Path,
    /// The objects the run could not load: not planned again in it.
    pub(crate) held: &'a BTreeSet<String>,
    /// The keys no load takes, as a regular expression: not planned, so never fetched.
    pub(crate) left_in_bronze: Option<&'a str>,
}

/// What a plan owes: the objects fetched (and their keys), and those of them that are late.
pub(crate) struct Planned {
    pub(crate) owed: usize,
    pub(crate) late: BTreeMap<String, DateTime<Utc>>,
    pub(crate) keys: Vec<String>,
}

/// Reads the sources' objects from the ledger, asks the table, fetches what it owes and writes
/// `plan.json`.
///
/// # Errors
/// Returns an error when the configuration is invalid, the window is not shorter than the
/// snapshot retention, the ledger, R2 or the catalog cannot be read, or a file cannot be written.
pub async fn run() -> anyhow::Result<()> {
    let table = settings::required(&format!("{PREFIX}_TABLE"))?;
    let slugs = settings::required(&format!("{PREFIX}_SOURCE_SLUGS"))?
        .split(',')
        .map(str::trim)
        .filter(|slug| !slug.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    ensure!(!slugs.is_empty(), "{PREFIX}_SOURCE_SLUGS names no source");
    let window_days: i64 = settings::required(&format!("{PREFIX}_WINDOW_DAYS"))?
        .trim()
        .parse()
        .with_context(|| format!("{PREFIX}_WINDOW_DAYS must be a whole number of days"))?;
    let max_objects: usize = settings::required(&format!("{PREFIX}_MAX_OBJECTS"))?
        .trim()
        .parse()
        .with_context(|| format!("{PREFIX}_MAX_OBJECTS must be a whole number"))?;
    let output_dir = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?);
    plan(&PlanRequest {
        table: &table,
        slugs: &slugs,
        window_days,
        max_objects,
        output_dir: &output_dir,
        held: &BTreeSet::new(),
        left_in_bronze: None,
    })
    .await
    .map(|_| ())
}

/// One object's entry in `plan.json`.
///
/// Its key and source, when it was collected and landed, the provider's id and update day of the
/// file (null when the collector recorded none; the 필지고유번호변동연혁 load names its edition by
/// them), whether the provider had replaced it before it was received, the year it is of when the
/// collector recorded one, where the plan put it and its size.
fn plan_entry(object: &LedgerObject, local_path: &str, size_bytes: usize) -> JsonValue {
    json!({
        "object_key": object.key,
        "source_slug": object.source_slug,
        "collected_at": object.collected_at.to_rfc3339(),
        "landed_at": object.landed_at.to_rfc3339(),
        "provider_file_id": object.provider_file_id,
        "provider_updated_at": object.provider_updated_at.map(|day| day.to_string()),
        "earlier_edition": object.earlier_edition,
        "edition_year": object.edition_year,
        "local_path": local_path,
        "size_bytes": size_bytes,
    })
}

/// One plan: [`run`]'s work for a caller that holds its settings (a lane's own command).
///
/// # Errors
/// As [`run`].
pub(crate) async fn plan(request: &PlanRequest<'_>) -> anyhow::Result<Planned> {
    let PlanRequest {
        table,
        slugs,
        window_days,
        max_objects,
        output_dir,
        held,
        left_in_bronze,
    } = *request;
    let left_in_bronze = left_in_bronze.map(regex::Regex::new).transpose()?;
    let retained_days = snapshot_retain_days()? - HORIZON_MARGIN_DAYS;
    if window_days < 1 || window_days >= retained_days {
        bail!(
            "{PREFIX}_WINDOW_DAYS is {window_days}; it must be at least 1 and shorter than {retained_days} days (the snapshot retention less {HORIZON_MARGIN_DAYS}), past which a load record may have expired"
        );
    }

    let storage = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("a Silver load plan reads R2 with the lakehouse reader key")?,
    );
    let ledger = ledger_from_env().await?;
    let mut listed = objects_of(&ledger, slugs).await?;
    listed.retain(|object| {
        !held.contains(&object.key)
            && !left_in_bronze
                .as_ref()
                .is_some_and(|keys| keys.is_match(&object.key))
    });
    ledger.close().await;
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let recorded = catalog
        .load_ingested_batch_objects(
            foundation_publisher_core::lakehouse_catalog::contract_table(table)?,
        )
        .await?
        .unwrap_or_default();
    let kept = kept_lineage(
        &catalog
            .load_ingest_commit_log(
                foundation_publisher_core::lakehouse_catalog::contract_table(table)?,
            )
            .await?
            .unwrap_or_default(),
    );
    let now = Utc::now();
    let horizon = horizon(kept, now - Duration::days(retained_days));
    // The lane's code version while no run of it succeeded under it (2026-12-10
    // addendum; Dagster gives it, code_change.environment).
    let derivation = code_change::rebuild()?;
    let new = |bound| select(&listed, &recorded, now, window_days, horizon, bound, kept.0);
    let selection = match derivation.as_deref() {
        Some(version) => select_derived(&listed, &recorded, version, new(usize::MAX), max_objects),
        None => new(max_objects),
    };

    let mut objects = Vec::new();
    for key in &selection.owed {
        let path = local_path(output_dir, key)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let bytes = storage
            .get_object_bytes(key)
            .await
            .with_context(|| format!("failed to read {key}"))?;
        std::fs::write(&path, &bytes)
            .with_context(|| format!("failed to write {}", path.display()))?;
        // What the ledger knows of it: when its run collected it (the object's snapshot) and when it
        // landed (the edition of a source whose key names no run).
        let object = listed
            .iter()
            .find(|object| &object.key == key)
            .with_context(|| format!("{key} left the ledger while planned"))?;
        ensure!(
            object.source_slug == source_of(key)?,
            "{key} is a row of {} in the ledger",
            object.source_slug
        );
        objects.push(plan_entry(
            object,
            &path
                .strip_prefix(output_dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/"),
            bytes.len(),
        ));
    }
    let plan = json!({
        "schema_version": PLAN_SCHEMA,
        "table": table,
        "window_days": window_days,
        "horizon": horizon,
        "derivation": derivation,
        "selection": selection,
        "objects": objects,
    });
    write_json_file(&output_dir.join("plan.json"), &plan)?;
    println!(
        "silver-load-plan {}",
        json!({"table": plan["table"], "owed": objects.len(), "listed": selection.listed,
               "recorded": selection.recorded, "beyond_bound": selection.beyond_bound,
               "late": selection.late.len(), "beyond_horizon": selection.beyond_horizon,
               "derivation": plan["derivation"], "superseded": selection.superseded,
               "rederived": selection.rederived})
    );
    Ok(Planned {
        owed: objects.len(),
        late: selection.late,
        keys: selection.owed.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        horizon, kept_lineage, plan_entry, select, select_derived, snapshot_retain_days, source_of,
    };
    use crate::bronze_ledger_objects::LedgerObject;
    use chrono::{DateTime, Duration, Utc};
    use std::collections::{BTreeMap, BTreeSet};

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .map(|value| value.with_timezone(&Utc))
            .unwrap_or_default()
    }

    /// Of a table whose oldest snapshot is as old as the retention.
    fn retained(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        Some(now - Duration::days(28))
    }

    /// The provider's file id and update day reach the plan, null when the collector recorded none:
    /// the 필지고유번호변동연혁 lane names its edition by them (W121 2026-12-02).
    #[test]
    fn a_plan_entry_carries_the_providers_file_and_update_day() {
        let mut listed = object("a.json", "2099-01-02T00:00:00Z");
        let entry = plan_entry(&listed, "objects/a.json", 1);
        assert!(entry["provider_file_id"].is_null() && entry["provider_updated_at"].is_null());
        listed.provider_file_id = Some("30527-5".to_owned());
        listed.provider_updated_at = chrono::NaiveDate::from_ymd_opt(2099, 7, 1);
        let entry = plan_entry(&listed, "objects/a.json", 1);
        assert_eq!(
            (
                entry["provider_file_id"].as_str(),
                entry["provider_updated_at"].as_str(),
                entry["local_path"].as_str(),
            ),
            (Some("30527-5"), Some("2099-07-01"), Some("objects/a.json"))
        );
    }

    fn object(leaf: &str, when: &str) -> LedgerObject {
        LedgerObject {
            source_slug: "datagokr__onbid_real_estate_item".to_owned(),
            key: format!("bronze/source=datagokr__onbid_real_estate_item/{leaf}"),
            size_bytes: 1,
            collected_at: at(when),
            landed_at: at(when),
            former_keys: Vec::new(),
            provider_file_id: None,
            provider_updated_at: None,
            earlier_edition: false,
            edition_year: None,
        }
    }

    /// A re-derivation (the 실거래 address key, W121g) reads the
    /// newest upload of each provider file once under the lane's code version, however old, beside
    /// what is new: a plain record does not count, an older upload loaded before is superseded, and
    /// the version's own record ends it. A new object is owed once, its file's older new upload first.
    #[test]
    fn a_re_derivation_owes_each_file_s_newest_upload_once_under_the_code_version() {
        let hash = |digit: char| digit.to_string().repeat(64);
        let upload = |file: &str, digit: char, when: &str| {
            object(&format!("{file}--sha256-{}.gz", hash(digit)), when)
        };
        let listed = [
            upload("m-209901", 'a', "2098-01-01T00:00:00Z"),
            upload("m-209901", 'b', "2099-01-05T00:00:00Z"),
            upload("m-209902", 'c', "2098-02-01T00:00:00Z"),
            upload("m-209903", 'd', "2098-03-01T00:00:00Z"),
            upload("m-209904", 'e', "2099-01-08T00:00:00Z"),
            upload("m-209904", 'f', "2099-01-09T00:00:00Z"),
        ];
        let recorded: BTreeSet<String> = listed[..4]
            .iter()
            .map(|object| object.key.clone())
            .collect();
        let now = at("2099-01-10T06:00:00Z");
        let born = Some(at("2098-01-01T00:00:00Z"));
        let derived = |recorded: &BTreeSet<String>, bound| {
            let new = select(&listed, recorded, now, 7, retained(now), usize::MAX, born);
            select_derived(&listed, recorded, "c0de", new, bound)
        };
        let selection = derived(&recorded, 10);
        let keys = |indices: &[usize]| -> Vec<String> {
            indices
                .iter()
                .map(|index| listed[*index].key.clone())
                .collect()
        };
        assert_eq!(
            selection.owed,
            keys(&[2, 3, 1, 4, 5]),
            "each file's newest, oldest first, and both new uploads of the fourth file"
        );
        assert_eq!((selection.superseded, selection.rederived), (2, 4));
        let mut recorded = recorded;
        recorded.insert(format!("{}@c0de", listed[3].key));
        let selection = derived(&recorded, 2);
        assert_eq!(selection.owed, keys(&[2, 1]));
        assert_eq!(selection.beyond_bound, 2);
        // What the version's commits recorded counts as loaded for every later plain plan.
        recorded.extend([4, 5].map(|index| format!("{}@c0de", listed[index].key)));
        let plain = select(&listed, &recorded, now, 7, retained(now), 10, born);
        assert!(plain.owed.is_empty(), "{:?}", plain.owed);
        // An earlier edition received after the one shown now does not take its place.
        let mut listed = listed.clone();
        listed[3].earlier_edition = true;
        let past = upload("m-209903", '9', "2098-02-15T00:00:00Z");
        let listed = [&listed[3..4], &[past]].concat();
        let loaded = listed.iter().map(|object| object.key.clone()).collect();
        let new = select(&listed, &loaded, now, 7, retained(now), usize::MAX, born);
        let selection = select_derived(&listed, &loaded, "c0de", new, 10);
        assert_eq!((selection.superseded, selection.rederived), (0, 2));
        // Nor does the next year's edition take the place of this year's.
        let mut years = listed;
        years[0].earlier_edition = false;
        years[0].edition_year = Some("2098".to_owned());
        years[1].edition_year = Some("2099".to_owned());
        let new = select(&years, &loaded, now, 7, retained(now), usize::MAX, born);
        let selection = select_derived(&years, &loaded, "c0de", new, 10);
        assert_eq!((selection.superseded, selection.rederived), (0, 2));
    }

    /// 2026-11-28: the Bronze epoch re-keyed 4,384 objects in place. A copy
    /// restarts R2's modification time and the table recorded the old key, so a plan from R2 would
    /// have loaded every one of them again. The ledger keeps the row's landing and its former keys.
    #[test]
    fn a_re_keyed_object_keeps_its_landing_and_its_load_record() {
        let mut moved = object("item--sha256-00.gz", "2099-01-09T00:00:00Z");
        moved.former_keys = vec![format!(
            "bronze/source=datagokr__onbid_real_estate_item/item-{}.gz",
            "20990109t000000z"
        )];
        let expired = object("old--sha256-00.gz", "2098-11-01T00:00:00Z");
        let recorded = BTreeSet::from([moved.former_keys[0].clone()]);
        let selection = select(
            &[moved, expired],
            &recorded,
            at("2099-01-10T06:00:00Z"),
            7,
            retained(at("2099-01-10T06:00:00Z")),
            10,
            Some(at("2098-01-01T00:00:00Z")),
        );
        assert!(selection.owed.is_empty(), "{:?}", selection.owed);
        assert_eq!((selection.recorded, selection.beyond_horizon), (1, 1));
    }

    /// A held file (`silver_load_lane`) went out of every plan at the horizon, and its run then passed as if it had
    /// loaded.
    #[test]
    fn a_source_s_newest_object_stays_owed_past_the_horizon_while_an_older_one_is_recorded() {
        let listed = [
            object("loaded.gz", "2098-06-01T00:00:00Z"),
            object("held.gz", "2098-11-01T00:00:00Z"),
        ];
        let owed = |recorded: &BTreeSet<String>| {
            let now = at("2099-01-10T06:00:00Z");
            select(&listed, recorded, now, 7, retained(now), 10, None).owed
        };
        let recorded = BTreeSet::from([listed[0].key.clone()]);
        assert_eq!(owed(&recorded), [listed[1].key.clone()]);
        assert!(
            owed(&BTreeSet::new()).is_empty(),
            "no record reaches that far back: its own may have expired"
        );
    }

    #[test]
    fn a_load_owes_the_unrecorded_objects_inside_the_horizon_oldest_first() {
        let listed = [
            object("c.gz", "2099-01-10T03:00:00Z"),
            object("a.gz", "2099-01-10T00:00:00Z"),
            object("b.gz", "2099-01-09T00:00:00Z"),
            object("late.gz", "2098-12-25T00:00:00Z"),
            object("expired.gz", "2098-11-01T00:00:00Z"),
        ];
        let recorded = BTreeSet::from([listed[1].key.clone()]);
        let born = Some(at("2098-01-01T00:00:00Z"));
        let selection = select(
            &listed,
            &recorded,
            at("2099-01-10T06:00:00Z"),
            7,
            retained(at("2099-01-10T06:00:00Z")),
            10,
            born,
        );
        let leaves = |keys: &[String]| {
            keys.iter()
                .map(|key| key.rsplit('/').next().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(leaves(&selection.owed), ["late.gz", "b.gz", "c.gz"]);
        assert_eq!(
            selection.late,
            BTreeMap::from([(listed[3].key.clone(), at("2099-01-01T00:00:00Z"))]),
            "a late object is loaded, and named with when its window ran out"
        );
        assert_eq!(
            (
                selection.listed,
                selection.recorded,
                selection.beyond_horizon
            ),
            (5, 1, 1),
            "an object past the horizon may have lost its record; it is not compared"
        );
        let bounded = select(
            &listed,
            &recorded,
            at("2099-01-10T06:00:00Z"),
            7,
            retained(at("2099-01-10T06:00:00Z")),
            1,
            born,
        );
        assert_eq!((bounded.owed.len(), bounded.beyond_bound), (1, 2));
    }

    /// The calculations stood still for weeks: no commit, and no maintenance either. What came meanwhile was dropped from the
    /// plan on its 29th day, and nothing said so.
    #[test]
    fn what_landed_while_no_run_came_is_owed_however_long_ago() {
        let now = at("2099-03-01T00:00:00Z");
        let days_ago = |days| now - Duration::days(days);
        let landed = |days| {
            let leaf = format!("{days}.gz");
            LedgerObject {
                landed_at: days_ago(days),
                ..object(&leaf, "2099-01-01T00:00:00Z")
            }
        };
        let listed = [46, 40, 1].map(landed);
        let owed = |oldest_kept| {
            let horizon = horizon((Some(oldest_kept), false), days_ago(28));
            let none = BTreeSet::new();
            let selection = select(&listed, &none, now, 7, horizon, 10, Some(oldest_kept));
            (selection.owed, selection.beyond_horizon)
        };
        let keys = |from: usize| -> Vec<String> {
            let listed = listed[from..].iter();
            listed.map(|object| object.key.clone()).collect()
        };
        assert_eq!(owed(days_ago(45)), (keys(1), 1));
        // Maintenance came back and expired all but the last commit, made before the second landed.
        assert_eq!(owed(days_ago(41)), (keys(1), 1));
        // A table committed every day: what it lacks from before its oldest snapshot may have been loaded then.
        assert_eq!(owed(days_ago(30)), (keys(2), 2));
        // Its oldest is yesterday's: a younger snapshot than the retention is expired by no maintenance.
        assert_eq!(owed(days_ago(1)), (keys(2), 2));
        assert_eq!(horizon((None, true), days_ago(28)), None, "nothing expired");
    }

    /// W109e (the first Lakekeeper switch): a component's tables are rebuilt from Bronze into tables
    /// the reconciler made empty. Its history is older than the window, but no load of that table could
    /// have missed it: neither the first fill (no snapshot) nor its next runs (a table born after the
    /// window ran out) name it late, so the rebuild does not fail by design; an object whose window
    /// runs out while the table holds a snapshot still does.
    #[test]
    fn only_a_window_that_ran_out_while_the_table_existed_is_late() {
        let listed = [
            object("history.gz", "2099-01-01T00:00:00Z"),
            object("recent.gz", "2099-01-09T00:00:00Z"),
        ];
        let none = BTreeSet::new();
        let now = at("2099-01-10T06:00:00Z");
        let first_fill = select(&listed, &none, now, 3, retained(now), 10, None);
        assert_eq!((first_fill.owed.len(), first_fill.late.len()), (2, 0));
        let born_today = select(
            &listed,
            &none,
            now,
            3,
            retained(now),
            10,
            Some(at("2099-01-10T05:00:00Z")),
        );
        assert!(born_today.late.is_empty(), "{:?}", born_today.late);
        let born_before = select(
            &listed,
            &none,
            now,
            3,
            retained(now),
            10,
            Some(at("2099-01-02T00:00:00Z")),
        );
        assert_eq!(
            born_before.late.len(),
            1,
            "history's window ran out on 01-04, the table was there"
        );
    }

    #[test]
    fn only_a_table_that_lost_its_first_snapshot_may_have_lost_a_load_record() {
        // W121e: a table rebuilt from Bronze keeps its first snapshot, so its history is compared.
        let log = |head, snapshots: &[(i64, Option<i64>, i64)]| {
            lakehouse_infrastructure::IngestCommitLog {
                head,
                snapshots: snapshots
                    .iter()
                    .map(|&(id, parent, at)| (id, (parent, at)))
                    .collect(),
                ..Default::default()
            }
        };
        assert_eq!(kept_lineage(&log(None, &[])), (None, true));
        let born = chrono::DateTime::from_timestamp_millis(1_000);
        assert_eq!(
            kept_lineage(&log(Some(2), &[(1, None, 1_000), (2, Some(1), 2_000)])),
            (born, true)
        );
        // Its parent expired: the oldest kept snapshot is the bound, and records before it may be gone.
        assert_eq!(
            kept_lineage(&log(Some(2), &[(1, Some(0), 1_000), (2, Some(1), 2_000)])),
            (born, false)
        );
    }

    #[test]
    fn the_horizon_stays_inside_the_snapshot_retention() -> anyhow::Result<()> {
        // An expired snapshot takes its load record with it; a horizon that reached past the
        // retention would read a loaded object as owed and append it again. Every contract's load
        // window stays inside it, or plan() refuses the run (W121e: the change history's 45 days
        // was refused only at its first AWS run).
        fn windows(value: &serde_json::Value, found: &mut Vec<i64>) {
            match value {
                serde_json::Value::Object(map) => {
                    found.extend(map.get("window_days").and_then(serde_json::Value::as_i64));
                    map.values().for_each(|inner| windows(inner, found));
                }
                serde_json::Value::Array(items) => {
                    items.iter().for_each(|inner| windows(inner, found))
                }
                _ => {}
            }
        }
        let horizon = snapshot_retain_days()? - super::HORIZON_MARGIN_DAYS;
        // cargo runs a test in its package directory.
        let contracts = std::path::Path::new("../../contracts/lakehouse");
        for entry in std::fs::read_dir(contracts)? {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let mut found = Vec::new();
                windows(&serde_json::from_slice(&std::fs::read(&path)?)?, &mut found);
                for days in found {
                    assert!(
                        (1..horizon).contains(&days),
                        "{}: window_days {days} is not inside the horizon {horizon}",
                        path.display()
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn only_a_bronze_key_names_a_source() -> anyhow::Result<()> {
        assert_eq!(
            source_of("bronze/source=datagokr__onbid_real_estate_item/x.gz")?,
            "datagokr__onbid_real_estate_item"
        );
        assert!(source_of("silver/x.gz").is_err());
        assert!(source_of("bronze/source=../x.gz").is_err());
        Ok(())
    }
}
