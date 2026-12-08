//! The matching verdict a lakehouse bake of a Silver snapshot must carry (root ADR-0133 §5).
//!
//! A v2 served summary names the `silver.parcel_boundary` snapshot its Gold was built from. The
//! bake binds its new revision to that snapshot only with the ADR-0113 §7 verdict
//! the matching gate (`run-parcel-matching-gate`) wrote for the same snapshot, and only when it passed and checked every
//! parcel of it. This reads that verdict before the build is started; the build-row guard in the
//! database refuses the same things, so a caller that skips this still cannot start the build.

use anyhow::{bail, ensure, Context as _};
use catalog_application::ports::LakehouseBakeSilverSource;
use foundation_shared_kernel::settings::{self, setting};
use sha2::{Digest as _, Sha256};

/// Path of the verdict JSON for the snapshot a v2 summary names.
pub const MATCHING_VERDICT_ENV: &str = "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_MATCHING_VERDICT";
/// The verdict schema the matching gate writes and the build-row guard reads.
pub const MATCHING_VERDICT_SCHEMA: &str = "foundation-platform.parcel_matching_verdict.v1";

/// The Silver source to bind for a summary naming `source_snapshot_id`, or `None` for a v1 summary.
pub fn silver_source(
    source_snapshot_id: Option<&str>,
) -> anyhow::Result<Option<LakehouseBakeSilverSource>> {
    let Some(snapshot) = source_snapshot_id else {
        return Ok(None);
    };
    let given = settings::load_args([setting(MATCHING_VERDICT_ENV)])?;
    let path = given.get_one::<String>(MATCHING_VERDICT_ENV).with_context(|| {
        format!("the served summary names Silver snapshot {snapshot}; {MATCHING_VERDICT_ENV} must name its matching verdict")
    })?;
    let bytes = std::fs::read(path).with_context(|| format!("matching verdict {path}"))?;
    Ok(Some(verdict_source(snapshot, &bytes)?))
}

/// Checks `bytes` is a passing verdict for exactly `snapshot` that covered every parcel of it.
pub fn verdict_source(snapshot: &str, bytes: &[u8]) -> anyhow::Result<LakehouseBakeSilverSource> {
    let verdict: serde_json::Value =
        serde_json::from_slice(bytes).context("the matching verdict is not JSON")?;
    ensure!(
        verdict["schema_version"] == MATCHING_VERDICT_SCHEMA,
        "the matching verdict is not {MATCHING_VERDICT_SCHEMA}"
    );
    ensure!(
        verdict["snapshot_id"] == snapshot,
        "the matching verdict is for snapshot {}, the served Gold for {snapshot}",
        verdict["snapshot_id"]
    );
    if verdict["passed"] != true {
        bail!("the matching gate refused Silver snapshot {snapshot}; the bake does not start");
    }
    // Root ADR-0265: a verdict that skipped check (b), or ran without the registry, binds no bake.
    ensure!(
        verdict["registry"] == "checked",
        "the matching verdict for {snapshot} did not check the parcel registry (registry {})",
        verdict["registry"]
    );
    let total = verdict["snapshot_parcel_count"].as_u64().unwrap_or(0);
    ensure!(
        total > 0 && verdict["parcels"]["checked"].as_u64() == Some(total),
        "the matching verdict for {snapshot} did not check every parcel of the snapshot"
    );
    Ok(LakehouseBakeSilverSource {
        source_snapshot_id: snapshot.to_owned(),
        matching_verdict: verdict,
        matching_verdict_sha256: format!("{:x}", Sha256::digest(bytes)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(snapshot: &str, passed: bool, checked: u64, total: u64) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema_version": MATCHING_VERDICT_SCHEMA,
            "snapshot_id": snapshot,
            "passed": passed,
            "snapshot_parcel_count": total,
            "parcels": {"passed": passed, "checked": checked},
            "registry": "checked",
        }))
        .unwrap_or_default()
    }

    #[test]
    fn a_verdict_that_did_not_check_the_registry_binds_no_bake() {
        // ADR-0265: --no-registry, a gate that waited, or a verdict from before.
        for registry in [
            serde_json::json!("skipped"),
            serde_json::json!("absent"),
            serde_json::Value::Null,
        ] {
            let mut value: serde_json::Value =
                serde_json::from_slice(&verdict("s1", true, 5, 5)).unwrap_or_default();
            value["registry"] = registry.clone();
            let bytes = serde_json::to_vec(&value).unwrap_or_default();
            assert!(verdict_source("s1", &bytes).is_err(), "{registry}");
        }
        assert!(verdict_source("s1", &verdict("s1", true, 5, 5)).is_ok());
    }

    #[test]
    fn a_passing_verdict_for_the_snapshot_is_bound_with_its_digest() -> anyhow::Result<()> {
        let bytes = verdict("synthetic-2", true, 3, 3);
        let source = verdict_source("synthetic-2", &bytes)?;
        assert_eq!(source.source_snapshot_id, "synthetic-2");
        assert_eq!(
            source.matching_verdict_sha256,
            format!("{:x}", Sha256::digest(&bytes))
        );
        Ok(())
    }

    #[test]
    fn a_refusal_another_snapshot_or_partial_coverage_does_not_start_the_bake() {
        for (bytes, reason) in [
            (verdict("synthetic-2", false, 3, 3), "refused"),
            (verdict("synthetic-1", true, 3, 3), "another snapshot"),
            (verdict("synthetic-2", true, 2, 3), "one sido of three"),
            (b"{}".to_vec(), "no schema"),
        ] {
            assert!(verdict_source("synthetic-2", &bytes).is_err(), "{reason}");
        }
    }

    #[test]
    fn no_bound_snapshot_needs_no_verdict() -> anyhow::Result<()> {
        // Which summaries bind a snapshot is decided by ServedSummary::bound_silver_snapshot and
        // tested with a real admin-shaped v1 summary in lakehouse_tile_bake_tests.rs.
        assert!(silver_source(None)?.is_none());
        Ok(())
    }
}
