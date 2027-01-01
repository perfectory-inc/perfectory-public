//! Columns of the land Silver tables. Moved out of
//! `lakehouse.rs` unchanged.

use super::LakehouseColumn;

// D155 필지별 토지이용계획 속성 CSV 의 열 순서 그대로다. *_name 열은
// 원천이 준 한국어 표기를 손대지 않고 나른다 — 어휘 번역은 소비자(공짱)의 결정이다.
pub(super) const SILVER_LAND_USE_PLAN_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "legal_dong_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "legal_dong_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "ledger_kind_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "ledger_kind_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "jibun",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "drawing_number",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "inclusion_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "inclusion_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "zone_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "zone_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "registered_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "data_reference_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source_sigungu_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "remark",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source_record_id",
        logical_type: "string",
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
    LakehouseColumn {
        name: "row_state",
        logical_type: "string",
        required: false,
    },
];

pub use crate::court_auction::{
    SILVER_COURT_AUCTION_APPRAISAL, SILVER_COURT_AUCTION_APPRAISAL_POINT,
    SILVER_COURT_AUCTION_APPRAISAL_REPORT, SILVER_COURT_AUCTION_CASE,
    SILVER_COURT_AUCTION_CASE_DELIVERY, SILVER_COURT_AUCTION_CASE_FILING,
    SILVER_COURT_AUCTION_CASE_OBJECT, SILVER_COURT_AUCTION_CASE_PARTY,
    SILVER_COURT_AUCTION_CASE_RELATED, SILVER_COURT_AUCTION_CASE_SCHEDULE,
    SILVER_COURT_AUCTION_CODE, SILVER_COURT_AUCTION_DIVIDEND_NOTICE, SILVER_COURT_AUCTION_ITEM,
    SILVER_COURT_AUCTION_ITEM_ANNEX, SILVER_COURT_AUCTION_ITEM_OBJECT,
    SILVER_COURT_AUCTION_ITEM_PHOTO, SILVER_COURT_AUCTION_ITEM_SCHEDULE,
    SILVER_COURT_AUCTION_ITEM_SPEC, SILVER_COURT_AUCTION_SALE_NOTICE,
    SILVER_COURT_AUCTION_SALE_NOTICE_ITEM, SILVER_COURT_AUCTION_SALE_RESULT,
    SILVER_COURT_AUCTION_SURVEY, SILVER_COURT_AUCTION_SURVEY_OBJECT,
    SILVER_COURT_AUCTION_SURVEY_TENANT,
};
pub use crate::employment_insurance_workplace::SILVER_EMPLOYMENT_INSURANCE_WORKPLACE;
pub use crate::industrial_complex_notice::{
    SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT, SILVER_INDUSTRIAL_COMPLEX_NOTICE_DETAIL,
};
pub use crate::industrial_land_sale_notice::{
    SILVER_INDUSTRIAL_LAND_SALE_NOTICE_ATTACHMENT, SILVER_INDUSTRIAL_LAND_SALE_NOTICE_FETCH_ATTEMPT,
};
pub use crate::land_forest_register::SILVER_LAND_FOREST_REGISTER;
pub use crate::land_ownership::SILVER_LAND_OWNERSHIP;
pub use crate::land_right_registration::SILVER_LAND_RIGHT_REGISTRATION;
pub use crate::land_transfer::{SILVER_LAND_TRANSFER, SILVER_LAND_TRANSFER_RELATION};
pub use crate::onbid_public_auction::{
    SILVER_ONBID_ANNOUNCEMENT, SILVER_ONBID_ANNOUNCEMENT_BID_RESULT,
    SILVER_ONBID_ANNOUNCEMENT_DETAIL, SILVER_ONBID_ITEM_BID_INFO, SILVER_ONBID_ITEM_BID_RESULT,
    SILVER_ONBID_REAL_ESTATE_ITEM, SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
    SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
};
pub use crate::parcel_number_change_history::SILVER_PARCEL_NUMBER_CHANGE_HISTORY;
pub use crate::real_transaction::SILVER_REAL_TRANSACTION;
pub use crate::real_transaction_rejected::SILVER_REAL_TRANSACTION_REJECTED;
pub use crate::registered_factory::SILVER_REGISTERED_FACTORY;

// D151 필지별 개별공시지가 CSV 의 열 순서 그대로. 값은 원천 표기
// 그대로 문자열로 나른다 — 형 변환은 소비 투영의 몫이고, 원천이 준 것을 바꾸지 않는다.
pub(super) const SILVER_LAND_INDIVIDUAL_PRICE_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "legal_dong_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "legal_dong_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "special_land_kind_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "special_land_kind_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "jibun",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "base_year",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "base_month",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "price_per_m2",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "announced_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "standard_parcel_flag",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "data_reference_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source_sigungu_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source_record_id",
        logical_type: "string",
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
    LakehouseColumn {
        name: "row_state",
        logical_type: "string",
        required: false,
    },
];

// LMIS 용도지역지구 코드표 (LART_LMISZONE.csv) 열 순서 그대로.
// `parent_ucode` 는 판정 투영이 걸어 올라가는 트리의 간선이라 여기 있어야 하고,
// 원천에 빈 부모(UQA500 등)가 실재하므로 필수로 만들 수 없다.
pub(super) const SILVER_LAND_USE_ZONE_CODES_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "ucode",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "uname",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "division_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "law_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "area_kind",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "law_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "annex_flag",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "enforcement_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "article_no",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "article_sub_no",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "record_seqno",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "parent_ucode",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "deleted_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "deleted_text",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "terms_no",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "first_registered_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "last_updated_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source_record_id",
        logical_type: "string",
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
    LakehouseColumn {
        name: "row_state",
        logical_type: "string",
        required: false,
    },
];
