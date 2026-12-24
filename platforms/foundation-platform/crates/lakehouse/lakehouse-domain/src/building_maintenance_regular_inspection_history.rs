//! HUB 건축물 정기점검이력: one row per building a regular inspection covered.

use crate::{
    hub_lane_family::hub_release_table,
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const fn text(name: &'static str) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type: "string",
        required: false,
    }
}

const COLUMNS: &[LakehouseColumn] = &[
    // The SHA-256 of the row: 점검실시PK repeats across the buildings one inspection covers
    // (58,343 values over 64,328 rows in the 2026-10 edition).
    text("mgmt_key"),
    text("sigungu_cd"),
    text("bjdong_cd"),
    text("bonbeon"),
    text("bubeon"),
    text("dong_name"),
    text("inspection_key"),
    text("building_register_key"),
    text("inspection_agency_name"),
    text("inspection_start_date"),
    text("processed_date"),
    LakehouseColumn {
        name: "raw_columns",
        logical_type: "array<string>",
        required: true,
    },
    LakehouseColumn {
        name: "vintage",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_record_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_part_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_line_number",
        logical_type: "long",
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
    text("row_state"),
];

/// Append-only inspection observations, keyed by their own content. No `pnu`: a row reaches its
/// parcel through `building_register_key` and the titles' current rows at read.
///
/// A row is its own key: a monthly release appends only rows it has not held and a removal
/// marker per row it no longer holds.
pub const SILVER_BUILDING_MAINTENANCE_REGULAR_INSPECTION_HISTORY: LakehouseTableContract =
    hub_release_table(
        crate::TableName::new("silver.building_maintenance_regular_inspection_history"),
        &["mgmt_key"],
        &["building_register_key", "mgmt_key"],
        COLUMNS,
    );
