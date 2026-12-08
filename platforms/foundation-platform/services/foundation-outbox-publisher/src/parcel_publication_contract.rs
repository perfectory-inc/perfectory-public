//! The quality report a parcel publication carries, checked before it is published.

use anyhow::bail;
use serde::{Deserialize, Serialize};

pub const QUALITY_SCHEMA_VERSION: &str = "foundation-platform.parcel_publication_quality.v1";
// v2: repair runs on both sides of the reprojection. The mirror's CHECK guards validity in
// EPSG:5179, and ST_Transform can re-introduce self-intersection into a geometry that was
// valid in 4326 — measured 2026-09-05 on silver-handoff object 30563-109, which failed the
// national load at 13.87M rows under v1's pre-transform-only repair.
pub const GEOMETRY_REPAIR_STRATEGY: &str = "postgis-make-valid-both-sides-of-transform-v2";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParcelPublicationQuality {
    pub schema_version: String,
    pub object_count: u64,
    pub expected_row_count: u64,
    pub loaded_row_count: u64,
    pub invalid_srid_count: u64,
    pub invalid_geometry_count: u64,
    pub empty_geometry_count: u64,
    pub nonpositive_area_count: u64,
    pub source_srid: String,
    pub target_srid: String,
    pub geometry_repair_strategy: String,
}

pub fn verify_quality_report(
    evidence_schema_version: &str,
    source_row_count: i64,
    quality: &ParcelPublicationQuality,
) -> anyhow::Result<()> {
    let expected_rows = u64::try_from(source_row_count)
        .map_err(|_| anyhow::anyhow!("sealed parcel source row count must be positive"))?;
    if evidence_schema_version != QUALITY_SCHEMA_VERSION
        || quality.schema_version != QUALITY_SCHEMA_VERSION
        || quality.object_count == 0
        || quality.expected_row_count != expected_rows
        || quality.loaded_row_count != expected_rows
        || quality.invalid_srid_count != 0
        || quality.invalid_geometry_count != 0
        || quality.empty_geometry_count != 0
        || quality.nonpositive_area_count != 0
        || quality.source_srid != "EPSG:4326"
        || quality.target_srid != "EPSG:5179"
        || quality.geometry_repair_strategy != GEOMETRY_REPAIR_STRATEGY
    {
        bail!(
            "parcel source evidence does not carry the complete zero-defect {QUALITY_SCHEMA_VERSION} quality report"
        );
    }
    Ok(())
}
