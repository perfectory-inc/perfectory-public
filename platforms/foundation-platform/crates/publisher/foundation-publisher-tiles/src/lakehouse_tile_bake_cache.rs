//! Where a prefix keeps its archive and what is beside it, and under which names: the cache's
//! keys, the id file and the gate the merge reads, and the served summary of the prefix's rows at its
//! snapshot. This file, the recipe's and the handoffs' (`foundation-outbox-publisher`) are the tile
//! lanes' prefix shape: their digest is the prefixes' Dagster code version
//! (`tile_lane.PARTITION_SHAPE`), so a release that changes either re-materializes every prefix, and
//! none is left under a name or a summary the merge no longer reads.

use foundation_outbox::object_storage::WorkStoreSettings;

use super::*;

/// The store of the prefixes' archives and what is kept beside each: the work store, in the Region the merge
/// reads them back in. What it merges and what is released are on R2, where the tiles are read.
pub(super) async fn pieces() -> anyhow::Result<R2ObjectStorage> {
    Ok(R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?).await?)
}

/// The suffix of a prefix's served id hashes beside its archive.
pub(super) const IDS: &str = ".ids";
/// The suffix of a prefix's own gate beside its archive.
pub(super) const GATE: &str = ".gate.json";

/// The root of a unit's cached prefix archives and merged archives. Never
/// served: the Worker reads only release keys.
pub(super) const CACHE_ROOT: &str = "tiles";

/// Where the served summary of `partition`'s rows at its snapshot is kept: beside the archive, one
/// per snapshot, as the same rows (one archive) may be served by many. The name is the one handoff
/// shape's: a summary kept under another name is never read.
pub(super) fn summary_key(partition: &Partition) -> anyhow::Result<String> {
    ensure!(
        !partition.snapshot.is_empty()
            && partition
                .snapshot
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "{:?} is not a snapshot id",
        partition.snapshot
    );
    Ok(sibling(
        &partition.key,
        &format!(".{}.served-summary.json", partition.snapshot),
    ))
}

/// What a prefix's own gate kept beside its archive.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct PartitionGate {
    /// The tile properties, the feature id first.
    pub(super) columns: Vec<String>,
    /// The bake recipe (`bake_inputs`) the archive was baked under.
    pub(super) recipe_inputs: String,
    /// The served ids the maxzoom tiles may miss: sub-pixel at `render_max_zoom`.
    pub(super) subpixel: Vec<String>,
}

pub(super) fn cache_key(unit: &str, tail: &str) -> anyhow::Result<String> {
    ensure!(
        !unit.is_empty()
            && unit
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
        "{unit:?} is not a unit key"
    );
    Ok(format!("{CACHE_ROOT}/{unit}/{tail}"))
}

pub(super) fn sibling(key: &str, suffix: &str) -> String {
    format!("{}{suffix}", key.trim_end_matches(".pmtiles"))
}

/// The cached archive of `prefix`: named after the SHA-256 of its served CSV and the recipe, so a
/// prefix whose rows and recipe did not move names the archive already there.
pub(super) fn partition_key(
    unit: &str,
    prefix: &str,
    csv: &Path,
    recipe_inputs: &str,
) -> anyhow::Result<String> {
    ensure!(
        !prefix.is_empty() && prefix.bytes().all(|byte| byte.is_ascii_alphanumeric()),
        "{prefix:?} is not a prefix"
    );
    let mut hash = Sha256::new();
    hash.update(recipe_inputs.as_bytes());
    hash.update([0]);
    let mut file = File::open(csv).with_context(|| format!("{}", csv.display()))?;
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    cache_key(
        unit,
        &format!("partitions/{prefix}/{:x}.pmtiles", hash.finalize()),
    )
}

/// The merged archive of `partitions`: named after the partition keys it holds.
pub(super) fn merged_key(unit: &str, partitions: &[Partition]) -> anyhow::Result<String> {
    let mut hash = Sha256::new();
    for partition in partitions {
        hash.update(partition.key.as_bytes());
        hash.update([0]);
    }
    cache_key(unit, &format!("merged/{:x}.pmtiles", hash.finalize()))
}

pub(super) fn ids_bytes(ids: &ServedIds) -> Vec<u8> {
    ids.sorted
        .iter()
        .flat_map(|hash| hash.to_le_bytes())
        .collect()
}

pub(super) fn ids_of(bytes: &[u8]) -> anyhow::Result<Vec<u128>> {
    let (hashes, rest) = bytes.as_chunks::<16>();
    ensure!(rest.is_empty(), "an id file is not whole id hashes");
    Ok(hashes
        .iter()
        .map(|hash| u128::from_le_bytes(*hash))
        .collect())
}
