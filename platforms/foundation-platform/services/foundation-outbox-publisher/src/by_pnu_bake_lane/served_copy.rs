//! The documents in service, copied once from the lakehouse bucket to the work store (`switch-parcel-edition`'s `EDITION_TO`
//! [`COPY`]).
//!
//! shortcut: a step of the documents' move and no lane's. It goes, with its word (`by_pnu_rollback.py`) and its rights
//! (infra/aws collect.tf `served_copy`), once the front door reads the work store.
//!
//! Of every lane in service: its list, every file of the generations the list names, and the samples the edge probe asks
//! for. A dry run lists both buckets and writes nothing: before the copy it says what there is to copy, after it that
//! every file is there. A file is the same one when its size and its `ETag` are: each was put whole, so both stores tag
//! it with its MD5. The lists are written once the files of all of them are there, so nothing reads one that names a file
//! the store has not.

use std::collections::BTreeMap;

use anyhow::{ensure, Context as _};
use foundation_outbox::object_storage::{
    ObjectStorageService as _, ObjectWriteMode, PutObjectRequest, R2InventoryRequest,
    R2ObjectStorage, R2ObjectStorageConfig, WorkStoreSettings, MAX_R2_INVENTORY_MAX_KEYS,
};
use foundation_publisher_by_pnu::by_pnu_serving_manifest::ServedManifest;
use foundation_publisher_core::{
    by_pnu_gateway_contract::{section_pack_policy, ByPnuLane},
    r2_layout::{by_pnu, by_pnu_packs},
};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde_json::json;

/// What a person asks for by hand.
pub(super) const COPY: &str = "copy_served";
/// How many files are copied at once, each held whole in memory.
const AT_ONCE: usize = 128;
/// The most files a run writes: past it a person first looks at what the dry run counted.
const MOST_FILES: usize = 270_000;
/// How many of the files that differ a run names.
const SAMPLE: usize = 10;

/// Files of one bucket: the size and the tag of each.
type Files = BTreeMap<String, (i64, String)>;

/// A lane in service, in both buckets.
struct Served {
    lane: ByPnuLane,
    /// The key of its list, which is one of the files.
    list: &'static str,
    /// Where its files are, the list itself among them.
    places: Vec<String>,
    here: Files,
    there: Files,
}

impl Served {
    /// What the work store lacks, and what it has that is not the lakehouse bucket's.
    fn compared(&self) -> (Vec<&str>, Vec<&str>) {
        let owed = self
            .here
            .keys()
            .filter(|key| !self.there.contains_key(*key));
        let other = self
            .there
            .iter()
            .filter(|(key, file)| self.here.get(*key) != Some(*file));
        (
            owed.map(String::as_str).collect(),
            other.map(|(key, _)| key.as_str()).collect(),
        )
    }
}

fn bytes<'a>(files: impl Iterator<Item = &'a (i64, String)>) -> i64 {
    files.map(|(size, _)| size).sum()
}

async fn files(store: &R2ObjectStorage, places: &[String]) -> anyhow::Result<Files> {
    let mut files = Files::new();
    for place in places {
        let request = R2InventoryRequest::new(Some(place), Some(MAX_R2_INVENTORY_MAX_KEYS))?;
        for file in store.inventory_audit(request).await?.objects() {
            let tag = file
                .e_tag
                .clone()
                .with_context(|| format!("{} has no tag", file.key))?;
            files.insert(file.key.clone(), (file.size_bytes, tag));
        }
    }
    Ok(files)
}

/// Where the files of `lane` in service are, from its list in the lakehouse bucket; `None` of a lane nothing serves yet.
async fn places_of(
    lakehouse: &R2ObjectStorage,
    lane: ByPnuLane,
    list: &str,
) -> anyhow::Result<Option<Vec<String>>> {
    if !lakehouse.object_exists(list).await? {
        return Ok(None);
    }
    let served = ServedManifest::parse(lane, &lakehouse.get_object_bytes(list).await?)?
        .section_packs
        .with_context(|| format!("{list} serves no section packs"))?;
    let mut places = served
        .sections
        .iter()
        .map(|section| by_pnu_packs::directory(lane, &section.name, section.generation, None))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let sample = by_pnu::gate_sample_key(lane, "", "");
    let samples = sample.rfind('/').context("a sample is in no folder")?;
    places.extend([sample[..=samples].to_owned(), list.to_owned()]);
    Ok(Some(places))
}

async fn copy(
    lakehouse: &R2ObjectStorage,
    work: &R2ObjectStorage,
    lane: ByPnuLane,
    key: String,
) -> anyhow::Result<()> {
    let body = lakehouse.get_object_bytes(&key).await?;
    let (packs, lists) = (section_pack_policy()?, lane.policy()?);
    let (content_type, cache_control) = if by_pnu_packs::parse_pack_key(lane, &key).is_some() {
        (&packs.content_type, &packs.cache_control)
    } else {
        (&lists.content_type, &lists.manifest_cache_control)
    };
    work.put_object(PutObjectRequest {
        key,
        body,
        content_type: content_type.clone(),
        cache_control: cache_control.clone(),
        write_mode: ObjectWriteMode::CreateOnly,
        sha256: None,
    })
    .await?;
    Ok(())
}

/// Says what both buckets hold of `lanes`: how many files are still to copy.
///
/// # Errors
/// The work store holds a file that is not the lakehouse bucket's.
fn compare(lanes: &[Served], unserved: &[&str]) -> anyhow::Result<usize> {
    let (mut to_copy, mut others) = (0, Vec::new());
    for served in lanes {
        let (owed, other) = served.compared();
        println!(
            "copy_served {}",
            json!({
                "lane": served.lane.name(),
                "files": served.here.len(),
                "bytes": bytes(served.here.values()),
                "to_copy": owed.len(),
                "bytes_to_copy": bytes(owed.iter().filter_map(|key| served.here.get(*key))),
                "not_the_same": other.len(),
            })
        );
        to_copy += owed.len();
        others.extend(other);
    }
    println!(
        "copy_served {}",
        json!({
            "files": lanes.iter().map(|served| served.here.len()).sum::<usize>(),
            "bytes": lanes.iter().map(|served| bytes(served.here.values())).sum::<i64>(),
            "to_copy": to_copy,
            "not_the_same": others.len(),
            "unserved_lanes": unserved,
        })
    );
    others.truncate(SAMPLE);
    ensure!(
        others.is_empty(),
        "the work store has files that are not the ones served: {others:?}"
    );
    Ok(to_copy)
}

/// Copies what the work store lacks of the documents in service, or with `dry_run` only counts it.
///
/// # Errors
/// The work store has a file that is not the one served; there is more to copy than [`MOST_FILES`]; a file is not read or
/// written, after which the next run copies the rest.
pub(super) async fn run(dry_run: bool) -> anyhow::Result<()> {
    let lakehouse =
        R2ObjectStorage::from_config(R2ObjectStorageConfig::lakehouse_reader_from_env()?);
    let work = R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?).await?;
    let (mut lanes, mut unserved) = (Vec::new(), Vec::new());
    for lane in ByPnuLane::all()? {
        let list = by_pnu::manifest_key(lane)?;
        let Some(places) = places_of(&lakehouse, lane, list).await? else {
            unserved.push(lane.name());
            continue;
        };
        let here = files(&lakehouse, &places).await?;
        let there = files(&work, &places).await?;
        ensure!(
            !here.values().any(|(_, tag)| tag.contains('-')),
            "a file of {} was put in parts: its tag is not its MD5",
            lane.name()
        );
        lanes.push(Served {
            lane,
            list,
            places,
            here,
            there,
        });
    }
    let to_copy = compare(&lanes, &unserved)?;
    if dry_run {
        return Ok(());
    }
    ensure!(
        to_copy <= MOST_FILES,
        "{to_copy} files are more than a run copies: {MOST_FILES}"
    );
    for lists in [false, true] {
        let owed = lanes
            .iter()
            .flat_map(|served| {
                served
                    .compared()
                    .0
                    .into_iter()
                    .map(move |key| (served, key))
            })
            .filter(|(served, key)| (*key == served.list) == lists)
            .map(|(served, key)| (served.lane, key.to_owned()))
            .collect::<Vec<_>>();
        stream::iter(owed)
            .map(|(lane, key)| copy(&lakehouse, &work, lane, key))
            .buffer_unordered(AT_ONCE)
            .try_collect::<Vec<()>>()
            .await?;
    }
    for served in &mut lanes {
        served.there = files(&work, &served.places).await?;
    }
    let left = compare(&lanes, &unserved)?;
    ensure!(left == 0, "{left} files are still not in the work store");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(files: &[(&str, i64, &str)]) -> Files {
        files
            .iter()
            .map(|(key, size, tag)| ((*key).to_owned(), (*size, (*tag).to_owned())))
            .collect()
    }

    fn served(there: &[(&str, i64, &str)]) -> anyhow::Result<Served> {
        let lane = ByPnuLane::Parcel;
        Ok(Served {
            lane,
            list: by_pnu::manifest_key(lane)?,
            places: Vec::new(),
            here: held(&[("a", 1, "x"), ("b", 2, "y")]),
            there: held(there),
        })
    }

    #[test]
    fn only_a_file_of_the_same_size_and_tag_is_the_one_served() -> anyhow::Result<()> {
        assert_eq!(compare(&[served(&[])?], &[])?, 2);
        assert_eq!(compare(&[served(&[("a", 1, "x")])?], &[])?, 1);
        assert_eq!(
            compare(&[served(&[("a", 1, "x"), ("b", 2, "y")])?], &[])?,
            0
        );
        for other in [("a", 1, "z"), ("a", 3, "x"), ("c", 1, "x")] {
            let served = served(&[other])?;
            assert_eq!(served.compared().1, [other.0]);
            assert!(compare(&[served], &[]).is_err(), "{other:?}");
        }
        Ok(())
    }
}
