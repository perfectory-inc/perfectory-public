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

/// Append-only inspection observations. No `pnu`: a row reaches its
/// parcel through `building_register_key` and the titles' current rows at read.
///
/// A register's rows on one lot are one version (`keep_ties`): a monthly release appends every row of the
/// ones that changed and a removal marker per one that is gone.
pub const SILVER_BUILDING_REGULAR_INSPECTION: LakehouseTableContract =
    hub_release_table(
        crate::TableName::new("silver.building_regular_inspection"),
        &[
            "building_register_key",
            "sigungu_cd",
            "bjdong_cd",
            "bonbeon",
            "bubeon",
        ],
        &["building_register_key"],
        COLUMNS,
    );
