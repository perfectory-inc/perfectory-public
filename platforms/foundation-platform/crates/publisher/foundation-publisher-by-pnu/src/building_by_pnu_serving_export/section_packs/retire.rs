//! `retire-<lane>-superseded-pack-generations`: deletes the packs of every section
//! generation older than the newest one served, once that one has been live for the
//! contract's `superseded_generation_keep_days`. Until then the older generation is the rollback.
//!
//! A lane has a manifest for every edition of the parcels a door may read (`by_pnu_serving_store`), and
//! what any of them serves stays. The manifest of an edition nobody names any more goes first, so a
//! manifest that is there always has its packs.
//!
//! "Went live" is read from the manifests themselves: the earliest `published_at_utc` among the
//! live manifests and every replaced one in the manifest history that names the served generation.
//! A generation a manifest serves, or a newer one (a rollback serves an older generation while a
//! newer one waits), is never touched. Every key under a retired generation must be one of its
//! packs or its parts index; one that is not stops the run before anything is deleted.
//!
//! Without `<LANE>_PACK_RETIRE_EXECUTE=true` the command only says what it would delete.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use chrono::{DateTime, Duration, Utc};
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};

use crate::by_pnu_gateway_contract::{section_pack_policy, ByPnuLane};
use crate::by_pnu_serving_store::{local_root, ByPnuServingStore};
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::{by_pnu, by_pnu_packs};
use foundation_shared_kernel::settings;

const DELETE_CONCURRENCY: usize = 32;

/// What a manifest says that retirement needs: when it was published and which generation each
/// section served.
#[derive(Deserialize)]
struct Served {
    published_at_utc: String,
    #[serde(default)]
    section_packs: Option<ServedPacks>,
}

#[derive(Deserialize)]
struct ServedPacks {
    sections: Vec<ServedSection>,
}

#[derive(Deserialize)]
struct ServedSection {
    name: String,
    generation: u64,
}

impl Served {
    fn serves(&self, section: &str, generation: u64) -> bool {
        self.section_packs.as_ref().is_some_and(|packs| {
            packs
                .sections
                .iter()
                .any(|served| served.name == section && served.generation == generation)
        })
    }
}

/// One superseded section generation: deleted, or kept until its rollback window ends.
#[derive(Debug, Serialize)]
pub struct Superseded {
    pub section: String,
    pub generation: u64,
    pub superseded_by: u64,
    pub successor_live_since: DateTime<Utc>,
    /// `None` when the window has passed and the generation goes.
    pub kept_until: Option<DateTime<Utc>>,
    pub keys: Vec<String>,
}

/// What a run deletes, or would.
#[derive(Debug)]
pub struct Plan {
    /// The objects of editions nobody names any more.
    pub editions: Vec<String>,
    pub generations: Vec<Superseded>,
}

/// Runs the command for `lane`.
///
/// # Errors
/// Refuses an unreadable manifest or history, a key under a retired generation or edition that is not
/// one of its own, and a delete the store rejects.
pub async fn run(lane: ByPnuLane) -> anyhow::Result<()> {
    let env =
        |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
    let output = ProfileStoreConfig::parse(
        env("OUTPUT_STORAGE_DRIVER")?
            .unwrap_or_else(|| "local".to_owned())
            .as_str(),
        local_root(env("OUTPUT_ROOT")?),
    )?;
    let execute =
        env("PACK_RETIRE_EXECUTE")?.is_some_and(|value| value.eq_ignore_ascii_case("true"));
    let store = ByPnuServingStore::open(lane, &output)?;
    let plan = plan(&store, Utc::now()).await?;
    if execute {
        retire(&store, &plan).await?;
    }
    println!(
        "{}",
        serde_json::to_string(&serde_json::json!({
            "lane": lane.unit(),
            "executed": execute,
            "editions": plan.editions,
            "generations": plan.generations.iter().map(|one| serde_json::json!({
                "section": one.section,
                "generation": one.generation,
                "superseded_by": one.superseded_by,
                "successor_live_since": one.successor_live_since,
                "kept_until": one.kept_until,
                "objects": one.keys.len(),
            })).collect::<Vec<_>>(),
        }))?
    );
    Ok(())
}

/// The editions nobody names, and every section generation older than the newest one served that no
/// manifest serves, with what retiring it at `now` deletes.
///
/// # Errors
/// Refuses an unreadable manifest or history, and a key under a retired generation or edition that is
/// not one of its own.
pub async fn plan(store: &ByPnuServingStore, now: DateTime<Utc>) -> anyhow::Result<Plan> {
    let lane = store.lane();
    let editions = unnamed_editions(store).await?;
    let mut live: Vec<Served> = Vec::new();
    for key in store.kept_manifests().await? {
        if let Some(bytes) = store.read_optional_bytes(key).await? {
            live.push(
                serde_json::from_slice(&bytes)
                    .with_context(|| format!("{key} is not a manifest"))?,
            );
        }
    }
    let mut serving: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    for section in live
        .iter()
        .filter_map(|manifest| manifest.section_packs.as_ref())
        .flat_map(|packs| &packs.sections)
    {
        serving
            .entry(section.name.clone())
            .or_default()
            .insert(section.generation);
    }
    if serving.is_empty() {
        return Ok(Plan {
            editions,
            generations: Vec::new(),
        });
    }
    let mut served = Vec::new();
    for key in store
        .list_all(&by_pnu::manifest_history_prefix(lane)?)
        .await?
    {
        if by_pnu::is_manifest_history_key(lane, &key) {
            let replaced: Served = serde_json::from_slice(&store.read_bytes(&key).await?)
                .with_context(|| format!("{key} is not a manifest"))?;
            served.push(replaced);
        }
    }
    let keep = Duration::days(section_pack_policy()?.superseded_generation_keep_days);
    let mut superseded = Vec::new();
    for (section, named) in &serving {
        let newest = *named.last().context("a served section has a generation")?;
        let live_since = served
            .iter()
            .chain(&live)
            .filter(|manifest| manifest.serves(section, newest))
            .map(|manifest| {
                DateTime::parse_from_rfc3339(&manifest.published_at_utc)
                    .map(|at| at.with_timezone(&Utc))
                    .with_context(|| format!("{:?} is not a UTC time", manifest.published_at_utc))
            })
            .collect::<anyhow::Result<Vec<_>>>()?
            .into_iter()
            .min()
            .context("the live manifest names a generation no manifest published")?;
        let (generations, _) = store.list_pack_numbers(section).await?;
        for generation in generations
            .into_iter()
            .filter(|older| *older < newest && !named.contains(older))
        {
            let kept_until = (now < live_since + keep).then_some(live_since + keep);
            let keys = if kept_until.is_some() {
                Vec::new()
            } else {
                generation_keys(store, lane, section, generation).await?
            };
            superseded.push(Superseded {
                section: section.clone(),
                generation,
                superseded_by: newest,
                successor_live_since: live_since,
                kept_until,
                keys,
            });
        }
    }
    Ok(Plan {
        editions,
        generations: superseded,
    })
}

/// The objects of every edition whose manifest no door may read: the manifest and the state kept
/// before a change of it. Anything else there stops the retirement before anything is deleted.
async fn unnamed_editions(store: &ByPnuServingStore) -> anyhow::Result<Vec<String>> {
    let lane = store.lane();
    let kept = store.kept_manifests().await?;
    let prefix = by_pnu::editions_prefix(lane)?;
    let mut unnamed = Vec::new();
    for key in store.list_all(&prefix).await? {
        let manifest = key
            .rsplit_once('/')
            .map(|(folder, _)| format!("{folder}/manifest.json"))
            .filter(|manifest| by_pnu::is_manifest_key(lane, manifest))
            .with_context(|| format!("{key} is under no edition; nothing was deleted"))?;
        ensure!(
            key == manifest || key == by_pnu::manifest_before_change_key(lane, &manifest)?,
            "{key} is not an edition's; nothing was deleted"
        );
        if !kept.contains(&manifest) {
            unnamed.push(key);
        }
    }
    Ok(unnamed)
}

/// Every key under one section generation, each one of its packs (base or patch) or its parts
/// index: anything else there stops the retirement before anything is deleted.
async fn generation_keys(
    store: &ByPnuServingStore,
    lane: ByPnuLane,
    section: &str,
    generation: u64,
) -> anyhow::Result<Vec<String>> {
    let directory = by_pnu_packs::directory(lane, section, generation, None)?;
    let parts = by_pnu_packs::parts_index_key(lane, section, generation)?;
    let keys = store.list_all(&directory).await?;
    for key in &keys {
        ensure!(
            *key == parts
                || by_pnu_packs::parse_pack_key(lane, key).is_some_and(|parsed| {
                    parsed.section == section && parsed.generation == generation
                }),
            "{key} under {directory} is not a pack of {section} generation {generation}; nothing \
             was deleted"
        );
    }
    Ok(keys)
}

/// Deletes what `plan` found nobody reads, and past its window.
async fn retire(store: &ByPnuServingStore, plan: &Plan) -> anyhow::Result<()> {
    // Before any pack: a manifest never stands without one it names.
    for key in &plan.editions {
        store.delete(key).await?;
    }
    // Owned keys: a stream borrowing them would make the command's future not `Send`.
    let keys = plan
        .generations
        .iter()
        .filter(|one| one.kept_until.is_none())
        .flat_map(|one| one.keys.clone())
        .collect::<Vec<_>>();
    let results = stream::iter(keys)
        .map(|key| async move { store.delete(&key).await })
        .buffer_unordered(DELETE_CONCURRENCY)
        .collect::<Vec<_>>()
        .await;
    match results.into_iter().find_map(Result::err) {
        Some(first) => Err(first.context("a delete failed; rerun to finish the retirement")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use foundation_publisher_core::serving_edition::ServingEdition;

    use super::*;

    const LANE_NAME: &str = "parcel";
    const SECTION: &str = "documents";
    const UNIT: &str = "9999900000";

    fn lane() -> anyhow::Result<ByPnuLane> {
        ByPnuLane::all()?
            .into_iter()
            .find(|lane| lane.name() == LANE_NAME)
            .context("no parcel lane")
    }

    fn manifest(published: &str, generation: u64) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "published_at_utc": published,
            "section_packs": {"sections": [{"name": SECTION, "generation": generation}]},
        }))
        .unwrap_or_default()
    }

    fn put(root: &std::path::Path, key: &str, bytes: &[u8]) -> anyhow::Result<()> {
        let path = root.join(key);
        std::fs::create_dir_all(path.parent().context("no parent")?)?;
        std::fs::write(path, bytes)?;
        Ok(())
    }

    /// A served g2 that went live on 2026-01-10 over g1 (two history manifests), with g1's base,
    /// patch and parts index and g3 baked but not yet published.
    fn lane_root(label: &str) -> anyhow::Result<(std::path::PathBuf, ByPnuServingStore)> {
        let lane = lane()?;
        let root = std::env::temp_dir().join(format!(
            "foundation-platform-retire-{label}-{}",
            uuid::Uuid::now_v7()
        ));
        let history = by_pnu::manifest_history_prefix(lane)?;
        put(
            &root,
            by_pnu::manifest_key(lane)?,
            &manifest("2026-01-12T00:00:00Z", 2),
        )?;
        put(
            &root,
            &format!("{history}20260110T000000Z-{}.json", "a".repeat(64)),
            &manifest("2026-01-10T00:00:00Z", 2),
        )?;
        put(
            &root,
            &format!("{history}20260101T000000Z-{}.json", "b".repeat(64)),
            &manifest("2026-01-01T00:00:00Z", 1),
        )?;
        for (generation, patch) in [(1, None), (1, Some(1)), (2, None), (3, None)] {
            put(
                &root,
                &by_pnu_packs::pack_key(lane, SECTION, generation, patch, UNIT)?,
                b"pack",
            )?;
        }
        put(
            &root,
            &by_pnu_packs::parts_index_key(lane, SECTION, 1)?,
            b"{}",
        )?;
        let store =
            ByPnuServingStore::open(lane, &ProfileStoreConfig::Local { root: root.clone() })?;
        Ok((root, store))
    }

    /// The publisher binary boxes every command's future as `Send` (`main.rs`); a stream that
    /// borrows across an await breaks that only there, so it is held here too.
    #[test]
    fn the_command_future_is_send() -> anyhow::Result<()> {
        fn send<T: Send>(_: &T) {}
        let future = run(lane()?);
        send(&future);
        drop(future);
        Ok(())
    }

    fn at(text: &str) -> anyhow::Result<DateTime<Utc>> {
        Ok(DateTime::parse_from_rfc3339(text)?.with_timezone(&Utc))
    }

    #[tokio::test]
    async fn a_superseded_generation_is_kept_for_the_window_then_deleted_whole(
    ) -> anyhow::Result<()> {
        let (root, store) = lane_root("window")?;
        let lane = store.lane();
        let keep = section_pack_policy()?.superseded_generation_keep_days;
        let went_live = at("2026-01-10T00:00:00Z")?;

        // Inside the window: g1 is the rollback, nothing goes.
        let early = plan(
            &store,
            went_live + Duration::days(keep) - Duration::seconds(1),
        )
        .await?
        .generations;
        assert_eq!(early.len(), 1);
        assert_eq!((early[0].generation, early[0].superseded_by), (1, 2));
        assert_eq!(
            early[0].successor_live_since, went_live,
            "the first manifest naming g2"
        );
        assert!(early[0].kept_until.is_some() && early[0].keys.is_empty());

        // Past it: g1's base, its patch and its parts index go; g2 (served) and g3 (newer) stay.
        let late = plan(&store, went_live + Duration::days(keep)).await?;
        assert_eq!(late.generations[0].kept_until, None);
        assert_eq!(late.generations[0].keys.len(), 3);
        retire(&store, &late).await?;
        let left = store
            .list_all(&format!("{}/{SECTION}/", lane.section_packs()?.root))
            .await?;
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(left.iter().all(|key| !key.contains("/g1/")), "{left:?}");
        assert!(store.exists(by_pnu::manifest_key(lane)?).await?);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn a_foreign_key_under_a_superseded_generation_stops_everything() -> anyhow::Result<()> {
        let (root, store) = lane_root("foreign")?;
        let lane = store.lane();
        let directory = by_pnu_packs::directory(lane, SECTION, 1, None)?;
        put(&root, &format!("{directory}notes.txt"), b"not a pack")?;
        let refused = plan(&store, at("2027-01-01T00:00:00Z")?)
            .await
            .err()
            .context("a foreign key was planned for deletion")?;
        assert!(refused.to_string().contains("notes.txt"), "{refused:#}");
        assert_eq!(
            store.list_all(&directory).await?.len(),
            4,
            "nothing was deleted"
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn a_rollback_to_an_older_generation_never_deletes_the_newer_one() -> anyhow::Result<()> {
        let (root, store) = lane_root("rollback")?;
        let lane = store.lane();
        put(
            &root,
            by_pnu::manifest_key(lane)?,
            &manifest("2026-02-01T00:00:00Z", 1),
        )?;
        let planned = plan(&store, at("2027-01-01T00:00:00Z")?).await?.generations;
        assert!(
            planned.is_empty(),
            "nothing is older than the served g1: {planned:?}"
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    /// The next edition serves g3 and the one in service g2: neither goes, and g1 does. An edition
    /// the file names no more goes with what was kept beside it, and its g1 is no reason to keep one.
    #[tokio::test]
    async fn what_any_named_edition_serves_stays_and_an_unnamed_one_goes() -> anyhow::Result<()> {
        let (root, store) = lane_root("editions")?;
        let lane = store.lane();
        let (next, unnamed) = (
            by_pnu::edition_manifest_key(lane, 33)?,
            by_pnu::edition_manifest_key(lane, 32)?,
        );
        let beside = by_pnu::manifest_before_change_key(lane, &unnamed)?;
        put(&root, &next, &manifest("2026-03-01T00:00:00Z", 3))?;
        put(&root, &unnamed, &manifest("2026-02-01T00:00:00Z", 1))?;
        put(&root, &beside, &manifest("2026-02-01T00:00:00Z", 1))?;
        let file = ServingEdition::parse(
            br#"{"schema_version": 1, "edition": "209912-31", "files": {}, "switched_at_utc": "",
                "next": null, "previous": null}"#,
        )?;
        let store = store.of_edition(&next, &file)?;

        let planned = plan(&store, at("2027-01-01T00:00:00Z")?).await?;
        let editions: BTreeSet<_> = planned.editions.iter().cloned().collect();
        assert_eq!(editions, BTreeSet::from([beside, unnamed]));
        let gone: Vec<_> = planned
            .generations
            .iter()
            .map(|one| (one.generation, one.superseded_by))
            .collect();
        assert_eq!(gone, [(1, 3)], "g2 is what the edition in service serves");
        retire(&store, &planned).await?;
        assert!(store.exists(&next).await? && store.exists(by_pnu::manifest_key(lane)?).await?);
        assert!(plan(&store, at("2027-01-01T00:00:00Z")?)
            .await?
            .editions
            .is_empty());

        put(
            &root,
            &format!("{}notes.txt", by_pnu::editions_prefix(lane)?),
            b"no manifest",
        )?;
        assert!(plan(&store, at("2027-01-01T00:00:00Z")?).await.is_err());
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
