//! The building by-PNU document, the section packs every lane is served from, and what the bake of
//! those packs reads and writes files with.

pub mod building_document;
pub mod section_packs;

use std::{collections::BTreeSet, path::Path};

use anyhow::{ensure, Context};
use serde::Serialize;
use serde_json::{Map as JsonMap, Value as JsonValue};

use foundation_publisher_core::refusal::Refused;

const MAX_CONCURRENCY_ENV: &str = "FOUNDATION_PLATFORM_BUILDING_BY_PNU_SERVING_MAX_CONCURRENCY";
/// Measured 2026-09-09 on the Seoul bake: one R2 put costs ~0.29s from the batch host, so the
/// old cap of 32 topped out near 110 objects/s and a national bake would take days. The client
/// now retries adaptively when R2 pushes back with 429, which is what makes a higher ceiling
/// safe to offer; the default stays low and the operator raises it deliberately.
const MAX_CONCURRENCY: usize = 256;
/// The export holds every KEPT row in memory, plus the one data file the scan is decoding. This cap
/// makes that boundary an explicit refusal instead of an OOM; national runs shard by the
/// PNU-prefix filter, which drops out-of-shard rows during the scan itself, and the scan stops at
/// the first kept row past the cap.
///
/// Sized from a measurement (ai-server, 2026-10-03, local output): a real parcel
/// shard of 898,741 rows peaked at 11,108,622,336 bytes of anonymous memory, 1,970,539 rows at
/// 15,025,704,960 — about 3.66KB per kept row over a 7.8GB floor, the floor being one whole data
/// file (~1.66M rows) decoded before the filter runs. The bake's systemd unit allows 14G, the
/// 900,000-row peak x1.3; the old 2,000,000 would need 18.2GiB, which the host budget does not
/// have beside a fold. The building lane shares the cap and the unit.
const MAX_ROWS_PER_RUN: usize = 900_000;

/// Reads the one-PNU-per-line allowlist that scopes a rehearsal or a single-building proof run.
fn read_pnu_allowlist(path: &Path) -> anyhow::Result<BTreeSet<String>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read the PNU allowlist {}", path.display()))?;
    let allowlist = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect::<BTreeSet<_>>();
    ensure!(
        !allowlist.is_empty(),
        "the PNU allowlist {} names no buildings",
        path.display()
    );
    Ok(allowlist)
}

/// Applies the allowlist and refuses duplicate keys: one key must resolve to one document. A row's key
/// is its PNU, or a PNU and a key suffix, so both speak the key the packs are written by.
pub(crate) fn select_rows_by<'a>(
    rows: &'a [JsonMap<String, JsonValue>],
    allowlist: Option<&BTreeSet<String>>,
    pnu_prefix: Option<&str>,
    key_of: impl Fn(&JsonMap<String, JsonValue>) -> anyhow::Result<String>,
) -> anyhow::Result<Vec<&'a JsonMap<String, JsonValue>>> {
    let mut seen = BTreeSet::new();
    let mut selected = Vec::new();
    for row in rows {
        let pnu = key_of(row)?;
        if allowlist.is_none_or(|list| list.contains(&pnu)) {
            selected.push(row);
        }
        ensure!(
            seen.insert(pnu.clone()),
            Refused(format!("Gold snapshot carries more than one row for {pnu}"))
        );
    }
    if let Some(list) = allowlist {
        let missing = list
            .iter()
            .filter(|pnu| pnu_prefix.is_none_or(|prefix| pnu.starts_with(prefix)))
            .filter(|pnu| !seen.contains(*pnu))
            .collect::<Vec<_>>();
        ensure!(
            missing.is_empty(),
            Refused(format!(
                "the PNU allowlist names keys absent from the Gold snapshot: {missing:?}"
            ))
        );
    }
    Ok(selected)
}

fn write_summary(path: &Path, summary: &impl Serialize) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create summary directory {}", parent.display()))?;
    }
    let payload = serde_json::to_vec_pretty(summary)
        .context("failed to serialize the serving export summary")?;
    std::fs::write(path, payload)
        .with_context(|| format!("failed to write the summary {}", path.display()))
}

fn parse_max_concurrency(value: &str) -> anyhow::Result<usize> {
    let parsed = value
        .parse::<usize>()
        .with_context(|| format!("{MAX_CONCURRENCY_ENV} must be a positive integer"))?;
    ensure!(
        (1..=MAX_CONCURRENCY).contains(&parsed),
        "{MAX_CONCURRENCY_ENV} must be between 1 and {MAX_CONCURRENCY}"
    );
    Ok(parsed)
}

#[cfg(test)]
mod tests;
