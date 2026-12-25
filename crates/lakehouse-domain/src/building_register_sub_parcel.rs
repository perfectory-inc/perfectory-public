//! HUB 부속지번: every other parcel a register's building stands on.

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
    text("mgmt_key"),
    text("register_kind_code"),
    text("register_kind_name"),
    text("sigungu_cd"),
    text("bjdong_cd"),
    text("san_gubun"),
    text("bonbeon"),
    text("bubeon"),
    text("sub_sigungu_cd"),
    text("sub_bjdong_cd"),
    text("sub_san_gubun"),
    text("sub_bonbeon"),
    text("sub_bubeon"),
    text("pnu"),
    // The parcel the building also stands on: the second 지번 of the row.
    text("sub_pnu"),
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

/// Append-only sub-parcel observations, many rows per register. Values stay the provider's text.
///
/// A register's version is the set of its sub-parcel rows of its newest vintage
/// (`keep_ties`); a monthly release appends only the registers whose set changed and a
/// removal marker per vanished register.
pub const SILVER_BUILDING_REGISTER_SUB_PARCEL: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_register_sub_parcel"),
    &["mgmt_key"],
    &["sub_pnu", "mgmt_key"],
    COLUMNS,
);
