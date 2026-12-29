//! One row per PNU for independently published buildings, floors and units.
use crate::lakehouse::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat, LakehouseRowKey,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
};

const COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    // What the registers say of all its buildings together. Null where no building of its own speaks for them.
    LakehouseColumn {
        name: "site_json",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "buildings_json",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "unlinked_units_json",
        logical_type: "string",
        required: true,
    },
    // The place of the building's parcel, by which the row is kept and its document packed. Every row has one; nullable, as the column was added late.
    LakehouseColumn {
        name: "place_id",
        logical_type: "string",
        required: false,
    },
    // `by_pnu_kind::PLACE_RESOLVER_COLUMNS`.
    LakehouseColumn {
        name: "place_unit",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "place_code_until",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "row_digest",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "string",
        required: true,
    },
];
/// Gold building-panel projection, including explicitly unlinked units.
pub const GOLD_BUILDING_PANEL: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.building_panel"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["pnu"]),
        // Its versions table, built on AWS by the publisher's DuckDB, the building profile, the word
        // of the parcel profile (owner 12-10).
        twin: Some("gold.building_profile"),
    },
    columns: COLUMNS,
    partition_spec: &["source_snapshot_id"],
    sort_order: &["pnu"],
    write_distribution: LakehouseWriteDistribution::Range,
    quality_gates: &[
        "one row per pnu",
        "pnu matches the cadastral grammar",
        "nested identities are unique",
        "unlinked units remain visible",
        "row_digest contains content only",
        "published_at_utc is present",
    ],
    load: LakehouseLoadUnit::Derived,
};
