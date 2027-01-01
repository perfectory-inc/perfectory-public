//! 도로명주소 한글 of juso.go.kr, a month's national file and the daily changes after it: one row per road address with
//! its 대표지번 (`rnaddrkor_*`, `TH_SGCO_RNADR_MST`), and one row per 관련지번, a further lot of an address
//! (`jibun_rnaddrkor_*`, `TH_SGCO_RNADR_LNBR`). The official source of 도로명주소 to parcel: search reads it for a road
//! and a building number.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

const SILVER_JUSO_ROAD_ADDRESS_COLUMNS: &[LakehouseColumn] = &[
    // The 법정동 code, the 산 digit (0 → 1, 1 → 2) and the lot number, 본번 and 부번 in four digits each: the parcel the
    // address stands on, as its source wrote it.
    column("pnu", "string", true),
    // 도로명관리번호, 26 digits: the 시군구 (5) and 읍면동 (3) codes, the road's code (7), 지하 (1), and the building's 본번
    // and 부번 in five digits each.
    column("road_address_management_no", "string", true),
    column("sigungu_code", "string", true),
    // The road's 7-digit code within its 시군구.
    column("road_code", "string", true),
    column("road_name", "string", true),
    // The address is 지하 (`가나대로 지하 12`).
    column("underground", "boolean", true),
    column("building_main_no", "int", true),
    column("building_sub_no", "int", true),
    column("source_record_id", "string", true),
    column("source_snapshot_id", "string", true),
    column("ingested_at_utc", "timestamp", true),
    // `removed` on a removal marker; null on every row the source holds.
    column("row_state", "string", false),
];

/// Every road address and the parcel it stands on.
pub const SILVER_JUSO_ROAD_ADDRESS: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.juso_road_address"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // A release appends only the addresses that changed and a removal marker per vanished one, compared one
    // 시도 (the number's first two digits) at a time; the daily changes are compared for the addresses they name.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["road_address_management_no"],
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: false,
    }),
    columns: SILVER_JUSO_ROAD_ADDRESS_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "road_address_management_no"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "pnu_not_null",
        "road_address_management_no_not_null",
        "road_name_not_null",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        // The 이동사유 of the change that first named the address.
        object_suffix_separator: Some("#"),
    },
};

const SILVER_JUSO_RELATED_LOT_COLUMNS: &[LakehouseColumn] = &[
    // The further lot, written as an address's `pnu` is.
    column("pnu", "string", true),
    column("road_address_management_no", "string", true),
    column("sigungu_code", "string", true),
    column("source_record_id", "string", true),
    column("source_snapshot_id", "string", true),
    column("ingested_at_utc", "timestamp", true),
    // `removed` on a removal marker; null on every row the source holds.
    column("row_state", "string", false),
];

/// Every further lot of a road address; its first lot is the address's own (`silver.juso_road_address`).
pub const SILVER_JUSO_RELATED_LOT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.juso_related_lot"),
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["road_address_management_no", "pnu"],
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: false,
    }),
    columns: SILVER_JUSO_RELATED_LOT_COLUMNS,
    quality_gates: &["pnu_not_null", "road_address_management_no_not_null"],
    ..SILVER_JUSO_ROAD_ADDRESS
};
