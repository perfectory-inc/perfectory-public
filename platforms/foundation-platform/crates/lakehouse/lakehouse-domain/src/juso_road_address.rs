//! The road addresses of juso.go.kr: one row per address, with the parcel its lot number names. The
//! rows start from the 주소정보 전자지도 base (`TL_SPBD_BULD`, its road name from `TL_SPRD_MANAGE` of the
//! same 시도) and follow the daily changes of 도로명주소 한글 (`TH_SGCO_RNADR_MST`). The official source of 도로명주소 to parcel: search reads it for a road and a building number.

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
    // `SIG_CD` `EMD_CD` `LI_CD`, the 산 digit (`MNTN_YN` 0 → 1, 1 → 2) and the lot number `LNBR_MNNM`
    // `LNBR_SLNO`, each four digits: the parcel the address stands on, as its source wrote it.
    column("pnu", "string", true),
    // 도로명관리번호, 26 digits: `SIG_CD` `EMD_CD` `RN_CD` `BULD_SE_CD`, then `BULD_MNNM` and `BULD_SLNO` in five
    // digits each. The base writes no such number, but its parts; the daily changes write it. The buildings of an
    // address (10,684,580 of 6,414,625, the 202610 base) all name one lot.
    column("road_address_management_no", "string", true),
    column("sigungu_code", "string", true),
    // `RN_CD`: the road's 7-digit code within its 시군구.
    column("road_code", "string", true),
    // `RN` of the road section with the building's `SIG_CD` and `RN_CD`.
    column("road_name", "string", true),
    // `BULD_SE_CD` 1: the address is 지하 (`가나대로 지하 12`).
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
