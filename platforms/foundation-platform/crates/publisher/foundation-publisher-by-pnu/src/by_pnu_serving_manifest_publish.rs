//! A by-PNU lane's manifest: the write every publish of it shares, and the way back.
//!
//! The manifest is the lane's one mutable object. `publish-<lane>-by-pnu-section-packs`
//! (`section_packs::publish`) moves it forward; `rollback-<lane>-by-pnu-section-packs` ([`run`]) moves
//! it back, and is a person's command for an incident: no lane or schedule runs it (how to run it:
//! `services/foundation-by-pnu-gateway/README.md`).
//!
//! A rollback publishes a manifest the lane's history holds, accepted only when it is the live
//! manifest's packs a step back (a previous generation still kept, or the live one without its newest
//! patches) or the live manifest minus its newest object patches.
//! `ROLLBACK_TO_PREVIOUS_PACK_STATE=true` finds the previous pack state,
//! `ROLLBACK_TO_MANIFEST_KEY` names one. The manifest it writes holds the lane ([`Hold`]): no bake
//! publishes over it until `ROLLBACK_RELEASE=true` takes the hold off, so a changed Gold cannot bring
//! back what was rolled back. With `ROLLBACK_DRY_RUN=true` the rollback is checked and
//! nothing written. Either way one line says what is served and what it goes back to ([`served_state`]).
//!
//! Every write first stores the manifest it replaces, create-only, under the lane's manifest
//! history, so the bucket keeps every state it served. The manifest write is a compare-and-swap over
//! the version read at the start: two writers that read the same manifest cannot both move it, and the
//! one that loses is refused, naming the conflict, with nothing written.

use anyhow::{ensure, Context};
use chrono::{DateTime, SecondsFormat, Utc};
use foundation_shared_kernel::settings;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::building_by_pnu_serving_export::building_document::{
    BUILDING_DOCUMENT_SCHEMA_EXPANDS, BUILDING_DOCUMENT_SCHEMA_VERSION,
};
use crate::building_by_pnu_serving_export::section_packs::numbers;
use crate::by_pnu_gateway_contract::{by_pnu_serving_patch_policy, ByPnuLane};
use crate::by_pnu_section_pack_manifest::SectionPacksState;
use crate::by_pnu_serving_manifest::{Hold, ServedManifest, ServingManifest, StoredManifest};
use crate::by_pnu_serving_pins::{self as pins, SnapshotPins};
use crate::by_pnu_serving_store::{local_root, ByPnuServingStore, ManifestMoved};
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::parcel_by_pnu_serving_export::parcel_document::{
    PARCEL_DOCUMENT_SCHEMA_EXPANDS, PARCEL_DOCUMENT_SCHEMA_REVISION, PARCEL_DOCUMENT_SCHEMA_VERSION,
};
use crate::r2_layout::by_pnu;

const GATEWAY_PROBE_TIMEOUT_SECONDS: u64 = 15;
/// What `ROLLBACK_RELEASE=true` stands for: the live manifest without its hold.
pub const RELEASE: &str = "release";

/// The document schema the lane's export bakes now.
pub fn document_schema_version(lane: ByPnuLane) -> &'static str {
    match lane {
        ByPnuLane::Parcel => PARCEL_DOCUMENT_SCHEMA_VERSION,
        ByPnuLane::Building => BUILDING_DOCUMENT_SCHEMA_VERSION,
        ByPnuLane::Pack(lane) => &lane.document_schema_version,
    }
}

/// The schema registry revision the lane's export bakes now: its registered
/// subject's current revision, `None` for a lane the registry does not list. Two revisions of one
/// major share one `schema_version` string, so the name alone cannot say the documents moved.
pub fn document_schema_revision(lane: ByPnuLane) -> Option<u32> {
    match lane {
        ByPnuLane::Parcel => PARCEL_DOCUMENT_SCHEMA_REVISION,
        ByPnuLane::Building => None,
        ByPnuLane::Pack(lane) => lane.document_schema_revision,
    }
}

/// The document schemas a served state of the lane may hold and this release still serves and
/// patches over: the one the export bakes, then the earlier versions it only adds
/// optional fields to (expand/contract). A document of an earlier one stays served as it is until
/// the next whole generation re-renders every document under the newest.
pub fn readable_document_schema_versions(lane: ByPnuLane) -> Vec<&'static str> {
    let expands: Vec<&'static str> = match lane {
        ByPnuLane::Parcel => PARCEL_DOCUMENT_SCHEMA_EXPANDS.to_vec(),
        ByPnuLane::Building => BUILDING_DOCUMENT_SCHEMA_EXPANDS.to_vec(),
        ByPnuLane::Pack(lane) => lane
            .document_schema_expands
            .iter()
            .map(String::as_str)
            .collect(),
    };
    std::iter::once(document_schema_version(lane))
        .chain(expands)
        .collect()
}

/// The lane's Gold table ([`ByPnuLane::gold`]).
pub fn gold_table(lane: ByPnuLane) -> lakehouse_domain::TableName {
    lane.gold().table_name
}

/// Rolls the lane's manifest back, or with `ROLLBACK_DRY_RUN=true` only says what that would change.
///
/// # Errors
/// Refuses on any failed gate; the manifest is then unchanged.
pub async fn run(lane: ByPnuLane) -> anyhow::Result<()> {
    let config = RollbackConfig::from_env(lane)?;
    let store = ByPnuServingStore::open(lane, &config.output)?;
    let served = read_existing(&store).await?;
    let (key, manifest) = if config.dry_run {
        check_rollback(&config, &store).await?
    } else {
        (config.target.clone(), roll_back(&config, &store).await?)
    };
    println!(
        "{}",
        serde_json::json!({"rollback": lane.name(), "dry_run": config.dry_run, "rollback_to": key,
                           "served": served_state(&served.bytes)?, "back": served_state(&manifest.restored_bytes()?)?})
    );
    Ok(())
}

/// What a manifest serves, short enough for one log line: each section's generation, the pack
/// patches, the documents and the Gold snapshot they reflect. The manifest itself lists every unit.
fn served_state(manifest: &[u8]) -> anyhow::Result<serde_json::Value> {
    let manifest: serde_json::Value = serde_json::from_slice(manifest)?;
    let packs = &manifest["section_packs"];
    let generations: serde_json::Map<_, _> = packs["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|section| {
            Some((
                section["name"].as_str()?.to_owned(),
                section["generation"].clone(),
            ))
        })
        .collect();
    Ok(serde_json::json!({
        "published_at_utc": manifest["published_at_utc"],
        "generations": generations,
        "pack_format": packs["format_version"],
        "patches": packs["patches"].as_array().map_or(0, Vec::len),
        "newest_patch": packs["patches"][0]["patch"],
        "documents": packs["document_count"],
        "gold_snapshot": packs["reflected_gold_iceberg_snapshot_id"],
        "hold": manifest["hold"],
    }))
}

#[derive(Clone, Debug)]
pub struct RollbackConfig {
    pub output: ProfileStoreConfig,
    /// The history key to serve again, [`previous_generation::PREVIOUS_PACK_STATE`] or [`RELEASE`].
    pub target: String,
    /// Why, as the hold says it.
    pub reason: String,
    /// Checked and printed, never written.
    pub dry_run: bool,
    /// The lane's public gateway, asked before the packs step back to another format or documents.
    pub gateway_base_url: String,
}

impl RollbackConfig {
    fn from_env(lane: ByPnuLane) -> anyhow::Result<Self> {
        let env =
            |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
        let flag = |name: &str| -> anyhow::Result<bool> {
            Ok(env(name)?.is_some_and(|value| value.eq_ignore_ascii_case("true")))
        };
        ensure!(
            flag("CONFIRM_PUBLISH")?,
            "{} must be true",
            lane.env("CONFIRM_PUBLISH")
        );
        let named = env("ROLLBACK_TO_MANIFEST_KEY")?;
        let previous = flag("ROLLBACK_TO_PREVIOUS_PACK_STATE")?;
        let release = flag("ROLLBACK_RELEASE")?;
        let target = match (named, previous, release) {
            (Some(key), false, false) => key,
            (None, true, false) => previous_generation::PREVIOUS_PACK_STATE.to_owned(),
            (None, false, true) => RELEASE.to_owned(),
            _ => anyhow::bail!(
                "state one of {}, {}=true or {}=true",
                lane.env("ROLLBACK_TO_MANIFEST_KEY"),
                lane.env("ROLLBACK_TO_PREVIOUS_PACK_STATE"),
                lane.env("ROLLBACK_RELEASE")
            ),
        };
        Ok(Self {
            output: ProfileStoreConfig::parse(
                env("OUTPUT_STORAGE_DRIVER")?
                    .unwrap_or_else(|| "local".to_owned())
                    .as_str(),
                local_root(env("OUTPUT_ROOT")?),
            )
            .with_context(|| {
                format!(
                    "{}/{}",
                    lane.env("OUTPUT_STORAGE_DRIVER"),
                    lane.env("OUTPUT_ROOT")
                )
            })?,
            target,
            reason: env("ROLLBACK_REASON")?
                .with_context(|| format!("{} is required", lane.env("ROLLBACK_REASON")))?,
            dry_run: flag("ROLLBACK_DRY_RUN")?,
            gateway_base_url: format!("https://{}", lane.policy()?.public_hostname),
        })
    }
}

/// Serves again what `config` names, after every gate.
///
/// # Errors
/// Refuses on any failed gate; the manifest is then unchanged.
pub async fn roll_back(
    config: &RollbackConfig,
    store: &ByPnuServingStore,
) -> anyhow::Result<ServingManifest> {
    let lane = store.lane();
    let existing = read_existing(store).await?;
    let (_, mut manifest) = resolve(config, store, &existing.manifest).await?;
    // Pin the snapshot the next change set is computed against before anyone relies on it, and
    // release the older pins only once this manifest is live. A rollback is the way back from a bad
    // publish; an unpinnable snapshot (already expired) must not block it. The older pins then stay,
    // and the next bake re-bases if it must.
    let snapshot_pins = SnapshotPins::for_output(&config.output).await?;
    let pinned = match pins::pin(
        &snapshot_pins,
        lane,
        gold_table(lane),
        reflected(&manifest),
        &manifest.published_at_utc,
    )
    .await
    {
        Ok(tag) => Some(tag),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "rolling back without pinning its reflected snapshot");
            None
        }
    };
    match &mut manifest.section_packs {
        Some(packs) => packs.reflected_gold_snapshot_tag.clone_from(&pinned),
        None => manifest.reflected_gold_snapshot_tag.clone_from(&pinned),
    }
    if let Err(error) = numbers::pin(
        &snapshot_pins,
        lane,
        &manifest.reflected_gold_iceberg_snapshot_id,
        &manifest.published_at_utc,
    )
    .await
    {
        tracing::warn!(error = %format!("{error:#}"), "rolling back without pinning its numbers");
    }
    let body = manifest.restored_bytes()?;
    if let Err(error) = commit(store, Some(&existing), &body).await {
        if !settle_failed_write(
            store,
            &snapshot_pins,
            (reflected(&manifest), pinned.as_deref()),
            &body,
            &error,
        )
        .await
        {
            return Err(error);
        }
        tracing::warn!(error = %format!("{error:#}"), "the manifest write reported a failure but the manifest it wrote is live");
    }
    if pinned.is_some() {
        release_behind_live(store, &snapshot_pins).await;
    }
    Ok(manifest)
}

/// The snapshot the lane's next change set is computed against: the packs', else the objects'.
fn reflected(manifest: &ServingManifest) -> &str {
    manifest
        .section_packs
        .as_ref()
        .map_or(&manifest.reflected_gold_iceberg_snapshot_id, |packs| {
            &packs.reflected_gold_iceberg_snapshot_id
        })
}

/// After a failed manifest write: whether the manifest it wrote is live after all (its answer was
/// lost after the store accepted it). The new pin is released only when the write lost its
/// compare-and-swap and the live manifest does not reflect the pinned snapshot; anything less
/// certain keeps it, which only keeps a snapshot alive until the next publish.
async fn settle_failed_write(
    store: &ByPnuServingStore,
    snapshot_pins: &SnapshotPins,
    (snapshot, tag): (&str, Option<&str>),
    body: &[u8],
    error: &anyhow::Error,
) -> bool {
    let live = match store.read_manifest().await {
        Ok((bytes, _)) => bytes,
        Err(read) => {
            tracing::warn!(error = %format!("{read:#}"), "the manifest cannot be read after a failed write; the new pin stays until the next publish");
            return false;
        }
    };
    if live == body {
        return true;
    }
    let Some(tag) = tag else {
        return false;
    };
    let reflects_this_snapshot = ServedManifest::parse(store.lane(), &live).is_ok_and(|live| {
        live.section_packs
            .as_ref()
            .map_or(&live.reflected_gold_iceberg_snapshot_id, |packs| {
                &packs.reflected_gold_iceberg_snapshot_id
            })
            == snapshot
    });
    if error.downcast_ref::<ManifestMoved>().is_none() || reflects_this_snapshot {
        tracing::warn!(tag = %tag, "the manifest write failed without a confirmed lost compare-and-swap, or the live manifest reflects the same snapshot; the new pin stays until the next publish");
        return false;
    }
    let released = match pins::parse_snapshot(snapshot) {
        Ok(snapshot) => {
            snapshot_pins
                .remove(gold_table(store.lane()), tag, snapshot)
                .await
        }
        Err(parse) => Err(parse),
    };
    if let Err(release) = released {
        tracing::warn!(tag = %tag, error = %format!("{release:#}"), "the unused pin stays until the next publish");
    }
    false
}

/// Releases the lane's pins older than any its manifests name, read now: when another publish moved
/// this one since it was written, its pin is the one kept, and each edition's next change set starts
/// from its own.
pub async fn release_behind_live(store: &ByPnuServingStore, snapshot_pins: &SnapshotPins) {
    let lane = store.lane();
    let live_tag = match oldest_tag_kept(store).await {
        Ok(tag) => tag,
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "a live manifest cannot be read; older pins stay until the next publish");
            return;
        }
    };
    let Some(live_tag) = live_tag else {
        tracing::warn!("a live manifest names no pin; older pins stay until the next publish");
        return;
    };
    let numbers = numbers::table(lane).ok().flatten();
    for table in [
        Some(gold_table(lane)),
        numbers.map(|table| table.table_name),
    ]
    .into_iter()
    .flatten()
    {
        let released = pins::release_older(snapshot_pins, lane, table, &live_tag).await;
        tracing::info!(tag = %live_tag, table = table.as_str(), released = ?released, "the live manifest's snapshot is pinned");
        let bakes = pins::release_bake_pins(snapshot_pins, lane, table).await;
        tracing::info!(table = table.as_str(), released = ?bakes, "the lane's bake pins are released");
    }
}

/// The oldest pin of every manifest a door may read; none when one of them names none.
async fn oldest_tag_kept(store: &ByPnuServingStore) -> anyhow::Result<Option<String>> {
    let lane = store.lane();
    let mut oldest: Option<String> = None;
    for key in store.kept_manifests().await? {
        let Some(bytes) = store.read_optional_bytes(key).await? else {
            continue;
        };
        let Some(tag) = oldest_live_tag(lane, &ServedManifest::parse(lane, &bytes)?) else {
            return Ok(None);
        };
        oldest = oldest
            .into_iter()
            .chain([tag])
            .min_by_key(|tag| pins::tag_order(lane, tag));
    }
    Ok(oldest)
}

/// The oldest pin the live manifest names: the object lane's and the pack lane's reflected
/// snapshots are both pinned while both are named, so release stops below the older of them.
pub fn oldest_live_tag(lane: ByPnuLane, live: &ServedManifest) -> Option<String> {
    [
        live.reflected_gold_snapshot_tag.as_ref(),
        live.section_packs
            .as_ref()
            .and_then(|packs| packs.reflected_gold_snapshot_tag.as_ref()),
    ]
    .into_iter()
    .flatten()
    .min_by_key(|tag| pins::tag_order(lane, tag))
    .cloned()
}

async fn read_existing(store: &ByPnuServingStore) -> anyhow::Result<StoredManifest> {
    let (bytes, version) = store
        .read_manifest()
        .await
        .context("a rollback needs a live serving manifest to roll back")?;
    let manifest = ServedManifest::parse(store.lane(), &bytes)
        .context("the existing serving manifest cannot be read; refusing to replace it")?;
    Ok(StoredManifest {
        manifest,
        bytes,
        version,
    })
}

/// Stores the replaced manifest in the history, then writes the new one over exactly the version
/// read at the start (or, on a lane's or an edition's first publication, only where none exists).
pub async fn commit(
    store: &ByPnuServingStore,
    existing: Option<&StoredManifest>,
    body: &[u8],
) -> anyhow::Result<()> {
    let lane = store.lane();
    if let Some(existing) = existing {
        let published = DateTime::parse_from_rfc3339(&existing.manifest.published_at_utc)
            .with_context(|| {
                format!(
                    "the live manifest's published_at_utc {:?} is not RFC 3339; its history key \
                     cannot be named",
                    existing.manifest.published_at_utc
                )
            })?
            .with_timezone(&Utc)
            .format("%Y%m%dT%H%M%SZ")
            .to_string();
        let checksum = format!("{:x}", Sha256::digest(&existing.bytes));
        let key = by_pnu::manifest_history_key(lane, &published, &checksum)?;
        store
            .write_manifest_history(&key, &existing.bytes, &checksum)
            .await?;
        tracing::info!(history_key = %key, "replaced manifest stored in the history");
    }
    let checksum = format!("{:x}", Sha256::digest(body));
    store
        .write_manifest(
            store.manifest().await?,
            body,
            &checksum,
            existing.and_then(|stored| stored.version.as_deref()),
        )
        .await
}

/// Before a publish that changes the pack format or the document schema: keeps the state it replaces
/// under one more key, which a Worker that does not read the change serves until the one that does is
/// deployed. The publish goes first, and the Worker's deploy is refused until every lane it serves is
/// readable (by-pnu-edge-probe.py).
///
/// A rollback keeps nothing here: the state it replaces is the one it takes away, and a Worker deployed
/// while the lane is held would serve it again.
pub async fn keep_before_change(
    store: &ByPnuServingStore,
    existing: &StoredManifest,
    body: &[u8],
) -> anyhow::Result<()> {
    let written_as = |manifest: &ServedManifest| {
        manifest.section_packs.as_ref().map(|packs| {
            (
                packs.format_version,
                packs.newest_document_schema_version().to_owned(),
            )
        })
    };
    let replaced = written_as(&existing.manifest);
    if replaced.is_some() && written_as(&ServedManifest::parse(store.lane(), body)?) != replaced {
        let checksum = format!("{:x}", Sha256::digest(&existing.bytes));
        store
            .write_manifest_before_change(&existing.bytes, &checksum)
            .await?;
        tracing::info!(?replaced, "last state before the change kept");
    }
    Ok(())
}

/// The rollback `config` names, checked against the live manifest and not written: the history key
/// it resolved to and the manifest it would publish.
///
/// # Errors
/// Refuses as the rollback itself would.
pub async fn check_rollback(
    config: &RollbackConfig,
    store: &ByPnuServingStore,
) -> anyhow::Result<(String, ServingManifest)> {
    let existing = read_existing(store).await?;
    resolve(config, store, &existing.manifest).await
}

/// The history key and the manifest a rollback writes, after every gate. The previous pack state is
/// the first of its candidates the gateway reads: past a format change that is the older generation
/// under the old Worker, and the live generation without its newest patches under the new one.
async fn resolve(
    config: &RollbackConfig,
    store: &ByPnuServingStore,
    served: &ServedManifest,
) -> anyhow::Result<(String, ServingManifest)> {
    if config.target == RELEASE {
        return Ok((RELEASE.to_owned(), released(served)?));
    }
    let keys = if config.target == previous_generation::PREVIOUS_PACK_STATE {
        previous_generation::previous_pack_state_keys(store, served).await?
    } else {
        vec![config.target.clone()]
    };
    let mut refused = None;
    for key in keys {
        match step_back(config, store, &key, served).await {
            Ok(manifest) => return Ok((key, manifest)),
            Err(error) => {
                tracing::warn!(%key, error = %format!("{error:#}"), "not a way back");
                refused.get_or_insert(error);
            }
        }
    }
    Err(refused.context("the rollback names no state")?)
}

/// The manifest that serves `key`'s state again, holding the lane. Packs of another format or other
/// documents than the live ones go back only to a gateway that reads them: one that does not would
/// answer from the state before the change, or not at all.
async fn step_back(
    config: &RollbackConfig,
    store: &ByPnuServingStore,
    key: &str,
    served: &ServedManifest,
) -> anyhow::Result<ServingManifest> {
    let mut manifest = rollback(store, key, served).await?;
    if let (Some(back), Some(live)) = (&manifest.section_packs, &served.section_packs) {
        if back.format_version != live.format_version
            || back.served_document_schema_versions() != live.served_document_schema_versions()
        {
            require_gateway_reads_packs(store.lane(), &config.gateway_base_url, back).await?;
        }
    }
    manifest.hold = Some(Hold {
        reason: config.reason.clone(),
        since: manifest.published_at_utc.clone(),
    });
    Ok(manifest)
}

/// The live manifest without its hold.
fn released(served: &ServedManifest) -> anyhow::Result<ServingManifest> {
    ensure!(
        served.hold.is_some(),
        "the live manifest holds nothing: there is no rollback to release"
    );
    let live = served.clone();
    Ok(ServingManifest {
        schema_version: by_pnu_serving_patch_policy()?.manifest_schema_version,
        unit: live.unit,
        base_generation: live.base_generation,
        base_object_count: live.base_object_count,
        document_schema_version: live.document_schema_version,
        gold_table: live.gold_table,
        gold_iceberg_snapshot_id: live.gold_iceberg_snapshot_id,
        reflected_gold_iceberg_snapshot_id: live.reflected_gold_iceberg_snapshot_id,
        pnu_prefix_length: live.pnu_prefix_length,
        patches: live.patches,
        object_count: live.object_count,
        published_at_utc: now(),
        verified_rebase: None,
        reflected_gold_snapshot_tag: live.reflected_gold_snapshot_tag,
        section_packs: live.section_packs,
        hold: None,
    })
}

/// The live manifest minus its newest patches, or a step back to its previous pack generation,
/// as the history stored it.
pub async fn rollback(
    store: &ByPnuServingStore,
    history_key: &str,
    served: &ServedManifest,
) -> anyhow::Result<ServingManifest> {
    let lane = store.lane();
    ensure!(
        by_pnu::is_manifest_history_key(lane, history_key),
        "{history_key} is not a {} manifest history key",
        lane.noun()
    );
    let target = ServedManifest::parse(lane, &store.read_bytes(history_key).await?)
        .with_context(|| format!("{history_key} does not hold a readable manifest"))?;
    ensure!(
        target.base_generation == served.base_generation,
        "{history_key} serves generation {} but the live manifest serves {}; a rollback drops \
         patches of the live base, it does not change the base",
        target.base_generation,
        served.base_generation
    );
    // A pack-only lane's Worker reads no objects: a state from before its packs
    // would be an outage, and its objects hold older documents. Its lever is the previous pack state.
    ensure!(
        target.section_packs.is_some() || served.section_packs.is_none() || !lane.policy()?.pack_only,
        "{history_key} serves no section packs, and the {} lane is pack_only: it rolls back to its \
         previous pack state, never to its per-PNU objects",
        lane.noun()
    );
    // A rollback undoes the newest object patches or the newest pack state, one at a time; the
    // other part must be what the live manifest serves.
    let objects_rolled_back = target.patches.len() < served.patches.len()
        && served.patches.ends_with(&target.patches)
        && target.section_packs == served.section_packs;
    let packs_rolled_back = target.patches == served.patches
        && match (&target.section_packs, &served.section_packs) {
            (None, Some(_)) => true,
            (Some(back), Some(live)) => {
                (back.sections == live.sections
                    && back.patches.len() < live.patches.len()
                    && live.patches.ends_with(&back.patches))
                    || previous_generation::older_generation(back, live)
            }
            _ => false,
        };
    if let (Some(back), Some(live)) = (&target.section_packs, &served.section_packs) {
        if previous_generation::older_generation(back, live) {
            previous_generation::ensure_still_held(store, back, live).await?;
        }
    }
    ensure!(
        objects_rolled_back || packs_rolled_back,
        "{history_key}'s patches are not the live patch list minus its newest entries, and its \
         section packs are not the live packs minus their newest patches or none"
    );
    let policy = by_pnu_serving_patch_policy()?;
    // A target with patches keeps the prefix length they are listed by; the write then holds it
    // to the contract as it is now.
    let pnu_prefix_length = if target.patches.is_empty() {
        policy.pnu_prefix_length
    } else {
        target.pnu_prefix_length
    };
    Ok(ServingManifest {
        schema_version: policy.manifest_schema_version,
        unit: target.unit,
        base_generation: target.base_generation,
        base_object_count: target.base_object_count,
        document_schema_version: target.document_schema_version,
        gold_table: target.gold_table,
        gold_iceberg_snapshot_id: target.gold_iceberg_snapshot_id,
        reflected_gold_iceberg_snapshot_id: target.reflected_gold_iceberg_snapshot_id,
        pnu_prefix_length,
        patches: target.patches,
        object_count: target.object_count,
        published_at_utc: now(),
        verified_rebase: None,
        reflected_gold_snapshot_tag: None,
        section_packs: target.section_packs,
        hold: None,
    })
}

#[derive(Deserialize)]
struct GatewayCapabilities {
    unit: String,
    manifest_schema_versions: Vec<u32>,
    /// The pack formats the gateway reads; a gateway built before it named them says none.
    #[serde(default)]
    pack_format_versions: Vec<u16>,
    /// The document schemas the gateway reads of the lane: `null` for a lane the schema registry does not
    /// list, whose documents it holds to none; absent from a gateway built before it named them.
    #[serde(default, deserialize_with = "stated")]
    document_schema_versions: Option<Option<Vec<String>>>,
}

/// A field that is there, `null` or not.
fn stated<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<Vec<String>>>, D::Error> {
    Deserialize::deserialize(deserializer).map(Some)
}

/// Refuses unless the lane's public gateway says it reads `packs`: their format and
/// every document schema they serve.
async fn require_gateway_reads_packs(
    lane: ByPnuLane,
    gateway_base_url: &str,
    packs: &SectionPacksState,
) -> anyhow::Result<()> {
    let format_version = packs.format_version;
    let documents = packs.served_document_schema_versions();
    gateway_capabilities(
        lane,
        gateway_base_url,
        |why| {
            format!(
                "{why}; it would not serve packs of format {format_version} with {documents:?} \
                 documents — deploy the gateway that reads them first"
            )
        },
        |capabilities| {
            let read = &capabilities.document_schema_versions;
            let documents_read = read.as_ref().is_some_and(|read| {
                read.as_ref().is_none_or(|read| {
                    documents
                        .iter()
                        .all(|named| read.iter().any(|one| one == named))
                })
            });
            (capabilities.unit != lane.unit()
                || !capabilities.pack_format_versions.contains(&format_version)
                || !documents_read)
                .then(|| {
                    format!(
                        "reads {} packs of formats {:?} with {read:?} documents",
                        capabilities.unit, capabilities.pack_format_versions
                    )
                })
        },
    )
    .await
    .map(drop)
}

/// Refuses unless the lane's public gateway says it reads manifest `schema_version`.
pub async fn require_gateway_reads(
    lane: ByPnuLane,
    gateway_base_url: &str,
    schema_version: u32,
) -> anyhow::Result<()> {
    gateway_capabilities(
        lane,
        gateway_base_url,
        |why| {
            format!(
                "{why}; a v{schema_version} manifest would turn every request into a 503 — deploy \
                 the gateway first"
            )
        },
        |capabilities| {
            (capabilities.unit != lane.unit()
                || !capabilities
                    .manifest_schema_versions
                    .contains(&schema_version))
            .then(|| {
                format!(
                    "reads {} manifests {:?}",
                    capabilities.unit, capabilities.manifest_schema_versions
                )
            })
        },
    )
    .await
    .map(drop)
}

/// The lane's public gateway's capabilities answer, refused when `refused` says why; `refusal`
/// words the error.
async fn gateway_capabilities(
    lane: ByPnuLane,
    gateway_base_url: &str,
    refusal: impl Fn(String) -> String,
    refused: impl Fn(&GatewayCapabilities) -> Option<String>,
) -> anyhow::Result<GatewayCapabilities> {
    let url = format!(
        "{}{}",
        gateway_base_url.trim_end_matches('/'),
        lane.policy()?.request_path.capabilities
    );
    let refuse = |why: String| {
        anyhow::anyhow!(
            "{}",
            refusal(format!("the {} gateway at {url} {why}", lane.unit()))
        )
    };
    let response = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(
            GATEWAY_PROBE_TIMEOUT_SECONDS,
        ))
        .build()?
        .get(&url)
        .send()
        .await
        .map_err(|error| refuse(format!("could not be asked ({error})")))?;
    if !response.status().is_success() {
        return Err(refuse(format!("answered {}", response.status())));
    }
    let capabilities: GatewayCapabilities = response.json().await.map_err(|error| {
        refuse(format!(
            "answered something other than its capabilities ({error})"
        ))
    })?;
    if let Some(why) = refused(&capabilities) {
        return Err(refuse(why));
    }
    Ok(capabilities)
}

pub fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub mod previous_generation;

#[cfg(test)]
mod tests;
