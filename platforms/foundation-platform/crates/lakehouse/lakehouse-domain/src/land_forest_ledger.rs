//! Named `AL_D003` CSV attributes; forest-ledger fields remain independent of land characteristics.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};

const SILVER_LAND_FOREST_LEDGER_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "legal_dong_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "legal_dong_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "jibun",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "ledger_kind_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "ledger_kind_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "land_category_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "land_category",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "area_m2",
        logical_type: "double",
        required: true,
    },
    LakehouseColumn {
        name: "ownership_kind_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "ownership_kind_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "co_owner_count",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "scale_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "scale_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "data_reference_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source_sigungu_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source_record_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "ingested_at_utc",
        logical_type: "timestamp",
        required: true,
    },
    // `removed` on a removal marker; null on every row the source holds.
    LakehouseColumn {
        name: "row_state",
        logical_type: "string",
        required: false,
    },
];

/// Canonical source attributes without a second parcel geometry.
pub const SILVER_LAND_FOREST_LEDGER: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.land_forest_ledger"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // A release appends only the rows of its changed keys and a removal marker per vanished
    // key; a key's version is every row of its newest release.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["pnu"],
        // Then the commit instant: a vintage loaded again outranks its earlier load.
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: true,
    }),
    columns: SILVER_LAND_FOREST_LEDGER_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "data_reference_date"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["pnu_not_null", "area_m2_not_null"],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        // The kind of the change that first named the row since the last full file.
        object_suffix_separator: Some("#"),
    },
};
