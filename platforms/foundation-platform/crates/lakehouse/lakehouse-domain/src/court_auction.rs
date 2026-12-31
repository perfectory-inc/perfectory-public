//! 법원경매정보 (courtauction.go.kr) list rows, keyed to a PNU found from their address.
//!
//! One row per 물건 (court office, case, property and item sequence) as the site's two list searches
//! give it: the open-item search and the sale-result search. A load appends the rows of keys whose
//! content changed; the item table also marks a key that left a complete pass. Values
//! only: codes stay codes.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseEditionRead, LakehouseLayer,
    LakehouseLoadUnit, LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole,
    LakehouseTableContract, LakehouseWriteDistribution,
};

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

/// The columns both searches give, in one order.
macro_rules! court_auction_columns {
    ($($extra:expr),* $(,)?) => {
        &[
            // Key: boCd, saNo, maemulSer, mokmulSer.
            column("court_office_code", "string", true),
            column("case_no", "string", true),
            column("property_seq", "int", true),
            column("item_seq", "int", true),
            column("user_case_no", "string", false),
            column("court_name", "string", false),
            column("department_name", "string", false),
            column("appraisal_amount_krw", "long", false),
            column("minimum_bid_price_krw", "long", false),
            column("sale_date", "date", false),
            column("sale_time_raw", "string", false),
            column("sale_decision_date", "date", false),
            column("sale_place", "string", false),
            column("failed_bid_count", "int", false),
            // 매각가; null while unsold (the site writes 0).
            column("sale_amount_krw", "long", false),
            column("case_status_code", "string", false),
            column("item_status_code", "string", false),
            column("item_in_progress_yn", "string", false),
            column("usage_lcls_code", "string", false),
            column("usage_mcls_code", "string", false),
            column("usage_scls_code", "string", false),
            column("address_sido_name", "string", false),
            column("address_sigungu_name", "string", false),
            column("address_dong_name", "string", false),
            column("address_ri_name", "string", false),
            column("representative_lot_raw", "string", false),
            column("road_name", "string", false),
            column("building_no_raw", "string", false),
            column("building_name", "string", false),
            column("print_address_raw", "string", false),
            column("pnu", "string", false),
            column("pnu_basis", "string", false),
            column("pnu_unresolved_reason", "string", false),
            // The lot the building register gives a `road_address_official` row, when the parcel edition no longer
            // holds it; null on every other row.
            column("register_pnu", "string", false),
            column("pnu_candidate_count", "int", false),
            column("legal_dong_code", "string", false),
            column("wgs84_x", "double", false),
            column("wgs84_y", "double", false),
            column("source_record_id", "string", true),
            column("source_line_number", "int", true),
            column("source_snapshot_id", "string", true),
            column("ingested_at_utc", "timestamp", true),
            $($extra,)*
        ]
    };
}

const KEY: &[&str] = &["court_office_code", "case_no", "property_seq", "item_seq"];

const SILVER_COURT_AUCTION_ITEM_COLUMNS: &[LakehouseColumn] = court_auction_columns!(
    // `removed` on a removal marker; null on every row the source holds.
    column("row_state", "string", false),
    // The PNU the row's own legal-dong code and lot name, before the resolver.
    column("source_code_pnu_raw", "string", false),
    // What the property's coming sale is held under; every row of a property says the same.
    column("item_usage_code", "string", false),
    column("bid_kind_code", "string", false),
    column("bid_start_date", "date", false),
    column("bid_end_date", "date", false),
    column("item_remarks", "string", false),
);

const SILVER_COURT_AUCTION_SALE_RESULT_COLUMNS: &[LakehouseColumn] = court_auction_columns!();

/// The open items of the site's item search, as their content changes.
pub const SILVER_COURT_AUCTION_ITEM: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_item"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: KEY,
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: false,
    }),
    columns: SILVER_COURT_AUCTION_ITEM_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "court_office_code", "case_no"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "pnu is set exactly when pnu_basis is set and pnu_unresolved_reason is not",
        "(court_office_code, case_no, property_seq, item_seq, source_snapshot_id) unique",
        "removal markers only from a complete pass",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

/// The rows of the site's sale-result search, as their content changes.
pub const SILVER_COURT_AUCTION_SALE_RESULT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_sale_result"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: KEY,
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: SILVER_COURT_AUCTION_SALE_RESULT_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "court_office_code", "case_no"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "pnu is set exactly when pnu_basis is set and pnu_unresolved_reason is not",
        "(court_office_code, case_no, property_seq, item_seq, source_snapshot_id) unique",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

/// The load columns every table of this source carries, in one order.
macro_rules! with_load_columns {
    ($($column:expr),* $(,)?) => {
        &[
            $($column,)*
            column("source_record_id", "string", true),
            column("source_line_number", "int", true),
            column("source_snapshot_id", "string", true),
            column("ingested_at_utc", "timestamp", true),
        ]
    };
}

const DETAIL_KEY: &[&str] = &["court_office_code", "case_no", "property_seq"];
const PHOTO_KEY: &[&str] = &["court_office_code", "case_no", "sha256"];
const LATEST: &[&str] = &[
    "source_snapshot_id",
    "source_line_number",
    "ingested_at_utc",
];

/// One row per 물건상세 read, failed reads included: the record the next run's detail frontier is
/// computed from.
pub const SILVER_COURT_AUCTION_ITEM_DETAIL: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_item_detail"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: DETAIL_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("property_seq", "int", true),
        column("requested_at_utc", "timestamp", true),
        column("http_status", "int", false),
        column("read_outcome", "string", true),
        column("list_fingerprint", "string", false),
        column("photo_count", "int", false),
    ),
    partition_spec: &[],
    sort_order: DETAIL_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "one row per 물건상세 read, failed reads included",
        "(court_office_code, case_no, property_seq, source_snapshot_id, source_line_number) unique",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

/// A case's photos, one row per content hash, as the 물건상세 lists them; the bytes live once in the
/// shared content-addressed media store.
pub const SILVER_COURT_AUCTION_ITEM_PHOTO: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_item_photo"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: PHOTO_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("sha256", "string", true),
        column("photo_kind_code", "string", false),
        column("sequence", "int", false),
        column("page_sequence", "int", false),
        column("title", "string", false),
        column("media_format", "string", true),
        column("size_bytes", "long", true),
    ),
    partition_spec: &[],
    sort_order: &[
        "court_office_code",
        "case_no",
        "photo_kind_code",
        "sequence",
    ],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, sha256, source_snapshot_id) unique",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

const CASE_KEY: &[&str] = &["court_office_code", "case_no"];
const PER_PROPERTY: &[&str] = &["court_office_code", "case_no", "property_seq"];
const NEWEST_READ: &[&str] = &["source_snapshot_id"];

/// One edition per property (or per case, `per`): the list the newest read gave is current, and a
/// list that changed is appended whole.
const fn read_editions(per: &'static [&'static str]) -> LakehouseRowVersions {
    LakehouseRowVersions::Editions {
        edition_column: "source_snapshot_id",
        newest_first: NEWEST_READ,
        per,
        read: LakehouseEditionRead::Newest,
    }
}

const OBJECT_LOAD: LakehouseLoadUnit = LakehouseLoadUnit::Object {
    column: "source_record_id",
    object_prefix: None,
    object_suffix_separator: None,
};

/// A case as the 물건상세 states it (`csBaseInfo`, `dstrtDemnInfo`): its name, dates, claim and
/// department. The 사법보좌관's name is left in Bronze: nothing shows it.
pub const SILVER_COURT_AUCTION_CASE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_case"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: CASE_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("court_name", "string", false),
        column("court_branch_name", "string", false),
        column("user_case_no", "string", false),
        column("case_name", "string", false),
        column("case_received_date", "date", false),
        column("commencement_date", "date", false),
        column("claim_amount_krw", "long", false),
        column("department_code", "string", false),
        column("department_name", "string", false),
        column("department_phone", "string", false),
        column("execution_officer_phone", "string", false),
        column("case_progress_status_code", "string", false),
        column("suspension_status_code", "string", false),
        column("closure_kind_code", "string", false),
        column("closed_date", "date", false),
        column("duplicate_merge_kind_code", "string", false),
        column("appeal_yn", "string", false),
        column("lawsuit_kind_code", "string", false),
        // 배당요구종기: the latest of the dates the case lists.
        column("dividend_demand_deadline", "date", false),
    ),
    partition_spec: &[],
    sort_order: CASE_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, source_snapshot_id, source_line_number) unique",
        "no person's name",
    ],
    load: OBJECT_LOAD,
};

/// A property's 매각물건명세서 summary and sale-date facts as the 물건상세 states them
/// (`dspslGdsDxdyInfo`). Free text has the names it holds masked.
pub const SILVER_COURT_AUCTION_ITEM_SPEC: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_item_spec"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: DETAIL_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("property_seq", "int", true),
        column("item_usage_code", "string", false),
        column("item_status_code", "string", false),
        column("schedule_item_status_code", "string", false),
        column("real_item_kind", "string", false),
        column("appraisal_amount_krw", "long", false),
        column("minimum_bid_price_krw", "long", false),
        column("failed_bid_count", "int", false),
        column("bid_kind_code", "string", false),
        column("sale_date", "date", false),
        column("sale_time_raw", "string", false),
        column("sale_place", "string", false),
        column("bid_start_date", "date", false),
        column("bid_end_date", "date", false),
        column("sale_decision_date", "date", false),
        column("sale_decision_time_raw", "string", false),
        column("sale_decision_place", "string", false),
        column("deposit_rate_percent", "int", false),
        // 매각물건명세서: 작성일, 인수되는 권리, 지상권 개요, 비고, 최선순위 설정.
        column("spec_written_date", "date", false),
        column("assumed_rights", "string", false),
        column("superficies", "string", false),
        column("spec_remarks", "string", false),
        column("first_rank_setting", "string", false),
        column("item_remarks", "string", false),
        column("spec_document_id", "string", false),
    ),
    partition_spec: &[],
    sort_order: DETAIL_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, property_seq, source_snapshot_id, source_line_number) unique",
    ],
    load: OBJECT_LOAD,
};

/// A property's 기일내역 (`gdsDspslDxdyLst`), in the site's order: one edition per property read
/// whose list changed.
pub const SILVER_COURT_AUCTION_ITEM_SCHEDULE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_item_schedule"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(PER_PROPERTY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("property_seq", "int", true),
        // The row's place in the site's list, from 1.
        column("schedule_seq", "int", true),
        column("schedule_date", "date", false),
        column("schedule_time_raw", "string", false),
        column("schedule_kind_code", "string", false),
        column("schedule_place", "string", false),
        column("result_code", "string", false),
        column("schedule_item_status_code", "string", false),
        column("minimum_bid_price_krw", "long", false),
        // 매각가; null while unsold (the site writes 0).
        column("sale_amount_krw", "long", false),
        column("bid_start_date", "date", false),
        column("bid_end_date", "date", false),
    ),
    partition_spec: &[],
    sort_order: &[
        "court_office_code",
        "case_no",
        "property_seq",
        "schedule_seq",
    ],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, property_seq, schedule_seq, source_snapshot_id) unique",
        "a property's rows of one read are appended together, only when its list changed",
    ],
    load: OBJECT_LOAD,
};

/// A property's 목록내역 (`gdsDspslObjctLst`): each listed parcel or building.
///
/// Its kind, structure, area, 지목 and appraisal. The share is kept as numbers only; the share text
/// names its holders and stays in Bronze.
pub const SILVER_COURT_AUCTION_ITEM_OBJECT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_item_property"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(PER_PROPERTY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("property_seq", "int", true),
        column("object_seq", "int", true),
        column("list_kind_code", "string", false),
        column("realty_kind", "string", false),
        column("building_structure", "string", false),
        column("area_raw", "string", false),
        column("land_category", "string", false),
        column("appraisal_amount_krw", "long", false),
        column("usage_lcls_code", "string", false),
        column("usage_mcls_code", "string", false),
        column("usage_scls_code", "string", false),
        // The listed parcel: its legal-dong code (four fields) and lot as the site writes them, and
        // the site's own PNU text (`pnuNoCtt`, sometimes short or an old code).
        column("legal_dong_code", "string", false),
        column("lot_raw", "string", false),
        column("source_pnu_raw", "string", false),
        column("building_name", "string", false),
        column("building_unit_raw", "string", false),
        column("print_address_raw", "string", false),
        column("x_raw", "double", false),
        column("y_raw", "double", false),
        column("share_numerator", "double", false),
        column("share_denominator", "double", false),
        column("register_read_yn", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "property_seq", "object_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, property_seq, object_seq, source_snapshot_id) unique",
        "a property's rows of one read are appended together, only when its list changed",
        "no share text (it names its holders)",
    ],
    load: OBJECT_LOAD,
};

/// A property's 제시외건물 (`gdsNotSugtBldLsstAll`), per listed object, in the site's order.
pub const SILVER_COURT_AUCTION_ITEM_ANNEX: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_item_annex"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(PER_PROPERTY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("property_seq", "int", true),
        column("object_seq", "int", true),
        column("annex_seq", "int", true),
        column("usage_raw", "string", false),
        column("structure_raw", "string", false),
        column("area_raw", "string", false),
        column("appraisal_amount_krw", "long", false),
        column("remarks", "string", false),
    ),
    partition_spec: &[],
    sort_order: &[
        "court_office_code",
        "case_no",
        "property_seq",
        "object_seq",
        "annex_seq",
    ],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, property_seq, object_seq, annex_seq, source_snapshot_id) unique",
        "a property's rows of one read are appended together, only when its list changed",
    ],
    load: OBJECT_LOAD,
};

/// A case's 감정요항표 (`aeeWevlMnpntLst`), in the site's order: one edition per case read whose
/// list changed.
pub const SILVER_COURT_AUCTION_APPRAISAL_POINT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_appraisal_point"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(CASE_KEY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        // The row's place in the site's list, from 1.
        column("point_seq", "int", true),
        column("table_code", "string", false),
        column("item_code", "string", false),
        column("detail_seq", "int", false),
        column("content", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "point_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, point_seq, source_snapshot_id) unique",
        "a case's rows of one read are appended together, only when its list changed",
    ],
    load: OBJECT_LOAD,
};

const CODE_KEY: &[&str] = &["system_code", "owner_code", "group_code", "code"];

/// The site's 공통코드: the name its screens give each code the documents carry.
///
/// As the run's one request answered it. A name that changed is appended; the newest per code is
/// current, and a code never vanishes. No name is kept in the repository.
pub const SILVER_COURT_AUCTION_CODE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_code"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: CODE_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        // systmCd, intgCdOnrIdntId, intgGrpCd, intgCd.
        column("system_code", "string", true),
        column("owner_code", "string", true),
        column("group_code", "string", true),
        column("code", "string", true),
        column("name", "string", false),
        column("owner_kind_code", "string", false),
        column("listed_codes_raw", "string", false),
        column("first_extra_raw", "string", false),
        column("second_extra_raw", "string", false),
    ),
    partition_spec: &[],
    sort_order: CODE_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(system_code, owner_code, group_code, code, source_snapshot_id) unique",
    ],
    load: OBJECT_LOAD,
};

const CASE_DOCUMENT_READ_KEY: &[&str] =
    &["court_office_code", "case_no", "document", "asked_round"];
const PER_CASE_ROUND: &[&str] = &["court_office_code", "case_no", "round_seq"];

/// One row per 사건 문서 request (사건상세, 현황조사, 감정평가), failed reads included: the record the
/// next run's case frontier is computed from.
pub const SILVER_COURT_AUCTION_CASE_DOCUMENT_READ: LakehouseTableContract =
    LakehouseTableContract {
        table_name: crate::TableName::new("silver.court_auction_case_document_fetch_attempt"),
        layer: LakehouseLayer::Silver,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Canonical,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
            key: CASE_DOCUMENT_READ_KEY,
            newest_first: LATEST,
            removal_column: None,
            not_content: &[],
            keep_ties: false,
        }),
        columns: with_load_columns!(
            column("court_office_code", "string", true),
            column("case_no", "string", true),
            // The contract's role: case_detail, case_survey or case_appraisal.
            column("document", "string", true),
            // The round asked; 0 asks the newest.
            column("asked_round", "int", true),
            column("answered_round", "int", false),
            column("requested_at_utc", "timestamp", true),
            column("http_status", "int", false),
            column("read_outcome", "string", true),
            column("list_fingerprint", "string", false),
        ),
        partition_spec: &[],
        sort_order: CASE_DOCUMENT_READ_KEY,
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: &[
            "append_only",
            "(court_office_code, case_no, document, asked_round, source_snapshot_id) unique",
        ],
        load: OBJECT_LOAD,
    };

/// A case's related and merged cases as the 사건상세 lists them (`dlt_rletReltCsLst`,
/// `dlt_dpcnMrgTrnscsCsRlet`): one edition per case read whose list changed.
pub const SILVER_COURT_AUCTION_CASE_RELATED: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_related_case"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(CASE_KEY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        // The row's place in the case's lists, from 1 (related cases, then merged ones).
        column("related_seq", "int", true),
        // related (관련사건) or merged (중복·병합).
        column("list", "string", true),
        column("related_court_office_code", "string", false),
        column("related_case_no", "string", false),
        column("related_user_case_no", "string", false),
        column("relation_kind_code", "string", false),
        column("relation_kind_name", "string", false),
        column("related_court_name", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "related_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, related_seq, source_snapshot_id) unique",
        "a case's rows of one read are appended together, only when its list changed",
    ],
    load: OBJECT_LOAD,
};

/// A case's 목록 and each one's 종국결과 as the 사건상세 lists them (`dlt_rletCsDspslObjctLst`): one
/// edition per case read whose list changed.
pub const SILVER_COURT_AUCTION_CASE_OBJECT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_case_property"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(CASE_KEY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("object_seq", "int", true),
        column("list_kind_code", "string", false),
        column("list_kind_name", "string", false),
        column("closure_kind_code", "string", false),
        column("closure_kind_name", "string", false),
        column("legal_dong_code", "string", false),
        column("lot_raw", "string", false),
        column("building_name", "string", false),
        column("building_unit_raw", "string", false),
        column("print_address_raw", "string", false),
        column("register_record_yn", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "object_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, object_seq, source_snapshot_id) unique",
        "a case's rows of one read are appended together, only when its list changed",
    ],
    load: OBJECT_LOAD,
};

const CASE_SCHEDULE_KEY: &[&str] = &[
    "court_office_code",
    "case_no",
    "property_seq",
    "list",
    "schedule_date",
    "schedule_kind_code",
];

/// The sale days of a case's properties as the 사건상세 says them: the coming one with its price
/// (`dlt_dspslGdsDspslObjctLst`), and the result of the last one held (`dlt_rletCsGdsDtsDxdyInf`).
///
/// An answer names only the last and the coming day, so a day stays once it was said: the days
/// held since a property's own 기일내역 was read are these.
pub const SILVER_COURT_AUCTION_CASE_SCHEDULE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_case_schedule"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: CASE_SCHEDULE_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("property_seq", "int", true),
        // coming (a sale day with no result yet) or held (a day with its result).
        column("list", "string", true),
        column("schedule_date", "date", true),
        column("schedule_kind_code", "string", true),
        column("schedule_time_raw", "string", false),
        // Null on a coming day: the property's line has no place.
        column("schedule_place", "string", false),
        column("result_code", "string", false),
        // Null on a held day: the next price may already stand in the property's line.
        column("minimum_bid_price_krw", "long", false),
        column("deposit_rate_percent", "int", false),
        // 매각가; null while unsold (the site writes 0).
        column("sale_amount_krw", "long", false),
    ),
    partition_spec: &[],
    sort_order: CASE_SCHEDULE_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, property_seq, list, schedule_date, schedule_kind_code, source_snapshot_id) unique",
    ],
    load: OBJECT_LOAD,
};

/// A case's 당사자 (`dlt_rletCsIntrpsLst`): each one's kind, name as the site writes it and place in
/// the list. One edition per case read whose list changed.
pub const SILVER_COURT_AUCTION_CASE_PARTY: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_case_party"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(CASE_KEY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        // The row's place in the site's list, from 1.
        column("party_seq", "int", true),
        column("party_kind_code", "string", false),
        column("party_kind_name", "string", false),
        column("party_name", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "party_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, party_seq, source_snapshot_id) unique",
    ],
    load: OBJECT_LOAD,
};

/// A case's 현황조사 of one round (`dma_ordTsCurstExmnMngInf`): its dates, status and the
/// possession and lease narrative. Newest per (case, round).
pub const SILVER_COURT_AUCTION_SURVEY: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_survey"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: PER_CASE_ROUND,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("round_seq", "int", true),
        column("transmit_status_code", "string", false),
        column("case_name_code", "string", false),
        // 조사일시: the site's caret-joined text, as received.
        column("surveyed_raw", "string", false),
        column("sent_date", "date", false),
        column("received_date", "date", false),
        column("cancelled_date", "date", false),
        column("possession_summary", "string", false),
        column("first_possession", "string", false),
        column("second_possession", "string", false),
        column("lease_text", "string", false),
        column("lawsuit_kind_code", "string", false),
    ),
    partition_spec: &[],
    sort_order: PER_CASE_ROUND,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, round_seq, source_snapshot_id, source_line_number) unique",
    ],
    load: OBJECT_LOAD,
};

/// A 현황조사 round's 목록 (`dlt_ordTsCurstExmnRletLst`): each one's possession code, its 임차 count
/// and the possession text. One edition per (case, round) read whose list changed.
pub const SILVER_COURT_AUCTION_SURVEY_OBJECT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_survey_property"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(PER_CASE_ROUND),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("round_seq", "int", true),
        column("object_seq", "int", true),
        column("sale_object_seq", "int", false),
        column("list_kind_code", "string", false),
        column("possession_code", "string", false),
        column("possession_text", "string", false),
        column("remarks", "string", false),
        column("lease_count", "int", false),
        column("land_category", "string", false),
        column("area_raw", "string", false),
        column("lot_raw", "string", false),
        column("building_name", "string", false),
        column("building_unit_raw", "string", false),
        column("print_address_raw", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "round_seq", "object_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, round_seq, object_seq, source_snapshot_id) unique",
        "a round's rows of one read are appended together, only when its list changed",
    ],
    load: OBJECT_LOAD,
};

/// A case's 감정평가 of one round (`dma_ordTsIndvdAeeWevlInf`), newest per (case, round).
///
/// Its number and dates (the key of its 감정평가서), the appraiser and the opinion.
pub const SILVER_COURT_AUCTION_APPRAISAL: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_appraisal"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: PER_CASE_ROUND,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("round_seq", "int", true),
        column("appraisal_no", "string", false),
        column("price_basis_date", "date", false),
        column("surveyed_date", "date", false),
        column("written_date", "date", false),
        column("list_kind_code", "string", false),
        column("appraiser_name", "string", false),
        column("opinion", "string", false),
        column("court_name", "string", false),
        column("user_case_no", "string", false),
        column("lawsuit_kind_code", "string", false),
    ),
    partition_spec: &[],
    sort_order: PER_CASE_ROUND,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, round_seq, source_snapshot_id, source_line_number) unique",
    ],
    load: OBJECT_LOAD,
};

const APPRAISAL_REPORT_KEY: &[&str] = &[
    "court_office_code",
    "case_no",
    "round_seq",
    "appraisal_no",
    "written_date",
];

/// A stored 감정평가서 PDF of one 감정평가 round, by its content hash.
///
/// Only reports the shared media store holds, so the media reconcile reads every row as a key
/// (`data-go-kr-onbid.contract.json` `media.reconcile.index_tables`). A report never changes; the
/// newest row per round key is current.
pub const SILVER_COURT_AUCTION_APPRAISAL_REPORT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_appraisal_report"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: APPRAISAL_REPORT_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("round_seq", "int", true),
        column("appraisal_no", "string", true),
        column("written_date", "date", true),
        column("sha256", "string", true),
        column("media_format", "string", true),
        column("size_bytes", "long", false),
        column("requested_at_utc", "timestamp", true),
    ),
    partition_spec: &[],
    sort_order: APPRAISAL_REPORT_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, round_seq, appraisal_no, written_date, source_snapshot_id) unique",
        "every row names a stored object (sha256, media_format)",
    ],
    load: OBJECT_LOAD,
};

/// One row per 감정평가서 request, CAPTCHA skips and failures included.
///
/// The record the next run's report frontier reads (a recent `gone` is not asked again) and the
/// count of CAPTCHAs the viewer asked. The newest row per round key is current.
pub const SILVER_COURT_AUCTION_APPRAISAL_REPORT_READ: LakehouseTableContract =
    LakehouseTableContract {
        table_name: crate::TableName::new("silver.court_auction_appraisal_report_fetch_attempt"),
        layer: LakehouseLayer::Silver,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Canonical,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
            key: APPRAISAL_REPORT_KEY,
            newest_first: LATEST,
            removal_column: None,
            not_content: &[],
            keep_ties: false,
        }),
        columns: with_load_columns!(
            column("court_office_code", "string", true),
            column("case_no", "string", true),
            column("round_seq", "int", true),
            column("appraisal_no", "string", true),
            column("written_date", "date", true),
            // stored, captcha, no_key, gone, not_stored or failed.
            column("outcome", "string", true),
            column("http_status", "int", false),
            column("file_http_status", "int", false),
            column("sha256", "string", false),
            column("requested_at_utc", "timestamp", true),
        ),
        partition_spec: &[],
        sort_order: APPRAISAL_REPORT_KEY,
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: &[
            "append_only",
            "(court_office_code, case_no, round_seq, appraisal_no, written_date, source_snapshot_id) unique",
            "a CAPTCHA is recorded, never solved",
        ],
        load: OBJECT_LOAD,
    };

const SALE_SPECIFICATION_KEY: &[&str] =
    &["court_office_code", "case_no", "item_seq", "document_id"];

/// One row per 매각물건명세서 version asked, CAPTCHA skips and failures included.
///
/// A version is the specification's document id: the record the next run's frontier reads (a
/// version stored or gone is not asked again, so the court's view log is written once per version).
/// The PDF names people and lies under the collector's own prefix; no row carries a name. The
/// newest row per version is current.
pub const SILVER_COURT_AUCTION_SALE_SPECIFICATION_READ: LakehouseTableContract =
    LakehouseTableContract {
        table_name: crate::TableName::new("silver.court_auction_sale_specification_fetch_attempt"),
        layer: LakehouseLayer::Silver,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Canonical,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
            key: SALE_SPECIFICATION_KEY,
            newest_first: LATEST,
            removal_column: None,
            not_content: &[],
            keep_ties: false,
        }),
        columns: with_load_columns!(
            column("court_office_code", "string", true),
            column("case_no", "string", true),
            column("item_seq", "string", true),
            column("document_id", "string", true),
            column("spec_written_date", "date", false),
            column("document_name", "string", false),
            column("document_written_date", "date", false),
            // stored, captcha, no_document, gone, not_stored or failed.
            column("outcome", "string", true),
            column("log_http_status", "int", false),
            column("info_http_status", "int", false),
            column("file_http_status", "int", false),
            column("sha256", "string", false),
            column("media_format", "string", false),
            column("size_bytes", "long", false),
            column("requested_at_utc", "timestamp", true),
        ),
        partition_spec: &[],
        sort_order: SALE_SPECIFICATION_KEY,
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: &[
            "append_only",
            "(court_office_code, case_no, item_seq, document_id, source_snapshot_id) unique",
            "a CAPTCHA is recorded, never solved",
            "no column names a person",
        ],
        load: OBJECT_LOAD,
    };

/// A case's received filings (문건, `dlt_ofdocDtsLst`), one edition per case read whose list
/// changed.
///
/// Each row is the date, the filer's role (the words before the name the site masks), the document
/// kind (the words after it) and the action; the masked name is never kept.
pub const SILVER_COURT_AUCTION_CASE_FILING: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_case_filing"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(CASE_KEY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        // The row's place in the site's list, from 1.
        column("filing_seq", "int", true),
        column("received_date", "date", false),
        column("filer_role", "string", false),
        column("document_kind", "string", false),
        column("action", "string", false),
        column("result", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "filing_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, filing_seq, source_snapshot_id) unique",
        "no person's name, masked or not",
    ],
    load: OBJECT_LOAD,
};

/// A case's deliveries (송달, `dlt_dlvrDtsLst`), one edition per case read whose list changed.
///
/// Each row is the registered and reached dates, the delivery result, the recipient's role, the
/// document kind and the action; the masked name is never kept.
pub const SILVER_COURT_AUCTION_CASE_DELIVERY: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_case_delivery"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(CASE_KEY),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        // The row's place in the site's list, from 1.
        column("delivery_seq", "int", true),
        column("registered_date", "date", false),
        column("reached_date", "date", false),
        column("delivery_result", "string", false),
        column("recipient_role", "string", false),
        column("document_kind", "string", false),
        column("action", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "delivery_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, delivery_seq, source_snapshot_id) unique",
        "no person's name, masked or not",
    ],
    load: OBJECT_LOAD,
};

/// A 현황조사 round's 임대차 list (현황조사서 `dlt_ordTsLserLtn`), one edition per (case, round) read
/// whose list changed.
///
/// Each row is the lessee's name and place in the list, the 목록 it occupies, the use, the deposit,
/// the rent, the move-in and fixed dates as the site writes them and the remarks; never the resident
/// number field, which stays in Bronze.
pub const SILVER_COURT_AUCTION_SURVEY_TENANT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_survey_tenant"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: read_editions(PER_CASE_ROUND),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("round_seq", "int", true),
        // The row's place in the site's list, from 1.
        column("tenant_seq", "int", true),
        column("object_seq", "int", false),
        column("party_kind_code", "string", false),
        column("person_kind_code", "string", false),
        column("tenant_name", "string", false),
        column("usage_code", "string", false),
        column("usage_raw", "string", false),
        column("deposit_raw", "string", false),
        column("monthly_rent_raw", "string", false),
        column("move_in_raw", "string", false),
        column("fixed_date_raw", "string", false),
        column("leased_part_raw", "string", false),
        column("possession_text", "string", false),
        column("remarks", "string", false),
    ),
    partition_spec: &[],
    sort_order: &["court_office_code", "case_no", "round_seq", "tenant_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, round_seq, tenant_seq, source_snapshot_id) unique",
        "no resident number",
    ],
    load: OBJECT_LOAD,
};

const SALE_NOTICE_KEY: &[&str] = &[
    "court_office_code",
    "department_code",
    "sale_date",
    "bid_kind_code",
];

/// A court department's 매각공고 for one sale date and bid kind (매각공고 목록 and its detail's case
/// count), newest per notice.
pub const SILVER_COURT_AUCTION_SALE_NOTICE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_sale_notice"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: SALE_NOTICE_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("department_code", "string", true),
        column("sale_date", "date", true),
        column("bid_kind_code", "string", true),
        column("department_name", "string", false),
        column("department_phone", "string", false),
        column("sale_place", "string", false),
        column("first_time_raw", "string", false),
        column("second_time_raw", "string", false),
        column("third_time_raw", "string", false),
        column("fourth_time_raw", "string", false),
        column("bid_start_date", "date", false),
        column("bid_end_date", "date", false),
        column("correction_count", "int", false),
        column("cancellation_count", "int", false),
        column("case_count", "int", false),
    ),
    partition_spec: &[],
    sort_order: SALE_NOTICE_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, department_code, sale_date, bid_kind_code, source_snapshot_id) unique",
    ],
    load: OBJECT_LOAD,
};

/// A 매각공고's lists, one edition per notice read whose lists changed.
///
/// Its properties (`sale`), its 정정공고 (`correction`) and its 취소·변경공고 (`cancellation`): the
/// case and property, the use, the appraisal and minimum prices, the remarks, the property as the
/// notice describes it and, for a change, its date and text. A notice names no person.
pub const SILVER_COURT_AUCTION_SALE_NOTICE_ITEM: LakehouseTableContract =
    LakehouseTableContract {
        table_name: crate::TableName::new("silver.court_auction_sale_notice_item"),
        layer: LakehouseLayer::Silver,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Canonical,
        current_row_predicate: None,
        row_versions: read_editions(SALE_NOTICE_KEY),
        columns: with_load_columns!(
            column("court_office_code", "string", true),
            column("department_code", "string", true),
            column("sale_date", "date", true),
            column("bid_kind_code", "string", true),
            // sale, correction or cancellation.
            column("list", "string", true),
            // The row's place in its list, from 1.
            column("list_seq", "int", true),
            column("user_case_no", "string", false),
            column("sale_case_no", "string", false),
            column("property_seq", "int", false),
            column("usage_name", "string", false),
            column("appraisal_amount_krw", "long", false),
            column("minimum_bid_price_krw", "long", false),
            column("remarks", "string", false),
            column("property_text", "string", false),
            column("change_text", "string", false),
            column("change_date", "date", false),
            column("notice_kind_code", "string", false),
        ),
        partition_spec: &[],
        sort_order: &[
            "court_office_code",
            "department_code",
            "sale_date",
            "bid_kind_code",
            "list",
            "list_seq",
        ],
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: &[
            "append_only",
            "(court_office_code, department_code, sale_date, bid_kind_code, list, list_seq, source_snapshot_id) unique",
        ],
        load: OBJECT_LOAD,
    };

const DIVIDEND_CASE_KEY: &[&str] = &["court_office_code", "case_no"];

/// A case's 배당요구종기공고 (the department's notice list row), newest per case.
///
/// Its dates (개시결정, 공고, 배당요구종기), the department, the order kind, the representative lot
/// and the counts. The creditor, debtor and owner it names are the case's 당사자
/// ([`SILVER_COURT_AUCTION_CASE_PARTY`]) and are not said again here.
pub const SILVER_COURT_AUCTION_DIVIDEND_NOTICE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_dividend_notice"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: DIVIDEND_CASE_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("user_case_no", "string", false),
        column("department_code", "string", false),
        column("department_name", "string", false),
        column("order_kind_code", "string", false),
        column("commencement_date", "date", false),
        column("notice_date", "date", false),
        column("deadline_date", "date", false),
        column("object_count", "int", false),
        column("list_kind_code", "string", false),
        column("lot_raw", "string", false),
        column("building_name", "string", false),
        column("print_address_raw", "string", false),
    ),
    partition_spec: &[],
    sort_order: DIVIDEND_CASE_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, source_snapshot_id) unique",
        "no person's name",
    ],
    load: OBJECT_LOAD,
};

const DIVIDEND_OBJECT_KEY: &[&str] = &["court_office_code", "case_no", "object_seq"];

/// A 배당요구종기공고 case's property (its 물건 list), newest per property.
///
/// The address, the use and the 등기 고유번호 (`registry_unique_no`, the key the land and building
/// registers carry); asked once per case, so the collector's next frontier reads this table.
pub const SILVER_COURT_AUCTION_DIVIDEND_OBJECT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.court_auction_dividend_property"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: DIVIDEND_OBJECT_KEY,
        newest_first: LATEST,
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: with_load_columns!(
        column("court_office_code", "string", true),
        column("case_no", "string", true),
        column("object_seq", "int", true),
        column("registry_unique_no", "string", false),
        column("list_kind_code", "string", false),
        column("usage_name", "string", false),
        column("register_record", "string", false),
        column("lot_raw", "string", false),
        column("building_name", "string", false),
        column("building_unit_raw", "string", false),
        column("print_address_raw", "string", false),
    ),
    partition_spec: &[],
    sort_order: DIVIDEND_OBJECT_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(court_office_code, case_no, object_seq, source_snapshot_id) unique",
    ],
    load: OBJECT_LOAD,
};
