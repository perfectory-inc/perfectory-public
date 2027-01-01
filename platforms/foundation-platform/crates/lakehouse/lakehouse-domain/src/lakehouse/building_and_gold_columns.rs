//! Columns of the building register and complex Silver tables and the complex Gold tables. Moved
//! out of `lakehouse.rs` unchanged.

use super::LakehouseColumn;
use crate::registered_factory::column;

pub(super) const SILVER_BUILDING_REGISTER_FLOORS_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "floor_row_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "mgm_bldrgst_pk",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "floor_type_code_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "floor_type_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "floor_number_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "floor_label_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "structure_code_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "structure_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "structure_detail_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "usage_code_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "usage_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "usage_detail_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "area_m2",
        logical_type: "double",
        required: false,
    },
    LakehouseColumn {
        name: "area_m2_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "area_excluded_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "main_or_annex_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "floor_kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "floor_number",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "floor_index",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "floor_display_ko",
        logical_type: "string",
        required: false,
    },
    column("normalization_status", "string", true),
    column("normalization_reason", "string", true),
    column("source_record_id", "string", true),
    column("source_snapshot_id", "string", true),
    column("bronze_object_key", "string", true),
    column("source_line_number", "long", false),
    column("valid_from_utc", "timestamp", true),
    column("valid_to_utc", "timestamp", false),
    column("ingested_at_utc", "timestamp", true),
    // `removed` on a removal marker; null on every row the source holds.
    column("row_state", "string", false),
];

pub(super) const SILVER_BUILDING_REGISTER_UNITS_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "unit_row_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "mgm_bldrgst_pk",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "register_parcel_key",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "dong_join_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "dong_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "unit_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "unit_number",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "unit_label_ko",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "unit_designation",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "unit_designation_normalized",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "floor_kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "floor_index",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "floor_number",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "building_mgm_bldrgst_pk",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "building_link_method",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "building_link_source_record_id",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "building_link_input_sha256",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "building_link_reason",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "building_main_or_annex",
        logical_type: "string",
        required: false,
    },
    column("normalization_status", "string", true),
    column("normalization_reason", "string", true),
    column("normalization_application_id", "string", false),
    column("source_record_id", "string", false),
    column("source_snapshot_id", "string", true),
    column("bronze_object_key", "string", true),
    column("source_line_number", "long", false),
    column("valid_from_utc", "timestamp", true),
    column("ingested_at_utc", "timestamp", true),
    // `removed` on a removal marker; null on every row the source holds.
    column("row_state", "string", false),
];

pub(super) const SILVER_BUILDING_REGISTER_UNIT_AREAS_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "area_row_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "mgm_bldrgst_pk",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "register_kind_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "register_type_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "register_parcel_key",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "dong_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "unit_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "unit_designation",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "floor_kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "floor_index",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "floor_number",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "floor_label_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "area_kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "area_kind_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "main_or_annex_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "structure_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "usage_code_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "usage_name_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "usage_detail_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "area_m2",
        logical_type: "double",
        required: false,
    },
    LakehouseColumn {
        name: "area_m2_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "created_date_raw",
        logical_type: "string",
        required: false,
    },
    column("normalization_status", "string", true),
    column("normalization_reason", "string", true),
    column("source_record_id", "string", false),
    column("source_snapshot_id", "string", true),
    column("bronze_object_key", "string", true),
    column("source_line_number", "long", false),
    column("valid_from_utc", "timestamp", true),
    column("ingested_at_utc", "timestamp", true),
    // `removed` on a removal marker; null on every row the source holds.
    column("row_state", "string", false),
    // The handoff part the row was loaded from: the table's load identity (as in the part
    // lanes; required like every load column). A release loaded whole is one part named by
    // its run, which the migration backfills on older rows.
    column("source_part_id", "string", true),
];
