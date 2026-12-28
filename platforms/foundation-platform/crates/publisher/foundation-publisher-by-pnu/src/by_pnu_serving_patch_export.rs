//! What a pack bake reads of a patch: the change set the delta job named.
//!
//! A full bake packs every Gold row into a new base generation. A patch packs only the change set: a
//! document for every changed or new key, a tombstone for every key gone from Gold. The scan keeps only
//! the rows of the change set, so a patch's memory and time follow the number of changes.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{ensure, Context};

use foundation_publisher_core::refusal::Refused;

use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::r2_layout::by_pnu;

/// The patch generation a run writes, and the keys it must write tombstones for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PatchTarget {
    pub patch: u64,
    pub deleted: BTreeSet<String>,
}

/// Reads the patch target from the lane's `TARGET_PATCH` and `DELETE_LIST_PATH`.
///
/// # Errors
/// Refuses a patch without a delete list (an empty file is the empty list), a delete list
/// without a patch, a patch below 1, and a list that is not one key of the contract grammar per
/// line.
pub fn from_env(
    lane: ByPnuLane,
    lookup: impl Fn(&str) -> anyhow::Result<Option<String>>,
) -> anyhow::Result<Option<PatchTarget>> {
    let patch = lookup(&lane.env("TARGET_PATCH"))?;
    let deletes = lookup(&lane.env("DELETE_LIST_PATH"))?;
    match (patch, deletes) {
        (None, None) => Ok(None),
        (Some(patch), Some(deletes)) => {
            let patch = patch.parse::<u64>().with_context(|| {
                format!("{} must be a positive integer", lane.env("TARGET_PATCH"))
            })?;
            ensure!(
                patch >= 1,
                "{} must be at least 1",
                lane.env("TARGET_PATCH")
            );
            Ok(Some(PatchTarget {
                patch,
                deleted: read_key_list(lane, Path::new(&deletes))?,
            }))
        }
        _ => anyhow::bail!(
            "{} and {} come together: a patch names its deletes, even when there are none",
            lane.env("TARGET_PATCH"),
            lane.env("DELETE_LIST_PATH")
        ),
    }
}

/// `lane`'s document keys (`by_pnu_packs::place_key`), one per line, each once. An empty file is
/// the empty list.
///
/// # Errors
/// Refuses an unreadable file, a key outside the lane's grammar and a repeated key.
pub fn read_key_list(lane: ByPnuLane, path: &Path) -> anyhow::Result<BTreeSet<String>> {
    read_list(path, |key| by_pnu::check_key(lane, key))
}

/// The keys of the `places` index, which are PNUs: as [`read_key_list`].
///
/// # Errors
/// As [`read_key_list`].
pub fn read_pnu_list(lane: ByPnuLane, path: &Path) -> anyhow::Result<BTreeSet<String>> {
    read_list(path, |pnu| by_pnu::check_pnu(lane, pnu))
}

fn read_list(
    path: &Path,
    check: impl Fn(&str) -> anyhow::Result<()>,
) -> anyhow::Result<BTreeSet<String>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read the key list {}", path.display()))?;
    let mut keys = BTreeSet::new();
    for line in raw.lines().map(str::trim).filter(|line| !line.is_empty()) {
        check(line)?;
        ensure!(
            keys.insert(line.to_owned()),
            "{} names {line} twice",
            path.display()
        );
    }
    Ok(keys)
}

/// Whether the scan keeps a row with key `key`: inside the shard, and — when a change set or an
/// allowlist scopes the run — named by it. A patch keeps its deleted keys too, so a delete the
/// table still holds is refused instead of tombstoned.
pub fn keeps(
    key: &str,
    prefix: Option<&str>,
    allowlist: Option<&BTreeSet<String>>,
    patch: Option<&PatchTarget>,
) -> bool {
    prefix.is_none_or(|prefix| key.starts_with(prefix))
        && (allowlist.is_none_or(|list| list.contains(key))
            || patch.is_some_and(|target| target.deleted.contains(key)))
}

/// Refuses a delete-listed key the snapshot still holds.
///
/// # Errors
/// Names the first such key.
pub fn refuse_live_deletes<'a>(
    patch: Option<&PatchTarget>,
    kept: impl Iterator<Item = &'a str>,
) -> anyhow::Result<()> {
    if let Some(target) = patch {
        for key in kept {
            ensure!(
                !target.deleted.contains(key),
                Refused(format!(
                    "{key} is on the delete list but the Gold snapshot still holds it; the change \
                     set is not of this snapshot"
                ))
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNU_A: &str = "9999900000100000000";
    const PNU_B: &str = "9999900000200000000";

    fn target(deleted: &[&str]) -> PatchTarget {
        PatchTarget {
            patch: 2,
            deleted: deleted.iter().map(|pnu| (*pnu).to_owned()).collect(),
        }
    }

    #[test]
    fn the_scan_keeps_the_change_set_and_its_deletes_in_the_shard() {
        let allow = BTreeSet::from([PNU_A.to_owned()]);
        let patch = target(&[PNU_B]);
        assert!(keeps(PNU_A, None, Some(&allow), Some(&patch)));
        assert!(keeps(PNU_B, None, Some(&allow), Some(&patch)));
        assert!(!keeps(
            "9999900000300000000",
            None,
            Some(&allow),
            Some(&patch)
        ));
        assert!(!keeps(PNU_A, Some("8"), Some(&allow), Some(&patch)));
        assert!(keeps("9999900000300000000", None, None, None));
    }

    #[test]
    fn a_delete_the_snapshot_still_holds_is_refused() {
        let patch = target(&[PNU_B]);
        assert!(refuse_live_deletes(Some(&patch), [PNU_A].into_iter()).is_ok());
        assert!(refuse_live_deletes(Some(&patch), [PNU_B].into_iter()).is_err());
        assert!(refuse_live_deletes(None, [PNU_B].into_iter()).is_ok());
    }

    #[test]
    fn a_patch_and_its_delete_list_come_together() {
        let lane = ByPnuLane::Parcel;
        let only_patch = from_env(lane, |name| {
            Ok((name == lane.env("TARGET_PATCH")).then(|| "1".to_owned()))
        });
        assert!(only_patch.is_err());
        assert_eq!(from_env(lane, |_| Ok(None)).ok(), Some(None));
    }
}
