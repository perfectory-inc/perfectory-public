//! Where each served parcel's marker stands on the map, one row a parcel.
//!
//! `gold.parcel_marker` holds a point worked out of each row of `gold.parcel_boundary`, so a reader that puts parcels on
//! a map takes a point and not a shape. The shared Gold versions driver works out the parcels whose boundary moved, and
//! appends those whose point did and a removal marker for one that left.
use crate::lakehouse::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat, LakehouseRowKey,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
};

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

const PARCEL_MARKER_COLUMNS: &[LakehouseColumn] = &[
    // Null only on the rows written before the table was kept per place.
    column("place_id", "string", false),
    // The 법정동 the place was born in, which never changes: the build's part.
    column("place_unit", "string", false),
    // The place's current number: a label, which changes while the place stands.
    column("pnu", "string", true),
    // Null for a parcel whose shape is empty.
    column("marker_lon", "double", false),
    column("marker_lat", "double", false),
    column("source_snapshot_id", "string", true),
    column("published_at_utc", "string", true),
];

/// The marker points of the served parcels.
pub const GOLD_PARCEL_MARKER: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.parcel_marker"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["pnu"]),
    },
    columns: PARCEL_MARKER_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu"],
    write_distribution: LakehouseWriteDistribution::Range,
    quality_gates: &[
        "one row per pnu",
        "pnu matches the cadastral grammar",
        "the point lies inside the parcel's boundary",
    ],
    load: LakehouseLoadUnit::Derived,
};
