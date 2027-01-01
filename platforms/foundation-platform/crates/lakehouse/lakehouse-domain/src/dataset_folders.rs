//! The tables the dataset folders make, and their lanes. Written from `datasets/*/*/dataset.yaml` by
//! `crates/lakehouse/dataset-folder`; never edit.

use crate::{
    folder_lane::{
        built_table, column, loaded_table, vworld_release_columns, vworld_release_table,
        FolderBuild, FolderLane, FolderRefresh,
    },
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{
        LakehouseCurrentRowLatest, LakehouseEditionRead, LakehouseLoadUnit, LakehouseRowVersions,
        LakehouseTableContract, LakehouseWriteDistribution,
    },
    TableName,
};

/// 공장의 신고된 업종.
pub const GOLD_FACTORY_INDUSTRY: LakehouseTableContract = built_table(
    TableName::new("gold.factory_industry"),
    &["factory_id"],
    &["factory_id"],
    LakehouseWriteDistribution::Hash,
    &["factory_id is <place_id>:<company name>, or :<company name>:<address> where no place was found", "company_name is not empty"],
    &[
        column(("factory_id", "string", true)),
        column(("place_id", "string", false)),
        column(("legal_dong_code", "string", false)),
        column(("company_name", "string", true)),
        column(("in_complex", "boolean", true)),
        column(("factory_count", "int", true)),
        column(("industry_codes_json", "string", true)),
        column(("industry_basis", "string", false)),
        column(("worker_count", "int", false)),
        column(("source_snapshot_id", "string", true)),
        column(("published_at_utc", "timestamp", true)),
    ],
);

/// 필지 마커 점.
pub const GOLD_PARCEL_MARKER: LakehouseTableContract = built_table(
    TableName::new("gold.parcel_marker"),
    &["pnu"],
    &["pnu"],
    LakehouseWriteDistribution::Range,
    &[
        "one row per pnu",
        "pnu matches the cadastral grammar",
        "the point lies inside the parcel's boundary",
    ],
    &[
        column(("place_id", "string", false)),
        column(("place_unit", "string", false)),
        column(("pnu", "string", true)),
        column(("marker_lon", "double", false)),
        column(("marker_lat", "double", false)),
        column(("source_snapshot_id", "string", true)),
        column(("published_at_utc", "string", true)),
    ],
);

/// 검색이 찾는 이름.
pub const GOLD_SEARCH_NAME: LakehouseTableContract = built_table(
    TableName::new("gold.search_name"),
    &["name_id"],
    &["name_id"],
    LakehouseWriteDistribution::Hash,
    &[
        "name_id is kind:<source key>",
        "kind is complex, region, factory or road",
        "name is not empty",
    ],
    &[
        column(("name_id", "string", true)),
        column(("kind", "string", true)),
        column(("name", "string", true)),
        column(("display_name", "string", true)),
        column(("aliases_json", "string", true)),
        column(("chosung", "string", true)),
        column(("sido", "string", false)),
        column(("sigungu", "string", false)),
        column(("legal_dong_code", "string", false)),
        column(("place_id", "string", false)),
        column(("complex_id", "string", false)),
        column(("lon", "double", false)),
        column(("lat", "double", false)),
        column(("register_json", "string", false)),
        column(("source_snapshot_id", "string", true)),
        column(("published_at_utc", "timestamp", true)),
    ],
);

/// 건축인허가 주차장.
pub const SILVER_BUILDING_PERMIT_PARKING: LakehouseTableContract = hub_release_table(
    TableName::new("silver.building_permit_parking"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &hub_release_columns::<12, 20>([
        "mgmt_key",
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
    ]),
);

/// 건물 표제부.
pub const SILVER_BUILDING_REGISTER_TITLE: LakehouseTableContract = loaded_table(
    TableName::new("silver.building_register_title"),
    None,
    LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["mgm_bldrgst_pk"],
        newest_first: &["valid_from_utc", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &["title_row_id"],
        keep_ties: true,
    }),
    &[],
    &["pnu", "mgm_bldrgst_pk"],
    LakehouseWriteDistribution::Hash,
    &[
        "title_row_id_not_null",
        "register_parcel_key_not_null",
        "normalization_status_in_allowed_values",
        "main_or_annex_kind_in_allowed_values",
        "ordinary_land_pnu_null_share <= 0.0005 and increase <= 0.001",
    ],
    LakehouseLoadUnit::Run {
        column: "source_snapshot_id",
    },
    &[
        column(("title_row_id", "string", true)),
        column(("mgm_bldrgst_pk", "string", true)),
        column(("pnu", "string", false)),
        column(("register_parcel_key", "string", true)),
        column(("dong_name_raw", "string", false)),
        column(("main_or_annex_kind", "string", true)),
        column(("main_or_annex_name_raw", "string", false)),
        column(("register_kind_name_raw", "string", false)),
        column(("register_type_name_raw", "string", false)),
        column(("jibun_address_raw", "string", false)),
        column(("road_address_raw", "string", false)),
        column(("structure_code_raw", "string", false)),
        column(("structure_name_raw", "string", false)),
        column(("purpose_code_raw", "string", false)),
        column(("purpose_name_raw", "string", false)),
        column(("purpose_detail_raw", "string", false)),
        column(("roof_code_raw", "string", false)),
        column(("roof_name_raw", "string", false)),
        column(("building_area_m2", "double", false)),
        column(("floor_area_m2", "double", false)),
        column(("building_coverage_ratio", "double", false)),
        column(("floor_area_ratio", "double", false)),
        column(("height_m", "double", false)),
        column(("ground_floor_count", "int", false)),
        column(("basement_floor_count", "int", false)),
        column(("passenger_elevator_count", "int", false)),
        column(("emergency_elevator_count", "int", false)),
        column(("indoor_mechanical_parking_count", "int", false)),
        column(("outdoor_mechanical_parking_count", "int", false)),
        column(("indoor_self_parking_count", "int", false)),
        column(("outdoor_self_parking_count", "int", false)),
        column(("approval_date_raw", "string", false)),
        column(("approval_year", "int", false)),
        column(("normalization_status", "string", true)),
        column(("normalization_reason", "string", true)),
        column(("source_record_id", "string", false)),
        column(("source_snapshot_id", "string", true)),
        column(("bronze_object_key", "string", true)),
        column(("source_line_number", "long", false)),
        column(("valid_from_utc", "timestamp", true)),
        column(("ingested_at_utc", "timestamp", true)),
        column(("row_state", "string", false)),
    ],
);

/// 필지별 토지특성.
pub const SILVER_LAND_CHARACTERISTIC: LakehouseTableContract = vworld_release_table(
    TableName::new("silver.land_characteristic"),
    &["pnu"],
    &["pnu", "data_reference_date"],
    &["source_snapshot_id", "ingested_at_utc"],
    &["pnu_not_null"],
    None,
    &vworld_release_columns::<25, 29>([
        ("pnu", "string", true),
        ("legal_dong_code", "string", false),
        ("legal_dong_name", "string", false),
        ("ledger_kind_code", "string", false),
        ("ledger_kind_name", "string", false),
        ("jibun", "string", false),
        ("land_serial_no", "string", false),
        ("base_year", "string", false),
        ("base_month", "string", false),
        ("land_category_code", "string", false),
        ("land_category", "string", false),
        ("area_m2", "double", false),
        ("zone_code_1", "string", false),
        ("zone_name_1", "string", false),
        ("zone_code_2", "string", false),
        ("zone_name_2", "string", false),
        ("land_use_situation_code", "string", false),
        ("land_use_situation", "string", false),
        ("terrain_height_code", "string", false),
        ("terrain_height", "string", false),
        ("terrain_shape_code", "string", false),
        ("terrain_shape", "string", false),
        ("road_contact_code", "string", false),
        ("road_contact", "string", false),
        ("data_reference_date", "string", false),
    ]),
);

/// 필지 경계.
pub const SILVER_PARCEL_BOUNDARY: LakehouseTableContract = loaded_table(
    TableName::new("silver.parcel_boundary"),
    Some("valid_to_utc IS NULL"),
    LakehouseRowVersions::Editions {
        edition_column: "source_snapshot_id",
        newest_first: &["valid_from_utc"],
        per: &[],
        read: LakehouseEditionRead::Pinned,
    },
    &["source_snapshot_id"],
    &["pnu", "valid_from_utc"],
    LakehouseWriteDistribution::Range,
    &[
        "pnu passes shared PNU validation",
        "geometry_srid = 4326",
        "bbox min/max ordering is valid",
        "geometry_wkb is valid polygon or multipolygon",
        "one active parcel boundary per pnu",
        "geometry_checksum_sha256 is 64 lowercase hex",
    ],
    LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
    &[
        column(("boundary_id", "string", true)),
        column(("pnu", "string", true)),
        column(("sido_code", "string", true)),
        column(("sigungu_code", "string", true)),
        column(("bjdong_code", "string", true)),
        column(("jibun", "string", false)),
        column(("bonbun", "string", false)),
        column(("bubun", "string", false)),
        column(("geometry_wkb", "binary", true)),
        column(("geometry_srid", "int", true)),
        column(("bbox_min_x", "double", true)),
        column(("bbox_min_y", "double", true)),
        column(("bbox_max_x", "double", true)),
        column(("bbox_max_y", "double", true)),
        column(("geometry_checksum_sha256", "string", true)),
        column(("source_record_id", "string", true)),
        column(("source_snapshot_id", "string", true)),
        column(("valid_from_utc", "timestamp", true)),
        column(("valid_to_utc", "timestamp", false)),
        column(("ingested_at_utc", "timestamp", true)),
    ],
);

/// Those that take a source's files.
pub const FOLDER_TABLES: &[LakehouseTableContract] = &[
    SILVER_BUILDING_PERMIT_PARKING,
    SILVER_BUILDING_REGISTER_TITLE,
    SILVER_LAND_CHARACTERISTIC,
    SILVER_PARCEL_BOUNDARY,
];

/// What a current row is of each built from other tables.
pub const FOLDER_SHAPES: &[&LakehouseTableContract] = &[
    &GOLD_FACTORY_INDUSTRY,
    &GOLD_PARCEL_MARKER,
    &GOLD_SEARCH_NAME,
];

/// The lanes that read a source's file into one.
pub const FOLDER_LANES: &[FolderLane] = &[
    FolderLane {
        id: "building-permit-parking",
        table: &SILVER_BUILDING_PERMIT_PARKING,
        export: "export-building-permit-parking-silver-handoff",
        env_prefix: "FOUNDATION_PLATFORM_BUILDING_PERMIT_PARKING",
        member: "mart_kcy_10.txt",
        header: &[],
        columns: &[],
        delimiter: "|",
        changes: None,
        source_document: "{\"column_count\":24,\"columns\":{\"bjdong_cd\":{\"index\":3},\"bonbeon\":{\"index\":5},\"bubeon\":{\"index\":6},\"indoor_mechanical_parking_area_m2\":{\"index\":15},\"indoor_mechanical_parking_count\":{\"index\":14},\"indoor_self_parking_area_m2\":{\"index\":11},\"indoor_self_parking_count\":{\"index\":10},\"mgmt_key\":{\"index\":0},\"outdoor_self_parking_area_m2\":{\"index\":13},\"outdoor_self_parking_count\":{\"index\":12},\"san_gubun\":{\"index\":4},\"sigungu_cd\":{\"index\":2}},\"csv_delimiter\":\"|\",\"encoding\":\"utf-8\",\"handoff_layout\":\"manifest_parts\",\"handoff_prefix\":\"work/hubgokr__building_permit_parking\",\"handoff_suffix\":\".parquet\",\"has_header\":false,\"inner_file\":\"mart_kcy_10.txt\",\"max_row_bytes\":1048576,\"rows_per_part\":1000000,\"schema_version\":1,\"silver_refresh\":{\"compare\":{\"bucket_prefix_length\":2},\"export\":\"export-building-permit-parking-silver-handoff\",\"lane\":\"building-permit-parking\",\"roles\":{\"source\":\"hubgokr__building_permit_parking\"},\"table\":\"silver.building_permit_parking\"},\"source\":\"bronze/source=hubgokr__building_permit_parking\",\"unused\":[[1,\"대지위치\"],[7,\"특수지명\"],[8,\"블록\"],[9,\"로트\"],[16,\"뜻 모름(명세로는 옥외기계식대수)\"],[17,\"뜻 모름(명세로는 옥외기계식면적)\"],[18,\"뜻 모름(명세로는 인근자주식대수)\"],[19,\"뜻 모름(명세로는 인근자주식면적)\"],[20,\"뜻 모름(명세로는 인근기계식대수)\"],[21,\"뜻 모름(명세로는 인근기계식면적)\"],[22,\"뜻 모름(명세로는 면제대수)\"],[23,\"생성일자\"]]}",
    },
    FolderLane {
        id: "land-characteristic",
        table: &SILVER_LAND_CHARACTERISTIC,
        export: "export-land-characteristic-silver-handoff",
        env_prefix: "FOUNDATION_PLATFORM_LAND_CHARACTERISTIC",
        member: "AL_D195_{region}_{vintage}.csv",
        header: &[
            "고유번호",
            "법정동코드",
            "법정동명",
            "대장구분코드",
            "대장구분명",
            "지번",
            "토지일련번호",
            "기준연도",
            "기준월",
            "지목코드",
            "지목명",
            "토지면적",
            "용도지역코드1",
            "용도지역명1",
            "용도지역코드2",
            "용도지역명2",
            "토지이용상황코드",
            "토지이용상황",
            "지형높이코드",
            "지형높이",
            "지형형상코드",
            "지형형상",
            "도로접면코드",
            "도로접면",
            "공시지가",
            "데이터기준일자",],
        columns: &[
            Some("pnu"),
            Some("legal_dong_code"),
            Some("legal_dong_name"),
            Some("ledger_kind_code"),
            Some("ledger_kind_name"),
            Some("jibun"),
            Some("land_serial_no"),
            Some("base_year"),
            Some("base_month"),
            Some("land_category_code"),
            Some("land_category"),
            Some("area_m2"),
            Some("zone_code_1"),
            Some("zone_name_1"),
            Some("zone_code_2"),
            Some("zone_name_2"),
            Some("land_use_situation_code"),
            Some("land_use_situation"),
            Some("terrain_height_code"),
            Some("terrain_height"),
            Some("terrain_shape_code"),
            Some("terrain_shape"),
            Some("road_contact_code"),
            Some("road_contact"),
            None,
            Some("data_reference_date"),],
        delimiter: ",",
        changes: None,
        source_document: "{\"handoff_prefix\":\"work/vworldkr__land_characteristic\",\"handoff_suffix\":\".parquet\",\"schema_version\":1,\"silver_refresh\":{\"compare\":{\"bucket_prefix_length\":2},\"completeness\":{\"load_granularity\":\"sido\",\"regions_from\":\"silver.legal_dong_code\"},\"export\":\"export-land-characteristic-silver-handoff\",\"lane\":\"land-characteristic\",\"member_name\":\"^AL_D195_(?P<region>[0-9]{2})_(?P<vintage>[0-9]{8})\\\\.csv$\",\"source\":\"vworldkr__land_characteristic\",\"table\":\"silver.land_characteristic\"},\"source\":\"bronze/source=vworldkr__land_characteristic\"}",
    },
];

/// The Silver refresh's lanes whose export is a command of its own.
pub const FOLDER_REFRESHES: &[FolderRefresh] = &[
    FolderRefresh {
        table: "silver.building_register_title",
        source_document: "{\"schema_version\":1,\"silver_refresh\":{\"compare\":{\"bucket_prefix_length\":2},\"export\":\"export-building-register-title-silver-handoff\",\"lane\":\"building-register-titles\",\"roles\":{\"title\":\"hubgokr__building_register_main\"},\"table\":\"silver.building_register_title\"}}",
    },
];

/// The builds of those built from other tables.
pub const FOLDER_BUILDS: &[FolderBuild] = &[
    FolderBuild {
        table: "gold.factory_industry",
        job: "build-factory-industry-versions",
        folder: "gold/factory_industry",
        stage: None,
    },
    FolderBuild {
        table: "gold.parcel_marker",
        job: "build-parcel-marker-versions",
        folder: "gold/parcel_marker",
        stage: Some("parcel_marker"),
    },
    FolderBuild {
        table: "gold.search_name",
        job: "build-search-name-versions",
        folder: "gold/search_name",
        stage: None,
    },
];
