//! One row per PNU for independently published buildings, floors and units (ADR-0100).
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
    // The building's parcel's place, decided once at the build by the one resolver
    // (`place_id_join`, root ADR-0646 step 2): the by-PNU bake keys its packs by it (ADR-0646 PR 6).
    // Null for a PNU the bridge does not place.
    LakehouseColumn {
        name: "place_id",
        logical_type: "string",
        required: false,
    },
    // The resolver's columns beside the id (`place_id_join::fill_place_units`, ADR-0646 §6.3).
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
        // Root ADR-0626 rule 7: its versions table, built on AWS by the publisher's DuckDB (root
        // ADR-0646 PR 4a, W138), the building profile, the word of the parcel profile (owner 12-10).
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
