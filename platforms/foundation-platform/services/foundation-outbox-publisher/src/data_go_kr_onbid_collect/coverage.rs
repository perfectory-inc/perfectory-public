//! Which open 공매 items are owed a 물건상세 and when an item counts as complete.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde_json::Value as JsonValue;

use super::{Endpoint, ItemKey, ItemMark, Listed, State, KST_HOURS};

/// 14 KST digits (`yyyyMMddHHmmss`) of a provider date-time (`yyyyMMddHHmm` or with seconds).
pub(crate) fn kst14(value: &JsonValue) -> Option<String> {
    let text = match value {
        JsonValue::String(text) => text.trim().to_owned(),
        JsonValue::Number(number) => number.to_string(),
        _ => return None,
    };
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    match text.len() {
        12 => Some(format!("{text}00")),
        14 => Some(text),
        _ => None,
    }
}

/// An instant as 14 KST digits, comparable with [`kst14`].
pub(crate) fn kst14_of(at: DateTime<Utc>) -> String {
    (at + chrono::Duration::hours(KST_HOURS))
        .format("%Y%m%d%H%M%S")
        .to_string()
}

/// What the item detail needs of one list row: its bid end and the digest of its refresh fields.
pub(crate) fn listed_of(endpoint: &Endpoint, item: &JsonValue) -> Listed {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    for field in &endpoint.refresh_on_list_fields {
        hasher.update(field.as_bytes());
        hasher.update([0]);
        hasher.update(item[field].to_string().as_bytes());
        hasher.update([0]);
    }
    let digest = hasher.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Listed {
        bid_ends_kst: endpoint
            .bid_end_field
            .as_ref()
            .and_then(|field| kst14(&item[field])),
        digest,
    }
}

/// One open item whose detail is owed, asked through one of its rounds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Owed {
    /// The round asked: the item's earliest-closing round whose bid has not ended.
    pub(crate) key: ItemKey,
    /// The list digests its rounds show now; kept on the item's mark once its media landed.
    pub(crate) seen: BTreeSet<String>,
    /// It was complete, and a round now shows a digest it was not complete at.
    pub(crate) refresh: bool,
}

/// Folds the per-round marks into per-item marks: a round's
/// media were its item's (measured 2026-10-29: every item's rounds held the same files), so a
/// complete round makes its item complete at that round's digest.
fn adopt_round_marks(state: &mut State) {
    for (key, mark) in std::mem::take(&mut state.details) {
        let item = state.items.entry(key.cltr_mng_no).or_default();
        if !mark.digest.is_empty() {
            item.seen.insert(mark.digest);
        }
        item.photos = item.photos.max(mark.photos);
    }
}

/// The open items whose detail is owed, in the order they are asked (per item): items
/// with a round whose bid has not ended before the rest, items still owed photos before those owed
/// only appraisals, never-fetched before changed, the earliest such bid end first (unknown last), then
/// by key. An item is owed again when one of its rounds shows a list digest the item was not complete
/// at — a round whose `mdfcnDt` changed, or a new round with a stamp none of the others had; a new
/// round with a known stamp is not.
pub(crate) fn owed_details(
    state: &mut State,
    open: &BTreeSet<ItemKey>,
    now: DateTime<Utc>,
) -> Vec<Owed> {
    adopt_round_marks(state);
    owed_items(
        &mut state.items,
        &state.listed,
        Some(&state.photos_landed),
        open,
        now,
        MEDIA_FIELDS,
    )
}

/// The open items whose 물건상세 입찰정보 is owed: the same unit, order and
/// "changed" rule as the detail, with no media.
pub(crate) fn owed_bid_infos(
    state: &mut State,
    open: &BTreeSet<ItemKey>,
    now: DateTime<Utc>,
) -> Vec<Owed> {
    owed_items(&mut state.bid_infos, &state.listed, None, open, now, 0)
}

/// The media fields the collector mirrors (`media.fields`): 1 since the
/// location map, cadastral map, 360-degree photo and video were added to the photos and appraisals; 2 since
/// the photos' full-size originals were added; 3 since each photo's
/// rendition ladder became part of its media; 4 when the originals rule first reached the URLs the API
/// gives, so every open item completed under 3 asks its photos' originals once; 5 when BMP and TIFF
/// photos, skipped before as an unknown format (which settled their lines), are kept and shown
/// through a PNG display master. An item completed under a lower number is fetched once more; that
/// refetch is not a refresh, so the media it already stored are not downloaded again. No ladder
/// is made any more; the number stays, since no field changed.
pub(crate) const MEDIA_FIELDS: u32 = 5;

fn owed_items(
    marks: &mut BTreeMap<String, ItemMark>,
    listed_rounds: &BTreeMap<ItemKey, super::Listed>,
    photos_landed: Option<&BTreeMap<String, ItemMark>>,
    open: &BTreeSet<ItemKey>,
    now: DateTime<Utc>,
    media_fields: u32,
) -> Vec<Owed> {
    let now = kst14_of(now);
    let mut rounds: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for key in open {
        let listed = listed_rounds.get(key);
        let ends = listed.and_then(|listed| listed.bid_ends_kst.clone());
        let ended = ends.as_deref().is_some_and(|ends| ends < now.as_str());
        rounds.entry(key.cltr_mng_no.as_str()).or_default().push((
            (ended, ends.is_none(), ends),
            key,
            listed.map(|listed| listed.digest.clone()),
        ));
    }
    let mut owed = Vec::new();
    for (cltr, mut item_rounds) in rounds {
        item_rounds.sort();
        let seen = item_rounds
            .iter()
            .filter_map(|(_, _, digest)| digest.clone())
            .collect::<BTreeSet<_>>();
        // Never complete, or complete under fewer media fields: owed, and not a refresh.
        let refresh = match marks.get_mut(cltr) {
            // A mark made before the item list was read adopts the list's digests instead of a refetch.
            Some(mark) if mark.media_fields >= media_fields && mark.seen.is_empty() => {
                mark.seen = seen;
                continue;
            }
            Some(mark) if mark.media_fields >= media_fields && seen.is_subset(&mark.seen) => {
                continue
            }
            Some(mark) => mark.media_fields >= media_fields,
            None => false,
        };
        // Its photos landed at the digests it shows now: only its appraisals are owed, so it waits
        // behind every item still without photos.
        let photos_landed = photos_landed
            .and_then(|landed| landed.get(cltr))
            .is_some_and(|mark| seen.is_subset(&mark.seen));
        let ((ended, unknown, ends), key, _) = item_rounds.swap_remove(0);
        owed.push((
            (ended, photos_landed, refresh, unknown, ends),
            Owed {
                key: key.clone(),
                seen,
                refresh,
            },
        ));
    }
    owed.sort_by(|(left, a), (right, b)| left.cmp(right).then_with(|| a.key.cmp(&b.key)));
    owed.into_iter().map(|(_, owed)| owed).collect()
}

/// A detail fetched this run: which item (through which round), at which list digests, and its
/// Bronze line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Fetched {
    pub(crate) key: ItemKey,
    pub(crate) seen: BTreeSet<String>,
    pub(crate) refresh: bool,
    /// Index of its line in `Fetcher::lines[ItemDetail]`.
    pub(crate) line: usize,
}

/// How the media of one detail line ended.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct LineOutcome {
    /// Every media URL of the line is stored or permanently skipped.
    pub(crate) complete: bool,
    /// Every photo URL of the line is stored or permanently skipped (its appraisals may not be).
    pub(crate) photos_complete: bool,
    /// Photos of the line now stored.
    pub(crate) photos: u32,
    /// Of those, the photos whose full-size original is stored too.
    pub(crate) originals: u32,
}

/// Marks complete the items whose media all landed; the rest stay owed and are fetched again by a
/// later run (per item). An item whose photos landed but not
/// its appraisals is remembered in `photos_landed`, so it waits behind the items still without
/// photos. Returns how many were marked complete.
pub(crate) fn settle_details(
    state: &mut State,
    fetched: &[Fetched],
    outcomes: &[LineOutcome],
) -> usize {
    let mut marked = 0;
    for fetched in fetched {
        let Some(outcome) = outcomes.get(fetched.line) else {
            continue;
        };
        let cltr = &fetched.key.cltr_mng_no;
        let mark = ItemMark {
            seen: fetched.seen.clone(),
            photos: outcome.photos,
            originals: outcome.originals,
            media_fields: MEDIA_FIELDS,
        };
        if outcome.complete {
            state.photos_landed.remove(cltr);
            state.items.insert(cltr.clone(), mark);
            marked += 1;
        } else if outcome.photos_complete {
            state.photos_landed.insert(cltr.clone(), mark);
        } else {
            state.photos_landed.remove(cltr);
        }
    }
    marked
}

/// Drops the stored-media memo of items no longer listed, so it holds the open items' media only.
pub(crate) fn prune_media_memo(state: &mut State) {
    let Some(open) = &state.open_items else {
        return;
    };
    let items = open
        .iter()
        .map(|key| key.cltr_mng_no.as_str())
        .collect::<BTreeSet<_>>();
    state
        .media
        .retain(|_, known| items.contains(known.cltr_mng_no.as_str()));
}
