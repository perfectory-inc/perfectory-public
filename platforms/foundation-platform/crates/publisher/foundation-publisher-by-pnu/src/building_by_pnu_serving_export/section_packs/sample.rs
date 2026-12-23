//! The documents a whole generation names for the checks of its live hostname, and the Gold row
//! count a bake and a publish are held to.
//!
//! A bake records candidates by a seeded hash of the key, so every shard draws alike without talking
//! to another; the publish keeps the lowest-ranked of them as the lane's gate sample, which the edge
//! probe and a Worker deploy read.

use anyhow::Context;
use sha2::{Digest, Sha256};

use crate::by_pnu_gateway_contract::{section_pack_policy, ByPnuLane};

/// The seeded rank of a PNU: the first eight bytes of SHA-256 over the contract's seed and the
/// PNU. The same PNU always ranks the same, whichever shard bakes it.
///
/// # Errors
/// Returns an error when the contract cannot be read.
pub fn sample_rank(pnu: &str) -> anyhow::Result<u64> {
    let seed = &section_pack_policy()?.gate_sample.seed;
    let digest = Sha256::digest(format!("{seed}:{pnu}").as_bytes());
    let mut first = [0_u8; 8];
    first.copy_from_slice(&digest[..8]);
    Ok(u64::from_be_bytes(first))
}

/// Whether `pnu` is a sample candidate at `per_million` candidates of every million PNUs (about
/// that many of every million, a few more than the sample needs; `candidate_rate`).
///
/// # Errors
/// Returns an error when the PNU cannot be ranked.
pub fn is_sample_candidate_at(pnu: &str, per_million: u64) -> anyhow::Result<bool> {
    Ok(sample_rank(pnu)? < u64::MAX / 1_000_000 * per_million.min(1_000_000))
}

/// The candidate rate a lane of `documents` PNUs is baked at: the contract's
/// `candidates_per_million`, or, for a lane too small to draw `size` from it, the rate that draws
/// half again as many (every PNU when the lane is smaller than the sample).
///
/// # Errors
/// Returns an error when the contract cannot be read.
pub fn candidate_rate(documents: u64) -> anyhow::Result<u64> {
    let gate = &section_pack_policy()?.gate_sample;
    let wanted = u64::try_from(gate.size)?.saturating_mul(3) / 2;
    let needed = wanted.saturating_mul(1_000_000).div_ceil(documents.max(1));
    Ok(gate.candidates_per_million.max(needed).min(1_000_000))
}

/// The first `size` of `candidates` in rank order, each once: the gate sample of a generation.
///
/// # Errors
/// Returns an error when the contract cannot be read.
pub fn ranked_sample(candidates: Vec<String>, size: usize) -> anyhow::Result<Vec<String>> {
    let mut ranked = candidates
        .into_iter()
        .map(|pnu| Ok((sample_rank(&pnu)?, pnu)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    ranked.sort_unstable();
    ranked.dedup();
    Ok(ranked.into_iter().take(size).map(|(_, pnu)| pnu).collect())
}

/// The Gold row count of `snapshot` of the lane's table.
///
/// # Errors
/// As [`record_count`].
pub async fn gold_record_count(lane: ByPnuLane, snapshot: &str) -> anyhow::Result<u64> {
    record_count(
        crate::by_pnu_serving_manifest_publish::gold_table(lane),
        snapshot,
    )
    .await
}

/// The rows of `snapshot` of `table` as the catalog's table metadata records them.
///
/// # Errors
/// Refuses an unreadable catalog, an expired snapshot or one whose summary records no row count.
pub async fn record_count(
    table: lakehouse_domain::TableName,
    snapshot: &str,
) -> anyhow::Result<u64> {
    foundation_publisher_core::lakehouse_catalog::catalog_from_env()
        .await
        .context("failed to configure the Iceberg catalog")?
        .load_snapshot_record_count(table, crate::by_pnu_serving_pins::parse_snapshot(snapshot)?)
        .await?
        .with_context(|| format!("{table} does not exist in the catalog"))
}
