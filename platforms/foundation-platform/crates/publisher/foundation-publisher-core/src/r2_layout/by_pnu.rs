//! Keys of both by-PNU serving lanes, built and recognised from the R2 connection contract.
//!
//! One grammar per lane block (parcels, buildings, patches):
//!
//! - base object   `{root}/v{generation}/{pnu}{suffix}`
//! - patch object  `{root}/v{generation}/p{patch}/{pnu}{suffix}` — a changed document or a
//!   tombstone of one patch generation over base `generation`; only its directory is still named
//! - manifest      `{manifest_object}` — the lane's one mutable object, or an edition's own of it,
//!   `{root}/editions/{registry}/manifest.json`
//! - history       `{manifest_history_dir}/{published}-{sha256}.json` — every manifest a publish
//!   replaced, create-only, so a rollback names a stored record instead of a local file
//!
//! Every recogniser round-trips through its builder, so a key it accepts is one this module would
//! itself have produced.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use regex::Regex;

use crate::by_pnu_gateway_contract::{ByPnuLane, ByPnuObjectKeyPolicy};

struct LaneGrammar {
    generation_dir: Regex,
    patch_dir: Regex,
    pnu: Regex,
}

fn anchored(pattern: &str) -> Result<Regex, String> {
    Regex::new(&format!("^(?:{pattern})$")).map_err(|error| error.to_string())
}

fn grammar(lane: ByPnuLane) -> anyhow::Result<&'static LaneGrammar> {
    // Every lane's grammar, compiled once: the contract's lanes are known when it is read.
    static GRAMMARS: OnceLock<Result<BTreeMap<&'static str, LaneGrammar>, String>> =
        OnceLock::new();
    GRAMMARS
        .get_or_init(|| {
            ByPnuLane::all()
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|lane| {
                    let layout = &lane.policy().map_err(|error| error.to_string())?.object_key;
                    Ok((
                        lane.unit(),
                        LaneGrammar {
                            generation_dir: anchored(&layout.generation_dir_pattern)?,
                            patch_dir: anchored(&layout.patch_dir_pattern)?,
                            pnu: anchored(&layout.pnu_pattern)?,
                        },
                    ))
                })
                .collect()
        })
        .as_ref()
        .map_err(|message| anyhow::anyhow!(message.clone()))?
        .get(lane.unit())
        .ok_or_else(|| anyhow::anyhow!("no grammar for the {} lane", lane.unit()))
}

fn layout(lane: ByPnuLane) -> anyhow::Result<&'static ByPnuObjectKeyPolicy> {
    Ok(&lane.policy()?.object_key)
}

fn generation_dir(lane: ByPnuLane, generation: u64) -> anyhow::Result<String> {
    anyhow::ensure!(generation >= 1, "serving generation must be at least 1");
    let dir = format!("v{generation}");
    anyhow::ensure!(
        grammar(lane)?.generation_dir.is_match(&dir),
        "serving generation {generation} violates the R2 connection contract grammar"
    );
    Ok(dir)
}

fn patch_dir(lane: ByPnuLane, patch: u64) -> anyhow::Result<String> {
    anyhow::ensure!(patch >= 1, "serving patch generation must be at least 1");
    let dir = format!("p{patch}");
    anyhow::ensure!(
        grammar(lane)?.patch_dir.is_match(&dir),
        "serving patch generation {patch} violates the R2 connection contract grammar"
    );
    Ok(dir)
}

/// Refuses a document key outside the lane's grammar ([`place_key`](super::by_pnu_packs::place_key)): a unit and a
/// place id, then for a lane keyed narrower than a parcel a suffix of the lane's `document_key_suffix` pattern. A
/// patch's upsert and delete lists, and the operator's inspect, name keys.
///
/// # Errors
/// Returns an error when the key violates the lane's grammar.
pub fn check_key(lane: ByPnuLane, key: &str) -> anyhow::Result<()> {
    let rest = super::by_pnu_packs::suffix_of(key)?;
    let suffix = lane.pack_lane().and_then(|lane| lane.key_suffix.as_ref());
    anyhow::ensure!(
        suffix.map_or(rest.is_empty(), |suffix| suffix.admits(rest)),
        "{key:?} is not a {} key: {rest:?} follows its place, not {}",
        lane.noun(),
        suffix.map_or("nothing", |suffix| suffix.column)
    );
    Ok(())
}

/// Refuses a PNU outside the contract grammar.
///
/// # Errors
/// Returns an error when the PNU violates the lane's PNU grammar.
pub fn check_pnu(lane: ByPnuLane, pnu: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        grammar(lane)?.pnu.is_match(pnu),
        "PNU {pnu:?} violates the R2 connection contract grammar"
    );
    Ok(())
}

/// `{root}/v{generation}/{pnu}{suffix}`.
///
/// # Errors
/// Returns an error when the generation or the PNU violates the contract grammar.
pub fn object_key(lane: ByPnuLane, generation: u64, pnu: &str) -> anyhow::Result<String> {
    let dir = generation_dir(lane, generation)?;
    check_pnu(lane, pnu)?;
    let layout = layout(lane)?;
    Ok(format!("{}/{dir}/{pnu}{}", layout.root, layout.suffix))
}

/// `{root}/v{generation}/`, trailing slash included.
///
/// # Errors
/// Returns an error when the generation violates the contract grammar.
pub fn generation_prefix(lane: ByPnuLane, generation: u64) -> anyhow::Result<String> {
    let dir = generation_dir(lane, generation)?;
    Ok(format!("{}/{dir}/", layout(lane)?.root))
}

/// `{root}/v{generation}/p{patch}/`, trailing slash included.
///
/// # Errors
/// Returns an error when the generation or the patch violates the contract grammar.
fn patch_prefix(lane: ByPnuLane, generation: u64, patch: u64) -> anyhow::Result<String> {
    let base = generation_prefix(lane, generation)?;
    Ok(format!("{base}{}/", patch_dir(lane, patch)?))
}

/// `{root}/v{generation}/p` — lists the patch directories of one base and nothing else: base
/// object file names start with a digit.
///
/// # Errors
/// Returns an error when the generation violates the contract grammar.
pub fn patch_directories_prefix(lane: ByPnuLane, generation: u64) -> anyhow::Result<String> {
    Ok(format!("{}p", generation_prefix(lane, generation)?))
}

/// The patch number a delimited listing's common prefix names, when it is exactly a prefix
/// [`patch_prefix`] builds for `generation`.
pub fn patch_of_prefix(lane: ByPnuLane, generation: u64, prefix: &str) -> Option<u64> {
    let base = generation_prefix(lane, generation).ok()?;
    prefix
        .strip_prefix(base.as_str())?
        .strip_prefix('p')?
        .strip_suffix('/')?
        .parse::<u64>()
        .ok()
        .filter(|patch| patch_prefix(lane, generation, *patch).is_ok_and(|built| built == prefix))
}

/// The lane's manifest key; it must live directly under the serving root so the gateway reads
/// it with the binding it reads the objects with.
///
/// # Errors
/// Returns an error when the contract places the manifest outside the serving root.
pub fn manifest_key(lane: ByPnuLane) -> anyhow::Result<&'static str> {
    let layout = layout(lane)?;
    anyhow::ensure!(
        directly_under(&layout.manifest_object, &layout.root),
        "the serving manifest {} must live directly under the serving root {}",
        layout.manifest_object,
        layout.root
    );
    Ok(layout.manifest_object.as_str())
}

/// `{root}/editions/{registry}/manifest.json`: the manifest of the documents built from the snapshot
/// `registry` of the place registry. No door reads it until the edition file names it
/// (`serving_edition`); the packs it names lie with every other's of the lane.
///
/// # Errors
/// Returns an error when the lane has no layout in the contract.
pub fn edition_manifest_key(lane: ByPnuLane, registry: i64) -> anyhow::Result<String> {
    Ok(format!(
        "{}{registry}/manifest.json",
        editions_prefix(lane)?
    ))
}

/// The directory of the editions' own manifests, with its trailing `/`.
///
/// # Errors
/// Returns an error when the lane has no layout in the contract.
pub fn editions_prefix(lane: ByPnuLane) -> anyhow::Result<String> {
    Ok(format!("{}/editions/", layout(lane)?.root))
}

/// Whether `key` is a manifest key of the lane: its one, or an edition's own.
pub fn is_manifest_key(lane: ByPnuLane, key: &str) -> bool {
    let of_an_edition = || {
        let registry = key
            .strip_prefix(&editions_prefix(lane).ok()?)?
            .strip_suffix("/manifest.json")?;
        edition_manifest_key(lane, registry.parse().ok()?).ok()
    };
    manifest_key(lane).is_ok_and(|canonical| canonical == key)
        || of_an_edition().is_some_and(|canonical| canonical == key)
}

/// `{manifest_history_dir}/{published}-{sha256}.json`: `published` is the replaced manifest's
/// `published_at_utc` in compact form (`20261003T101500Z`), `sha256` its exact bytes' digest.
///
/// # Errors
/// Returns an error when either part is not in its canonical form, or the contract places the
/// history directory outside the serving root.
pub fn manifest_history_key(
    lane: ByPnuLane,
    published_compact: &str,
    sha256: &str,
) -> anyhow::Result<String> {
    let layout = layout(lane)?;
    anyhow::ensure!(
        directly_under(&layout.manifest_history_dir, &layout.root),
        "the manifest history {} must live directly under the serving root {}",
        layout.manifest_history_dir,
        layout.root
    );
    anyhow::ensure!(
        is_compact_utc(published_compact),
        "{published_compact:?} is not a compact UTC time (YYYYMMDDTHHMMSSZ)"
    );
    anyhow::ensure!(
        sha256.len() == 64
            && sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{sha256:?} is not a lowercase sha256"
    );
    Ok(format!(
        "{}/{published_compact}-{sha256}.json",
        layout.manifest_history_dir
    ))
}

/// `before-change.json`, in the history or beside an edition's own `manifest`: the state it had before
/// the last change of pack format or document schema, which a Worker that does not read the change yet
/// serves on (`src/lane.ts` of foundation-by-pnu-gateway builds the same key). No history key: a
/// rollback names the state by its own.
///
/// # Errors
/// Returns an error when the lane has no layout in the contract.
pub fn manifest_before_change_key(lane: ByPnuLane, manifest: &str) -> anyhow::Result<String> {
    let of_an_edition = manifest != manifest_key(lane)?;
    let folder = match manifest.rsplit_once('/') {
        Some((folder, _)) if of_an_edition => format!("{folder}/"),
        _ => manifest_history_prefix(lane)?,
    };
    Ok(format!("{folder}before-change.json"))
}

/// `control/by-pnu-gate-sample/{lane}/{published}-{sha256, 12 digits}.json`: keys of documents the
/// lane serves, which the edge probe and the Worker deploy's smoke ask for (the newest by name).
#[must_use]
pub fn gate_sample_key(lane: ByPnuLane, published_compact: &str, sha256: &str) -> String {
    format!(
        "control/by-pnu-gate-sample/{}/{published_compact}-{}.json",
        lane.name(),
        sha256.get(..12).unwrap_or(sha256)
    )
}

/// The directory every replaced manifest is kept under, with its trailing `/`.
///
/// # Errors
/// Returns an error when the lane has no layout in the contract.
pub fn manifest_history_prefix(lane: ByPnuLane) -> anyhow::Result<String> {
    Ok(format!("{}/", layout(lane)?.manifest_history_dir))
}

/// Whether `key` is a canonical manifest history key.
pub fn is_manifest_history_key(lane: ByPnuLane, key: &str) -> bool {
    let Ok(layout) = layout(lane) else {
        return false;
    };
    key.strip_prefix(layout.manifest_history_dir.as_str())
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|rest| rest.strip_suffix(".json"))
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(published, sha256)| {
            manifest_history_key(lane, published, sha256).is_ok_and(|canonical| canonical == key)
        })
}

fn directly_under(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .and_then(|relative| relative.strip_prefix('/'))
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

fn is_compact_utc(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 16
        && bytes[8] == b'T'
        && bytes[15] == b'Z'
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[9..15].iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNU: &str = "9999900000100000000";
    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn a_base_key_pins_generation_directory_and_pnu_grammar() -> anyhow::Result<()> {
        for (lane, root) in [
            (ByPnuLane::Parcel, "serving/parcels/by-pnu"),
            (ByPnuLane::Building, "serving/buildings/by-pnu"),
        ] {
            assert_eq!(object_key(lane, 1, PNU)?, format!("{root}/v1/{PNU}.json"));
            assert_eq!(manifest_key(lane)?, format!("{root}/manifest.json"));
            assert!(object_key(lane, 0, PNU).is_err());
            for invalid_pnu in [
                "999990000010000000",   // 18 digits
                "99999000001000000001", // 20 digits
                "999990000010000000a",  // non-digit
                "9999900000000000000",  // 11th digit outside the cadastral-register kinds [1289]
                "",
            ] {
                assert!(
                    object_key(lane, 1, invalid_pnu).is_err(),
                    "PNU {invalid_pnu:?} must be refused"
                );
            }
            let prefix = generation_prefix(lane, 7)?;
            assert_eq!(prefix, format!("{root}/v7/"));
            assert!(object_key(lane, 7, PNU)?.starts_with(&prefix));
            assert!(!object_key(lane, 8, PNU)?.starts_with(&prefix));
            assert!(!manifest_key(lane)?.starts_with(prefix.as_str()));
            assert!(generation_prefix(lane, 0).is_err());
        }
        Ok(())
    }

    #[test]
    fn only_a_canonical_patch_directory_names_a_patch() -> anyhow::Result<()> {
        let lane = ByPnuLane::Parcel;
        // Base object file names start with a digit, so the patch-directory prefix holds no base
        // object.
        assert!(!object_key(lane, 3, PNU)?.starts_with(&patch_directories_prefix(lane, 3)?));
        assert_eq!(
            patch_of_prefix(lane, 3, "serving/parcels/by-pnu/v3/p12/"),
            Some(12)
        );
        assert_eq!(
            patch_of_prefix(lane, 3, "serving/parcels/by-pnu/v3/p012/"),
            None
        );
        assert_eq!(
            patch_of_prefix(lane, 4, "serving/parcels/by-pnu/v3/p1/"),
            None
        );
        Ok(())
    }

    #[test]
    fn an_edition_has_a_manifest_of_its_own_and_keeps_beside_it_what_it_was() -> anyhow::Result<()>
    {
        let lane = ByPnuLane::Parcel;
        let own = edition_manifest_key(lane, 31)?;
        assert_eq!(own, "serving/parcels/by-pnu/editions/31/manifest.json");
        assert!(is_manifest_key(lane, &own) && is_manifest_key(lane, manifest_key(lane)?));
        for other in [
            "serving/parcels/by-pnu/editions/031/manifest.json",
            "serving/parcels/by-pnu/editions/31/before-change.json",
            "serving/buildings/by-pnu/editions/31/manifest.json",
            "serving/parcels/by-pnu/v1/manifest.json",
        ] {
            assert!(!is_manifest_key(lane, other), "{other}");
        }
        assert_eq!(
            manifest_before_change_key(lane, &own)?,
            "serving/parcels/by-pnu/editions/31/before-change.json"
        );
        assert_eq!(
            manifest_before_change_key(lane, manifest_key(lane)?)?,
            "serving/parcels/by-pnu/manifest-history/before-change.json"
        );
        Ok(())
    }

    #[test]
    fn history_keys_are_content_addressed_and_canonical() -> anyhow::Result<()> {
        let lane = ByPnuLane::Building;
        let key = manifest_history_key(lane, "20261003T101500Z", SHA)?;
        assert_eq!(
            key,
            format!("serving/buildings/by-pnu/manifest-history/20261003T101500Z-{SHA}.json")
        );
        assert!(is_manifest_history_key(lane, &key));
        assert!(!is_manifest_history_key(
            lane,
            &manifest_before_change_key(lane, manifest_key(lane)?)?
        ));
        assert!(!is_manifest_history_key(ByPnuLane::Parcel, &key));
        assert!(manifest_history_key(lane, "2026-10-03T10:15:00Z", SHA).is_err());
        assert!(manifest_history_key(lane, "20261003T101500Z", &SHA.to_uppercase()).is_err());
        Ok(())
    }
}
