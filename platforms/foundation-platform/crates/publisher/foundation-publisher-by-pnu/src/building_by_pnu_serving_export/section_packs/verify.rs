//! `verify-<lane>-served-against-gold`: one area's sample of Gold held to what the lane serves.
//!
//! The launch check of what a screen reads: a seeded sample of the current Gold rows under one PNU
//! prefix (`PNU_PREFIX`, a 시도's two digits or a 시군구's five), read at the snapshot the served packs reflect (it is
//! pinned, root ADR-0146 §2), rendered as the bake renders them and held twice:
//!
//! - to the document the lane's packs serve, read as every reader reads them (the expansion
//!   probe's comparison: the version stamp and the source snapshot set aside, a null read as absent);
//! - to the live hostname's answer, held to those packs as the serving monitor holds it.
//!
//! The bake already reads every document back from its pack before writing it, and the monitor
//! held the hostname to the packs hourly on the retired host; this joins the two ends, Gold and the
//! hostname, for the keys a 시도's screens read. It writes the report (`pipes::ServedVsGold`) to
//! `VERIFY_REPORT_PATH` when named, and fails when anything differs. Read-only.

use std::collections::BTreeSet;
use std::path::PathBuf;

use anyhow::{ensure, Context};
use foundation_publisher_core::pipes::ServedVsGold;
use foundation_shared_kernel::settings;
use serde_json::Value as JsonValue;

use super::bake::{self, BakeConfig, Pass, TableReader, DEFAULT_MAX_CONCURRENCY};
use super::expansion::{self, Probe};
use super::monitor::{check_at, Target};
use super::sections::{self, Renderer};
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_serving_store::{local_root, ByPnuServingStore};
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;

/// The sample a whole lane would yield at the draw's rate: about 200 documents for a 시도 that holds
/// a twentieth of the lane's, enough that a fault in 2% of them escapes with probability under 2%.
const LANE_SAMPLE: u64 = 4_000;
/// A 시군구 holds about a twelfth of a 시도's documents (about 250 of them under 17 시도), so its draw is
/// that much denser: about the same 200 documents.
const SIGUNGU_DENSER: u64 = 12;
/// Keys the live hostname is asked for: the rest of the sample is held to the packs alone.
const LIVE_SAMPLE: usize = 200;
// acceptance-gates: not a bound, how many differing keys the report names.
const MAX_DIFFERING: usize = 20;

/// Runs the check.
///
/// # Errors
/// Refuses a lane that serves no packs, a prefix that is not digits, and any difference.
pub async fn run(lane: ByPnuLane) -> anyhow::Result<()> {
    let env =
        |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
    let prefix =
        env("PNU_PREFIX")?.with_context(|| format!("{} is required", lane.env("PNU_PREFIX")))?;
    ensure!(
        !prefix.is_empty() && prefix.bytes().all(|byte| byte.is_ascii_digit()),
        "{} must be digits, a 시도's two or a 시군구's five",
        lane.env("PNU_PREFIX")
    );
    let output = ProfileStoreConfig::parse(
        env("OUTPUT_STORAGE_DRIVER")?
            .unwrap_or_else(|| "r2".to_owned())
            .as_str(),
        local_root(env("OUTPUT_ROOT")?),
    )?;
    let store = ByPnuServingStore::open(lane, &output)?;
    let base_url = match env("VERIFY_BASE_URL")? {
        Some(url) => url,
        None => format!("https://{}", lane.policy()?.public_hostname),
    };
    let report = verify(&store, output, &prefix, &base_url).await?;
    if let Some(path) = env("VERIFY_REPORT_PATH")? {
        std::fs::write(&path, serde_json::to_vec(&report)?)
            .with_context(|| format!("cannot write the report {path}"))?;
    }
    tracing::info!(report = ?report, lane = lane.name(), "served against Gold");
    ensure!(
        report.held,
        "{} of {} sampled {prefix} documents are not served as Gold renders them, {} of {} live \
         answers differ from the packs and {} failed (first: {:?})",
        report.compared - report.equal,
        report.compared,
        report.live_drifted,
        report.live_asked,
        report.live_failed,
        report.differing
    );
    Ok(())
}

/// The report of `prefix`'s sample against what `store` serves and `base_url` answers.
///
/// # Errors
/// The lane serves no packs, or Gold, a pack or the catalog cannot be read.
pub async fn verify(
    store: &ByPnuServingStore,
    output: ProfileStoreConfig,
    prefix: &str,
    base_url: &str,
) -> anyhow::Result<ServedVsGold> {
    let lane = store.lane();
    let state = bake::served_state(lane, store)
        .await?
        .with_context(|| format!("the {} lane serves no packs yet", lane.name()))?;
    let gold = state.reflected_gold_iceberg_snapshot_id.clone();
    let table = sections::gold_table(lane).table_name;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env()
        .await
        .context("failed to configure the Iceberg catalog")?;
    let snapshot =
        crate::by_pnu_serving_pins::load_baked_snapshot(&catalog, table, Some(&gold)).await?;
    let lakehouse = TableReader::for_table(table).await?;
    let renderer = Renderer::load(lane).await?;
    let contract = lane.section_packs()?;
    let lane_sample = if prefix.len() >= 5 {
        LANE_SAMPLE * SIGUNGU_DENSER
    } else {
        LANE_SAMPLE
    };
    let per_million = lane_sample
        .saturating_mul(1_000_000)
        .div_ceil(state.document_count.max(1))
        .min(1_000_000);
    let probe = Probe::at(state, per_million);
    // No change set and an empty allowlist: the scan keeps only the probe's draw, under the prefix.
    let config = BakeConfig {
        lane,
        output,
        generation: None,
        sections: contract
            .sections
            .iter()
            .filter(|name| !contract.is_index(name))
            .cloned()
            .collect(),
        patch: None,
        upserts: Some(BTreeSet::new()),
        pnu_prefix: Some(prefix.to_owned()),
        expected_gold_snapshot: Some(gold.clone()),
        max_concurrency: DEFAULT_MAX_CONCURRENCY,
        summary_path: PathBuf::new(),
        sample_candidates_per_million: None,
        progress: None,
    };
    // By `pnu`, not the documents' `place_unit`: the versions table is partitioned by the PNU's
    // 시도 (truncate(2, pnu)), while `place_unit` is nullable (a removal marker, an unplaced row), so a
    // file holding one null has no bounds to skip by and the 시도's check read the whole nation's
    // table (Incheon, 2026-12-18: stopped at its 28 minutes).
    let (rows, _, _, _) = bake::scan(
        &config,
        Pass::Documents,
        "pnu",
        &renderer,
        &lakehouse,
        &snapshot,
        Some(&probe),
    )
    .await?;
    let provenance = bake::snapshot_provenance(&snapshot);
    let (compared, mut differing) = expansion::compare(
        &probe,
        store,
        &provenance,
        &renderer,
        &rows,
        None,
        DEFAULT_MAX_CONCURRENCY,
    )
    .await?;
    let mut keys = Vec::new();
    for row in &rows {
        let pnu = row
            .get("pnu")
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        if probe.keeps(pnu) && keys.len() < LIVE_SAMPLE {
            keys.push(renderer.placed(&provenance, row)?.1.pnu);
        }
    }
    let bound = contract
        .monitor
        .as_ref()
        .map_or(f64::INFINITY, |monitor| monitor.latency_p95_max_ms);
    let live = if keys.is_empty() {
        None
    } else {
        Some(check_at(store, base_url, &keys, bound, &Target::Served).await?)
    };
    let (answered, drifted, failed) = live.as_ref().map_or((0, Vec::new(), 0), |report| {
        (
            report.answered,
            report.drifted_from_served.clone(),
            report.failures.len(),
        )
    });
    differing.extend(drifted.iter().cloned());
    differing.truncate(MAX_DIFFERING);
    let report = ServedVsGold {
        prefix: prefix.to_owned(),
        gold_snapshot: gold,
        compared: compared.compared,
        equal: compared.equal,
        live_asked: u64::try_from(keys.len())?,
        live_answered: u64::try_from(answered)?,
        live_drifted: u64::try_from(drifted.len())?,
        live_failed: u64::try_from(failed)?,
        held: false,
        differing,
    };
    Ok(ServedVsGold {
        held: held(&report),
        ..report
    })
}

/// Whether the sample held: documents compared, all equal, and every live key answered as served
/// (a 404 the packs give is an answer: `check_at` counts it neither answered nor failed).
fn held(report: &ServedVsGold) -> bool {
    report.compared > 0
        && report.equal == report.compared
        && report.live_drifted == 0
        && report.live_failed == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_holds_only_when_every_comparison_is_equal() {
        let whole = ServedVsGold {
            compared: 3,
            equal: 3,
            live_asked: 3,
            live_answered: 3,
            ..ServedVsGold::default()
        };
        assert!(held(&whole));
        assert!(!held(&ServedVsGold::default()), "nothing compared");
        assert!(!held(&ServedVsGold {
            equal: 2,
            ..whole.clone()
        }));
        assert!(!held(&ServedVsGold {
            live_drifted: 1,
            ..whole.clone()
        }));
        assert!(!held(&ServedVsGold {
            live_failed: 1,
            ..whole
        }));
    }
}
