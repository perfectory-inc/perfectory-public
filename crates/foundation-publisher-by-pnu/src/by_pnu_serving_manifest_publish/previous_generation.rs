//! Rolling a pack lane back to its previous pack state.
//!
//! The rollback lever of a lane that serves section packs is the manifest the history holds for
//! its previous pack state, not the per-PNU objects (the pack bake does not refresh them): an older
//! generation of its packs, or, when the lane has never had one, the live generation without its
//! newest pack patches. A superseded generation and the manifests naming it are kept for a retention window
//! after its successor went live; past it the generation is deleted and the way back is a bake
//! from Gold, so a target whose packs are gone is refused here rather than served half.

use anyhow::{ensure, Context};

use crate::by_pnu_section_pack_manifest::{SectionPacksState, SectionState};
use crate::by_pnu_serving_manifest::ServedManifest;
use crate::by_pnu_serving_store::ByPnuServingStore;
use crate::r2_layout::by_pnu;

/// What `ROLLBACK_TO_PREVIOUS_PACK_STATE=true` stands for until the history is read.
pub const PREVIOUS_PACK_STATE: &str = "previous-pack-state";

/// Whether `back` is `live` without its newest pack patches: the same sections, fewer patches, the
/// live list's tail.
pub fn fewer_patches(back: &SectionPacksState, live: &SectionPacksState) -> bool {
    back.sections == live.sections
        && back.patches.len() < live.patches.len()
        && live.patches.ends_with(&back.patches)
}

/// Each section of `back` with the live generation of the same section.
fn beside_live<'a>(
    back: &'a SectionPacksState,
    live: &'a SectionPacksState,
) -> impl Iterator<Item = (&'a SectionState, Option<u64>)> {
    back.sections.iter().map(|section| {
        let same = live.sections.iter().find(|live| live.name == section.name);
        (section, same.map(|live| live.generation))
    })
}

/// Whether `back` names the same sections as `live`, each at its generation or an older one, and at
/// least one older: a step back to a previous pack generation. Packs of an earlier format may lack a
/// section the newer one added (the parcel lane's `places`).
pub fn older_generation(back: &SectionPacksState, live: &SectionPacksState) -> bool {
    (back.sections.len() == live.sections.len() || back.format_version < live.format_version)
        && beside_live(back, live)
            .all(|(back, live)| live.is_some_and(|live| back.generation <= live))
        && beside_live(back, live)
            .any(|(back, live)| live.is_some_and(|live| back.generation < live))
}

/// Refuses a step back to a generation that no longer holds every base pack it served.
///
/// # Errors
/// Returns an error when a section's older generation lost packs, or the listing fails.
pub async fn ensure_still_held(
    store: &ByPnuServingStore,
    back: &SectionPacksState,
    live: &SectionPacksState,
) -> anyhow::Result<()> {
    for (section, newer) in beside_live(back, live) {
        if Some(section.generation) == newer {
            continue;
        }
        let held = store
            .list_pack_keys(&section.name, section.generation, None)
            .await?
            .len() as u64;
        ensure!(
            held > 0 && held == section.pack_count,
            "section {} generation {} holds {held} of the {} packs it served: past the superseded \
             generation window it is deleted, and the way back is a bake from Gold",
            section.name,
            section.generation,
            section.pack_count
        );
    }
    Ok(())
}

/// The manifests of the lane's previous pack state, with the same object patches as the live one, the
/// first to be preferred: the newest the history holds of an older pack generation still held, then the
/// newest of the live generation without its newest pack patches.
///
/// # Errors
/// Returns an error when the live manifest serves no packs, or no such manifest is kept.
pub async fn previous_pack_state_keys(
    store: &ByPnuServingStore,
    served: &ServedManifest,
) -> anyhow::Result<Vec<String>> {
    let lane = store.lane();
    let live = served.section_packs.as_ref().context(
        "the live manifest serves no section packs, so it has no previous pack generation",
    )?;
    let mut keys = store
        .list_all(&by_pnu::manifest_history_prefix(lane)?)
        .await?
        .into_iter()
        .filter(|key| by_pnu::is_manifest_history_key(lane, key))
        .collect::<Vec<_>>();
    // History keys begin with their publish time (to the second): the newest sorts last. Two
    // publishes in one second sort by digest, so the state is chosen by what it holds, the closest to
    // the live one: the newest older generations with the most patches, else the most patches.
    keys.sort();
    let closeness = |back: &SectionPacksState| {
        (
            back.sections
                .iter()
                .map(|section| section.generation)
                .collect::<Vec<_>>(),
            back.patches.len(),
        )
    };
    let mut older: Option<((Vec<u64>, usize), String)> = None;
    let mut fewer: Option<((Vec<u64>, usize), String)> = None;
    for key in keys.into_iter().rev() {
        let Ok(target) = ServedManifest::parse(lane, &store.read_bytes(&key).await?) else {
            continue;
        };
        let Some(back) = target.section_packs.as_ref() else {
            continue;
        };
        if target.patches != served.patches {
            continue;
        }
        let rank = closeness(back);
        if older_generation(back, live)
            && older.as_ref().is_none_or(|(best, _)| rank > *best)
            && ensure_still_held(store, back, live).await.is_ok()
        {
            older = Some((rank, key));
        } else if fewer_patches(back, live) && fewer.as_ref().is_none_or(|(best, _)| rank > *best) {
            fewer = Some((rank, key));
        }
    }
    let found: Vec<String> = older.into_iter().chain(fewer).map(|(_, key)| key).collect();
    ensure!(
        !found.is_empty(),
        "the {} manifest history holds no previous pack state: no older pack generation still \
             kept and no state of the live generation before its newest patch; the \
             way back is a bake from Gold",
        lane.noun()
    );
    Ok(found)
}
