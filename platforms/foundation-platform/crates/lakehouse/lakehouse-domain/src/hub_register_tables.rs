//! The Silver tables of the HUB `|` bulk files, one shape for all of them.
//!
//! A table is its name, the columns its file names and its sort order; the key, the lineage every HUB part lane writes,
//! the removal marker, the version rule and the quality gates are the same for each. The lanes of a family file
//! (`hub_lane_family`) are this shape too, with nothing in code.
//!
//! A row without a provider key of its own takes the SHA-256 of its text as `mgmt_key`: a monthly release then appends
//! only the rows it has not held and a removal marker per row it no longer holds, and repeated rows stay one key's set.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};
use crate::TableName;

/// A column of the provider's text, null when the file leaves it empty.
pub const fn text(name: &'static str) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type: "string",
        required: false,
    }
}

/// A column the export writes itself on every row.
pub const fn written(name: &'static str, logical_type: &'static str) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required: true,
    }
}

/// What the export writes after the named columns.
pub const LINEAGE: [LakehouseColumn; 7] = [
    written("raw_columns", "array<string>"),
    written("vintage", "string"),
    written("source_record_id", "string"),
    written("source_part_id", "string"),
    written("source_line_number", "long"),
    written("source_snapshot_id", "string"),
    written("ingested_at_utc", "timestamp"),
];

/// `removed` on a removal marker; null on every row the source holds.
pub const REMOVAL: &str = "row_state";

/// `mgmt_key`, the named columns, the lineage and the removal marker.
macro_rules! register_columns {
    ($($name:literal),* $(,)?) => {
        &[
            text("mgmt_key"),
            $(text($name),)*
            LINEAGE[0], LINEAGE[1], LINEAGE[2], LINEAGE[3], LINEAGE[4], LINEAGE[5], LINEAGE[6],
            text(REMOVAL),
        ]
    };
}

/// The append-only table of one HUB file. A monthly release appends only its changed keys and a removal marker per
/// vanished key; a key's version is its newest vintage's rows.
pub const fn register_table(
    table_name: TableName,
    columns: &'static [LakehouseColumn],
    sort_order: &'static [&'static str],
) -> LakehouseTableContract {
    LakehouseTableContract {
        table_name,
        layer: LakehouseLayer::Silver,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Canonical,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
            key: &["mgmt_key"],
            newest_first: &["vintage", "ingested_at_utc"],
            removal_column: Some(REMOVAL),
            keep_ties: true,
        }),
        columns,
        partition_spec: &["vintage"],
        sort_order,
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: &[
            "append_only",
            "raw_columns_not_null",
            "vintage_not_null",
            "source_part_id_not_null",
        ],
        load: LakehouseLoadUnit::Object {
            column: "source_part_id",
            object_prefix: None,
            object_suffix_separator: None,
        },
    }
}

/// HUB 월별 건물 에너지(전기·가스): each 지번's usage rows of one month.
///
/// Append-only monthly 전기 usage rows by 지번. Values stay the provider's text.
///
/// `mgmt_key`: `use_ym|시군구|법정동|대지구분|번|지`: the provider names no key; a 지번's rows of a month are one version (its 순번 is
/// not stable between publications).
///
/// One release is one usage month: it appends only the 지번 of that month whose rows changed and a removal marker per 지번
/// of that month it no longer holds; other months are not compared (`bucket_scope` release). A later publication of a
/// month outranks the earlier by its vintage.
pub const SILVER_BUILDING_ENERGY_MONTHLY_ELECTRICITY: LakehouseTableContract = register_table(
    TableName::new("silver.building_energy_monthly_electricity"),
    register_columns![
        "use_ym",
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "usage_amount",
        "pnu",
    ],
    &["pnu", "use_ym"],
);

/// HUB 월별 건물 에너지(전기·가스): each 지번's usage rows of one month.
///
/// Append-only monthly 가스 usage rows by 지번. Values stay the provider's text.
///
/// `mgmt_key`: `use_ym|시군구|법정동|대지구분|번|지`: the provider names no key; a 지번's rows of a month are one version (its 순번 is
/// not stable between publications).
///
/// One release is one usage month: it appends only the 지번 of that month whose rows changed and a removal marker per 지번
/// of that month it no longer holds; other months are not compared (`bucket_scope` release). A later publication of a
/// month outranks the earlier by its vintage.
pub const SILVER_BUILDING_ENERGY_MONTHLY_GAS: LakehouseTableContract = register_table(
    TableName::new("silver.building_energy_monthly_gas"),
    register_columns![
        "use_ym",
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "usage_amount",
        "pnu",
    ],
    &["pnu", "use_ym"],
);

/// HUB 건축물 정기점검이력: one row per building a regular inspection covered.
///
/// Append-only inspection observations, keyed by their own content. No `pnu`: a row reaches its parcel through
/// `building_register_key` and the titles' current rows at read.
///
/// `mgmt_key`: The SHA-256 of the row: 점검실시PK repeats across the buildings one inspection covers (58,343 values over
/// 64,328 rows in the 2026-10 edition).
pub const SILVER_BUILDING_MAINTENANCE_REGULAR_INSPECTION_HISTORY: LakehouseTableContract =
    register_table(
        TableName::new("silver.building_maintenance_regular_inspection_history"),
        register_columns![
            "sigungu_cd",
            "bjdong_cd",
            "bonbeon",
            "bubeon",
            "dong_name",
            "inspection_key",
            "building_register_key",
            "inspection_agency_name",
            "inspection_start_date",
            "processed_date",
        ],
        &["building_register_key", "mgmt_key"],
    );

/// HUB 건축인허가 부설주차장: one row per annex parking parcel of a permit.
///
/// Append-only annex parking observations, keyed by their own content. Values stay the provider's text.
///
/// `mgmt_key`: The SHA-256 of the row: one permit holds several annex rows, so 관리허가대장PK does not part them.
pub const SILVER_BUILDING_PERMIT_ANNEX_PARKING: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_annex_parking"),
    register_columns![
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "permit_mgmt_key",
        "land_category_code",
        "land_category_name",
        "related_jibun_name",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 건축인허가 기본개요: one row per permit, with the dates of its life.
///
/// Append-only permit observations. Values stay the provider's text: dates are `YYYYMMDD` or empty.
///
/// A monthly release appends only its changed permits and a removal marker per vanished permit; a permit's version is
/// its newest vintage's rows.
pub const SILVER_BUILDING_PERMIT_BASIS_OUTLINE: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_basis_outline"),
    register_columns![
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "arch_kind_code",
        "arch_kind_name",
        "main_purpose_code",
        "main_purpose_name",
        "plot_area_m2",
        "building_area_m2",
        "total_floor_area_m2",
        "permit_date",
        "start_scheduled_date",
        "start_delayed_date",
        "start_actual_date",
        "use_approval_date",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 건축인허가 동별개요: one row per building (동) of a permit, its purpose, structure and areas.
///
/// Append-only building (동) observations of permits. Values stay the provider's text.
///
/// `mgmt_key`: 관리동별개요PK: filled and distinct on every row of the 2026-10 edition.
///
/// A monthly release appends only its changed buildings and a removal marker per vanished building; a building's
/// version is its newest vintage's rows.
pub const SILVER_BUILDING_PERMIT_BUILDING_OUTLINE: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_building_outline"),
    register_columns![
        "permit_mgmt_key",
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "main_annex_code",
        "main_annex_name",
        "main_purpose_code",
        "main_purpose_name",
        "unit_count",
        "family_count",
        "household_count",
        "structure_code",
        "structure_name",
        "roof_code",
        "roof_name",
        "building_area_m2",
        "total_floor_area_m2",
        "far_floor_area_m2",
        "passenger_elevator_count",
        "emergency_elevator_count",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 철거멸실관리대장: one row per demolition or loss report, the end of a building.
///
/// Append-only demolition observations, keyed by their own content. Values stay the provider's text.
///
/// `mgmt_key`: The SHA-256 of the row: the provider's 관리번호 column is empty on every row.
pub const SILVER_BUILDING_PERMIT_DEMOLITION_LOSS: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_demolition_loss"),
    register_columns![
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "demolition_kind_code",
        "demolition_kind_name",
        "demolition_start_date",
        "demolition_end_date",
        "demolition_loss_date",
        "total_floor_area_m2",
        "building_count",
        "main_purpose_code",
        "main_purpose_name",
        "structure_code",
        "structure_name",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 건축인허가 층별개요: one row per floor of a permitted building, its purpose, structure and area.
///
/// Append-only floor observations of permitted buildings. Values stay the provider's text.
///
/// `mgmt_key`: 관리층별개요PK: filled and distinct on every row of the 2026-10 edition.
///
/// A monthly release appends only its changed floors and a removal marker per vanished floor; a floor's version is its
/// newest vintage's rows.
pub const SILVER_BUILDING_PERMIT_FLOOR_OVERVIEW: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_floor_overview"),
    register_columns![
        "building_mgmt_key",
        "permit_mgmt_key",
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "structure_code",
        "structure_name",
        "main_purpose_code",
        "main_purpose_name",
        "floor_no",
        "floor_area_m2",
        "floor_kind_code",
        "floor_kind_name",
        "arch_kind_code",
        "arch_kind_name",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 건축인허가 대수선: one row per repaired structural part of a permit.
///
/// Append-only major-repair observations, keyed by their own content. Values stay the provider's text.
///
/// `mgmt_key`: The SHA-256 of the row: the provider's 관리허가대장PK repeats across a permit's rows.
pub const SILVER_BUILDING_PERMIT_MAJOR_REPAIR: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_major_repair"),
    register_columns![
        "permit_mgmt_key",
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "major_repair_kind_code",
        "major_repair_kind_name",
        "major_repair_change_code",
        "major_repair_change_name",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 건축인허가 주차장: one row per permit, its parking spaces by kind.
///
/// Append-only permit parking observations, keyed by 관리허가대장PK. Values stay the provider's text.
///
/// A monthly release appends only the permits whose row changed and a removal marker per permit it no longer holds.
pub const SILVER_BUILDING_PERMIT_PARKING: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_parking"),
    register_columns![
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "indoor_self_parking_count",
        "indoor_self_parking_area_m2",
        "outdoor_self_parking_count",
        "outdoor_self_parking_area_m2",
        "indoor_mechanical_parking_count",
        "indoor_mechanical_parking_area_m2",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 건축인허가 대지위치: one row per parcel a permit or a building stands on, the representative one marked.
///
/// Append-only site-parcel observations of permits and buildings. Values stay the provider's text.
///
/// `mgmt_key`: 관리대지위치관리번호: filled and distinct on every row of the 2026-10 edition.
///
/// A monthly release appends only its changed site rows and a removal marker per vanished one; a site row's version is
/// its newest vintage's rows.
pub const SILVER_BUILDING_PERMIT_SITE_LOCATION: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_site_location"),
    register_columns![
        "permit_mgmt_key",
        "building_mgmt_key",
        "representative_flag",
        "sigungu_cd",
        "main_building_code",
        "main_building_name",
        "admin_dong_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "land_category_code",
        "land_category_name",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 공작물관리대장: one row per reported structure (retaining wall, chimney, tank...) on a site.
///
/// Append-only structure-ledger observations, keyed by their own content. Values stay the provider's text.
///
/// `mgmt_key`: The SHA-256 of the row: the provider's 관리허가대장PK repeats across a permit's rows.
pub const SILVER_BUILDING_PERMIT_STRUCTURE_LEDGER: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_structure_ledger"),
    register_columns![
        "permit_mgmt_key",
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "land_category_code",
        "land_category_name",
        "zone_code",
        "district_code",
        "precinct_code",
        "zone_name",
        "district_name",
        "precinct_name",
        "facility_kind_code",
        "facility_kind_name",
        "structure_code",
        "structure_name",
        "length",
        "height",
        "area_m2",
        "building_coverage_ratio",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 건축인허가 가설건축물: one row per temporary building report on a site.
///
/// Append-only temporary-building observations, keyed by their own content. Values stay the provider's text.
///
/// `mgmt_key`: The SHA-256 of the row: the provider's 관리허가대장PK repeats across a permit's rows.
pub const SILVER_BUILDING_PERMIT_TEMPORARY_BUILDING: LakehouseTableContract = register_table(
    TableName::new("silver.building_permit_temporary_building"),
    register_columns![
        "permit_mgmt_key",
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "whole_building_area_m2",
        "whole_floor_area_m2",
        "plot_area_m2",
        "existence_expiry_date",
        "structure_code",
        "structure_name",
        "main_purpose_code",
        "main_purpose_name",
        "building_area_m2",
        "total_floor_area_m2",
        "ground_floor_count",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB exclusive-unit observations bridging management keys and unit labels.
///
/// Append-only observations; management-key and unit-label uniqueness are not assumed.
///
/// A monthly release appends only its changed units and a removal marker per vanished unit; a unit's version is its
/// newest vintage's rows, and of a vintage loaded again, the later commit's.
pub const SILVER_BUILDING_REGISTER_EXCLUSIVE_UNIT: LakehouseTableContract = register_table(
    TableName::new("silver.building_register_exclusive_unit"),
    register_columns![
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "dong_name",
        "ho_name",
        "floor_kind",
        "floor_no",
        "pnu",
    ],
    &["pnu", "mgmt_key", "dong_name", "ho_name"],
);

/// HUB 총괄표제부: one row per site of several buildings, with the site totals.
///
/// Append-only site observations. Values stay the provider's text: dates are `YYYYMMDD` or empty.
///
/// A monthly release appends only its changed sites and a removal marker per vanished site; a site's version is its
/// newest vintage's rows.
pub const SILVER_BUILDING_REGISTER_MASTER: LakehouseTableContract = register_table(
    TableName::new("silver.building_register_master"),
    register_columns![
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "plot_area_m2",
        "building_area_m2",
        "total_floor_area_m2",
        "main_purpose_code",
        "main_purpose_name",
        "main_building_count",
        "annex_building_count",
        "parking_count",
        "permit_date",
        "start_date",
        "use_approval_date",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);

/// HUB 부속지번: every other parcel a register's building stands on.
///
/// Append-only sub-parcel observations, many rows per register. Values stay the provider's text.
///
/// A register's version is the set of its sub-parcel rows of its newest vintage (`keep_ties`); a monthly release appends
/// only the registers whose set changed and a removal marker per vanished register.
pub const SILVER_BUILDING_REGISTER_SUB_PARCEL: LakehouseTableContract = register_table(
    TableName::new("silver.building_register_sub_parcel"),
    register_columns![
        "register_kind_code",
        "register_kind_name",
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "sub_sigungu_cd",
        "sub_bjdong_cd",
        "sub_san_gubun",
        "sub_bonbeon",
        "sub_bubeon",
        "pnu",
        // The parcel the building also stands on: the second 지번 of the row.
        "sub_pnu",
    ],
    &["sub_pnu", "mgmt_key"],
);

/// HUB 주택인허가 기본개요: one row per housing project approval, with the dates of its life.
///
/// Append-only housing approval observations. Values stay the provider's text: dates are `YYYYMMDD` or empty.
///
/// A monthly release appends only its changed approvals and a removal marker per vanished approval; an approval's
/// version is its newest vintage's rows.
pub const SILVER_HOUSING_PERMIT_BASIS_OUTLINE: LakehouseTableContract = register_table(
    TableName::new("silver.housing_permit_basis_outline"),
    register_columns![
        "sigungu_cd",
        "bjdong_cd",
        "san_gubun",
        "bonbeon",
        "bubeon",
        "purpose_code",
        "purpose_name",
        "structure_code",
        "structure_name",
        "main_building_count",
        "total_floor_area_m2",
        "total_household_count",
        "approval_date",
        "start_scheduled_date",
        "start_actual_date",
        "use_inspection_scheduled_date",
        "use_inspection_date",
        "pnu",
    ],
    &["pnu", "mgmt_key"],
);
