//! 도로명주소 한글 of juso.go.kr, a month's national file and the daily changes after it: one row per road address with
//! its 대표지번 (`rnaddrkor_*`, `TH_SGCO_RNADR_MST`), and one row per 관련지번, a further lot of an address
//! (`jibun_rnaddrkor_*`, `TH_SGCO_RNADR_LNBR`). The official source of 도로명주소 to parcel: search reads it for a road
//! and a building number.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseRowVersions, LakehouseTableContract,
};

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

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
    ..crate::SILVER_JUSO_ROAD_ADDRESS
};
