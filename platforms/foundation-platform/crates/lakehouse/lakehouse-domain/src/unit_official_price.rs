//! Unit-indexed reference-date prices derived from the two HUB registers.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};

/// The unit prices stored as versions under the entity's name.
///
/// Root ADR-0317 §5.3; ADR-0626 rule 7: no table name says `versions`. The publisher composes each
/// vintage in `DuckDB` (`build-unit-official-price-versions`, `unit_official_price_stage`) and
/// compares it into this table (root ADR-0317 2026-12-10 addendum): the first vintage is stored
/// whole, then per vintage only the rows of the `(mgm_bldrgst_pk, base_date)` keys whose row
/// changed and a removal marker per vanished key. Any vintage is the newest version of every key at
/// or before it. Basin's table of this name holds the retired Spark join's batches, and its
/// versions are [`SILVER_UNIT_OFFICIAL_PRICE_VERSIONS`], until Basin is switched off.
pub const SILVER_UNIT_OFFICIAL_PRICE: LakehouseTableContract = LakehouseTableContract {
    table_name: "silver.unit_official_price",
    ..SILVER_UNIT_OFFICIAL_PRICE_VERSIONS
};

/// Basin's unit price versions beside the Spark join's batches (root ADR-0317 §5.2).
///
/// The host's one-time migration wrote it, equal per vintage on every column but the load's to the
/// batch Basin's `silver.unit_official_price` holds for it. Lakekeeper holds this shape under the
/// entity's name, [`SILVER_UNIT_OFFICIAL_PRICE`].
pub const SILVER_UNIT_OFFICIAL_PRICE_VERSIONS: LakehouseTableContract = LakehouseTableContract {
    table_name: "silver.unit_official_price_versions",
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // One row per key in a vintage (correction notices resolve before the join); ordered by the
    // vintage, then the commit's instant (a vintage joined again from reloaded sources).
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["mgm_bldrgst_pk", "base_date"],
        newest_first: &["vintage", "ingested_at_utc"],
        removal_column: Some("row_state"),
        keep_ties: false,
    }),
    columns: &[
        LakehouseColumn {
            name: "mgm_bldrgst_pk",
            logical_type: "string",
            required: true,
        },
        LakehouseColumn {
            name: "pnu",
            logical_type: "string",
            required: true,
        },
        // The exclusive unit's names, empty where it has none (`compose.sql`, as the Spark join did):
        // optional as in `silver.building_register_exclusive_unit`, since a required text column may
        // not be empty (`release_compare_stage::check_release`; vintage 202606 holds 11,825,665 rows
        // without a building name).
        LakehouseColumn {
            name: "dong_name",
            logical_type: "string",
            required: false,
        },
        LakehouseColumn {
            name: "ho_name",
            logical_type: "string",
            required: false,
        },
        LakehouseColumn {
            name: "base_date",
            logical_type: "string",
            required: true,
        },
        LakehouseColumn {
            name: "price_won",
            logical_type: "long",
            required: true,
        },
        LakehouseColumn {
            name: "sido",
            logical_type: "string",
            required: true,
        },
        LakehouseColumn {
            name: "vintage",
            logical_type: "string",
            required: true,
        },
        LakehouseColumn {
            name: "source_snapshot_id",
            logical_type: "string",
            required: true,
        },
        LakehouseColumn {
            name: "source_record_id",
            logical_type: "string",
            required: true,
        },
        LakehouseColumn {
            name: "ingested_at_utc",
            logical_type: "timestamp",
            required: true,
        },
        // `removed` on a removal marker (root ADR-0275); null on every joined row.
        LakehouseColumn {
            name: "row_state",
            logical_type: "string",
            required: false,
        },
    ],
    partition_spec: &["vintage"],
    sort_order: &["pnu", "dong_name", "ho_name", "base_date"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "pnu_not_null",
        "vintage_not_null",
        "source_snapshot_id_not_null",
        "source_record_id_not_null",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};
