//! The industrial complex, parcel, land and building register table contracts. Moved out of
//! `lakehouse.rs` unchanged.

use super::building_and_gold_columns::GOLD_INDUSTRIAL_COMPLEX_PROFILE_COLUMNS;
use super::{
    LakehouseCurrentRowLatest, LakehouseEditionRead, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowKey, LakehouseRowVersions, LakehouseServingRole,
    LakehouseTableContract, LakehouseWriteDistribution, SILVER_INDUSTRIAL_COMPLEXES_COLUMNS,
    SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES_COLUMNS, SILVER_LAND_INDIVIDUAL_PRICE_COLUMNS,
    SILVER_LAND_USE_PLAN_COLUMNS, SILVER_LAND_USE_ZONE_CODES_COLUMNS,
};

/// Canonical Silver table for industrial complex facts.
pub const SILVER_INDUSTRIAL_COMPLEXES: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.industrial_complex"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: Some("valid_to_utc IS NULL"),
    // Every load appends a whole version and leaves the earlier ones (append-only); a re-load of
    // the same source snapshot is a newer version of the same row, not a second complex.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["official_complex_code"],
        newest_first: &["valid_from_utc", "ingested_at_utc"],
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: SILVER_INDUSTRIAL_COMPLEXES_COLUMNS,
    // The snapshot, not the province. `sido_code` cannot partition a table that admits a row
    // without one, and this table is loaded, re-read, and superseded one monthly snapshot at a
    // time — `source_snapshot_id` is required, single-valued per load, and already the predicate
    // the Iceberg read-back filters on. The `bucket(32, complex_id)` fan-out went with it: 1,442
    // rows per snapshot is 45 rows a bucket, which is file overhead rather than pruning.
    partition_spec: &["source_snapshot_id"],
    sort_order: &["complex_name_normalized", "official_complex_code"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "(official_complex_code, source_snapshot_id, ingested_at_utc) unique",
        "complex_name non-empty",
        "complex_kind is a supported domain wire value",
        "official_area_sqm > 0 when present",
        "lot_sales_status is a supported domain wire value when present",
        "development_progress_percent is between 0 and 100 when present",
        "business_period_start_month and business_period_end_month are present together",
        "business_period months are yyyy-MM",
        "current_row_latest leaves one current row per official_complex_code",
    ],
    // 2026-09-01 실측: 1,442개 값이 한 객체에서 나왔다. 값은 접두사 + 객체키 + `#` + 단지코드다.
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: Some("foundation-platform:bronze:"),
        object_suffix_separator: Some("#"),
    },
};

/// Canonical Silver `GeoParquet` table for industrial complex boundaries.
pub const SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.industrial_complex_boundary"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::GeoParquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Editions {
        edition_column: "source_snapshot_id",
        newest_first: &["valid_from_utc"],
        per: &[],
        read: LakehouseEditionRead::Newest,
    },
    columns: SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES_COLUMNS,
    // No partitions. 1,343 rows in 8 MB were split across 371 partitions, one file each, twenty
    // kilobytes apiece — a layout compaction cannot repair, because it may only merge within a
    // partition and every partition already held one file. Databricks puts the threshold for
    // partitioning at a terabyte and calls a partition under a gigabyte over-partitioned; this
    // table is four orders of magnitude below the first number. The sort order below carries what
    // pruning there is to carry.
    partition_spec: &[],
    sort_order: &["complex_id", "boundary_kind", "valid_from_utc"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "geometry_srid = 5186",
        "bbox min/max ordering is valid",
        "centroid is inside bbox",
        "geometry_wkb is valid polygon or multipolygon",
        "active official boundary is at most one per complex_id",
        "geometry_checksum_sha256 is 64 lowercase hex",
    ],
    // 2026-09-01 실측: 값 1개, 이미 객체키 그대로다.
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

/// Canonical Silver table for per-parcel land-use plan designations.
///
/// One row is one (필지, 용도지역지구, 저촉여부) designation from the D155 attribute CSV.
/// 접함(3) rows are preserved here and excluded only by the zoning projection — the source
/// is carried whole, the judgment happens downstream.
pub const SILVER_LAND_USE_PLAN: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.land_use_plan"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // A release appends only the rows of its changed keys and a removal marker per vanished
    // key; a parcel's designations are every row of its newest release.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["pnu"],
        // Then the commit instant: a vintage loaded again outranks its earlier load.
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: true,
    }),
    columns: SILVER_LAND_USE_PLAN_COLUMNS,
    // 무분할: 필지 경계 40M 이 무분할로 파일 15개였다. 2.6억이라도
    // pnu 정렬이 파일 min/max 로 범위 읽기를 건너뛰게 한다. 시도 분할은 열이 접두사(pnu 앞
    // 두 자리)로 이미 존재한다.
    partition_spec: &[],
    sort_order: &["pnu", "zone_code"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "pnu_not_null",
        "zone_code_not_null",
        "inclusion_code_not_null",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

/// Canonical Silver table for per-parcel official land price assessments.
pub const SILVER_LAND_INDIVIDUAL_PRICE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.land_individual_price"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // Every year's prices, each year as its own newest edition tells it: a release states one
    // year and appends the rows of its changed keys and a removal marker per key of that year it
    // no longer holds. A lot is priced again within the year when it is split (July 1st), so the
    // month is in the key.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["pnu", "base_year", "base_month"],
        // Then the commit instant: a vintage loaded again outranks its earlier load.
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: true,
    }),
    columns: SILVER_LAND_INDIVIDUAL_PRICE_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "base_year", "base_month"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "pnu_not_null",
        "base_year_not_null",
        "price_per_m2_not_null",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

/// Canonical Silver table for the LMIS land-use zone code tree.
///
/// 1,270 rows measured 2026-09-05. `parent_ucode` edges are what the zoning projection walks
/// to reach the anchor set — the mapping is the tree, not a hand-written list.
pub const SILVER_LAND_USE_ZONE_CODES: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.land_use_zone_code"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // A release appends only its changed codes and a removal marker per vanished code. Its
    // source_snapshot_id is the file's name and checksum, not a date, so the load that
    // wrote a row orders the versions; one load is one ingest instant.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["ucode"],
        newest_first: &["ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: true,
    }),
    columns: SILVER_LAND_USE_ZONE_CODES_COLUMNS,
    partition_spec: &[],
    sort_order: &["ucode"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["ucode_not_null", "uname_not_null"],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

/// Gold projection for API list/detail and consumer read models.
pub const GOLD_INDUSTRIAL_COMPLEX_PROFILE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.industrial_complex_profile"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["complex_id"]),
    },
    columns: GOLD_INDUSTRIAL_COMPLEX_PROFILE_COLUMNS,
    // Follows the canonical table it projects: the snapshot the rows were published
    // from.
    partition_spec: &["source_snapshot_id"],
    sort_order: &["name", "complex_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "one active row per complex_id",
        "parcel_count is non-negative",
        "iceberg_snapshot_id is present",
        "published_at_utc is present",
    ],
    // silver.industrial_complex 에서 파생.
    load: LakehouseLoadUnit::Derived,
};
