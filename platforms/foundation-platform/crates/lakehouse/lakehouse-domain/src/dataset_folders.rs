//! The tables the dataset folders make, and their lanes. Written from `datasets/*/*/dataset.yaml` by
//! `crates/lakehouse/dataset-folder`; never edit.

use crate::{
    folder_lane::{
        built_table, column, vworld_release_columns, vworld_release_table, FolderBuild, FolderLane,
    },
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseTableContract, LakehouseWriteDistribution},
    TableName,
};

/// 지금 법정동의 경계.
pub const GOLD_ADMINISTRATIVE_BOUNDARY: LakehouseTableContract = built_table(
    TableName::new("gold.administrative_boundary"),
    &["administrative_unit_id"],
    &["administrative_unit_id"],
    LakehouseWriteDistribution::Hash,
    &[
        "geometry_srid = 4326",
        "one row per administrative_unit_id",
        "(scope_kind, canonical_code) unique",
        "origin is source or edit",
        "geometry_checksum_sha256 is 64 lowercase hex",
    ],
    &[
        column(("administrative_unit_id", "string", true)),
        column(("scope_kind", "string", true)),
        column(("canonical_code", "string", true)),
        column(("display_name", "string", true)),
        column(("geometry_wkb", "binary", true)),
        column(("geometry_srid", "int", true)),
        column(("geometry_checksum_sha256", "string", true)),
        column(("origin", "string", true)),
        column(("source_snapshot_id", "string", true)),
        column(("silver_iceberg_snapshot_id", "string", true)),
        column(("edits_through_change_seq", "long", true)),
        column(("published_at_utc", "timestamp", true)),
    ],
);

/// 지금 산업단지의 경계.
pub const GOLD_INDUSTRIAL_COMPLEX_BOUNDARY: LakehouseTableContract = built_table(
    TableName::new("gold.industrial_complex_boundary"),
    &["complex_id"],
    &["complex_id"],
    LakehouseWriteDistribution::Hash,
    &[
        "geometry_srid = 5186",
        "one row per complex_id",
        "origin is source or edit",
        "geometry_checksum_sha256 is 64 lowercase hex",
    ],
    &[
        column(("complex_id", "string", true)),
        column(("official_complex_code", "string", true)),
        column(("geometry_wkb", "binary", true)),
        column(("geometry_srid", "int", true)),
        column(("geometry_checksum_sha256", "string", true)),
        column(("origin", "string", true)),
        column(("source_snapshot_id", "string", true)),
        column(("silver_iceberg_snapshot_id", "string", true)),
        column(("edits_through_change_seq", "long", true)),
        column(("published_at_utc", "timestamp", true)),
        column(("hierarchy_level", "int", false)),
    ],
);

/// 지금 필지의 경계.
pub const GOLD_PARCEL_BOUNDARY: LakehouseTableContract = built_table(
    TableName::new("gold.parcel_boundary"),
    &["pnu"],
    &["pnu"],
    LakehouseWriteDistribution::Range,
    &[
        "geometry_srid = 4326",
        "one row per pnu",
        "origin is source or edit",
        "geometry_checksum_sha256 is 64 lowercase hex",
    ],
    &[
        column(("place_id", "string", false)),
        column(("place_unit", "string", false)),
        column(("pnu", "string", true)),
        column(("geometry_wkb", "binary", true)),
        column(("geometry_srid", "int", true)),
        column(("geometry_checksum_sha256", "string", true)),
        column(("origin", "string", true)),
        column(("source_snapshot_id", "string", true)),
        column(("silver_iceberg_snapshot_id", "string", true)),
        column(("edits_through_change_seq", "long", true)),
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

/// 필지별 토지특성.
pub const SILVER_LAND_CHARACTERISTIC: LakehouseTableContract = vworld_release_table(
    TableName::new("silver.land_characteristic"),
    &["pnu"],
    &["pnu", "data_reference_date"],
    &vworld_release_columns::<25, 29>([
        ("pnu", "string"),
        ("legal_dong_code", "string"),
        ("legal_dong_name", "string"),
        ("ledger_kind_code", "string"),
        ("ledger_kind_name", "string"),
        ("jibun", "string"),
        ("land_serial_no", "string"),
        ("base_year", "string"),
        ("base_month", "string"),
        ("land_category_code", "string"),
        ("land_category", "string"),
        ("area_m2", "double"),
        ("zone_code_1", "string"),
        ("zone_name_1", "string"),
        ("zone_code_2", "string"),
        ("zone_name_2", "string"),
        ("land_use_situation_code", "string"),
        ("land_use_situation", "string"),
        ("terrain_height_code", "string"),
        ("terrain_height", "string"),
        ("terrain_shape_code", "string"),
        ("terrain_shape", "string"),
        ("road_contact_code", "string"),
        ("road_contact", "string"),
        ("data_reference_date", "string"),
    ]),
);

/// Those that take a source's files.
pub const FOLDER_TABLES: &[LakehouseTableContract] =
    &[SILVER_BUILDING_PERMIT_PARKING, SILVER_LAND_CHARACTERISTIC];

/// What a current row is of each built from other tables.
pub const FOLDER_SHAPES: &[&LakehouseTableContract] = &[
    &GOLD_ADMINISTRATIVE_BOUNDARY,
    &GOLD_INDUSTRIAL_COMPLEX_BOUNDARY,
    &GOLD_PARCEL_BOUNDARY,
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
        source_document: "{\"handoff_prefix\":\"work/vworldkr__land_characteristic\",\"handoff_suffix\":\".parquet\",\"schema_version\":1,\"silver_refresh\":{\"compare\":{\"bucket_prefix_length\":2},\"completeness\":{\"load_granularity\":\"sido\",\"regions_from\":\"silver.legal_dong_code\"},\"export\":\"export-land-characteristic-silver-handoff\",\"lane\":\"land-characteristic\",\"member_name\":\"^AL_D195_(?P<region>[0-9]{2})_(?P<vintage>[0-9]{8})\\\\.csv$\",\"source\":\"vworldkr__land_characteristic\",\"table\":\"silver.land_characteristic\"},\"source\":\"bronze/source=vworldkr__land_characteristic\"}",
    },
];

/// The builds of those built from other tables.
pub const FOLDER_BUILDS: &[FolderBuild] = &[
    FolderBuild {
        table: "gold.administrative_boundary",
        job: "build-administrative-boundary-versions",
        folder: "gold/administrative_boundary",
        stage: Some("administrative_boundary_served"),
    },
    FolderBuild {
        table: "gold.industrial_complex_boundary",
        job: "build-industrial-complex-boundary-versions",
        folder: "gold/industrial_complex_boundary",
        stage: Some("industrial_complex_boundary_served"),
    },
    FolderBuild {
        table: "gold.parcel_boundary",
        job: "build-parcel-boundary-served-versions",
        folder: "gold/parcel_boundary",
        stage: Some("parcel_boundary_served"),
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
