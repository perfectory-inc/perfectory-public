//! Provider-neutral Lakehouse contracts and domain rules.

/// Lakehouse domain errors.
pub mod errors;

/// Current Gold data pointers for industrial-complex artifacts.
pub mod industrial_complex_gold_pointer;

/// JSONL transport contract for the industrial-complex Bronze-to-Silver job.
pub mod industrial_complex_jsonl_transport;

mod building_energy_monthly;
mod building_maintenance_regular_inspection_history;
mod building_panel;
mod building_permit_annex_parking;
mod building_permit_basis_outline;
mod building_permit_building_outline;
mod building_permit_demolition_loss;
mod building_permit_floor_overview;
mod building_permit_major_repair;
mod building_permit_parking;
mod building_permit_site_location;
mod building_permit_structure_ledger;
mod building_permit_temporary_building;
mod building_register_apartment_price;
mod building_register_exclusive_unit;
mod building_register_master;
mod building_register_sub_parcel;
mod by_pnu_kind;
mod court_auction;
mod data_go_kr_file_data;
mod gold_versions_table;
mod housing_permit_basis_outline;
mod hub_lane_family;
mod industrial_complex_notice;
mod industrial_land_sale_notice;
mod intelligence_document;
mod juso_road_address;
mod land_characteristic;
mod land_forest_ledger;
mod land_ownership;
mod land_right_registration;
mod land_transfer_history;
mod land_use_zone_area;
mod onbid_public_auction;
mod parcel_marker;
mod parcel_number_change_history;
mod parcel_panel;
mod place_filter_attribute;
mod place_link;
mod real_estate_broker;
mod real_transaction;
mod real_transaction_region_stats;
mod real_transaction_rejected;
mod registered_factory;
mod search_name;
mod unit_official_price;
mod unit_price_panel;

/// Provider-neutral table contracts.
pub mod lakehouse;

/// Provider-neutral Lakehouse lineage event contract.
pub mod lakehouse_lineage_event;

/// Provider-neutral Lakehouse quality-rule contract and evaluator.
pub mod lakehouse_quality;

/// Lakehouse Registry ownership and artifact metadata.
pub mod lakehouse_registry;

/// Spark batch run summary handoff contracts.
pub mod lakehouse_run_summary;
/// The table-name rules of the naming registry.
pub mod naming;
mod table_name;
pub use table_name::{TableName, CATALOG_WRITES_CHECK_SMOKE};

pub use building_energy_monthly::{
    SILVER_BUILDING_ENERGY_MONTHLY_ELECTRICITY, SILVER_BUILDING_ENERGY_MONTHLY_GAS,
};
pub use building_maintenance_regular_inspection_history::SILVER_BUILDING_MAINTENANCE_REGULAR_INSPECTION_HISTORY;
pub use building_permit_annex_parking::SILVER_BUILDING_PERMIT_ANNEX_PARKING;
pub use building_permit_basis_outline::SILVER_BUILDING_PERMIT_BASIS_OUTLINE;
pub use building_permit_building_outline::SILVER_BUILDING_PERMIT_BUILDING_OUTLINE;
pub use building_permit_demolition_loss::SILVER_BUILDING_PERMIT_DEMOLITION_LOSS;
pub use building_permit_floor_overview::SILVER_BUILDING_PERMIT_FLOOR_OVERVIEW;
pub use building_permit_major_repair::SILVER_BUILDING_PERMIT_MAJOR_REPAIR;
pub use building_permit_parking::SILVER_BUILDING_PERMIT_PARKING;
pub use building_permit_site_location::SILVER_BUILDING_PERMIT_SITE_LOCATION;
pub use building_permit_structure_ledger::SILVER_BUILDING_PERMIT_STRUCTURE_LEDGER;
pub use building_permit_temporary_building::SILVER_BUILDING_PERMIT_TEMPORARY_BUILDING;
pub use building_register_apartment_price::{
    SILVER_BUILDING_REGISTER_APARTMENT_PRICE, SILVER_BUILDING_REGISTER_APARTMENT_PRICE_VERSIONS,
};
pub use building_register_exclusive_unit::SILVER_BUILDING_REGISTER_EXCLUSIVE_UNIT;
pub use building_register_master::SILVER_BUILDING_REGISTER_MASTER;
pub use building_register_sub_parcel::SILVER_BUILDING_REGISTER_SUB_PARCEL;
pub use by_pnu_kind::{by_pnu_kind_table_error, by_pnu_kind_tables, PLACE_RESOLVER_COLUMNS};
pub use data_go_kr_file_data::{
    DATA_GO_KR_FILE_DATA_TABLES, SILVER_ADM_DONG_CODE_LINKAGE, SILVER_AIRPORT,
    SILVER_COMMERCIAL_DISTRICT, SILVER_DONG_POPULATION, SILVER_ELEVATOR_INSTALLATION,
    SILVER_HIGHWAY_ACCESS_POINT, SILVER_HOUSEHOLD_COUNT, SILVER_KNOWLEDGE_INDUSTRY_CENTER,
    SILVER_PORT, SILVER_RAILWAY_STATION, SILVER_SCHOOL_LOCATION, SILVER_STANDARD_LAND_PRICE,
    SILVER_SUBWAY_STATION, SILVER_UNIVERSITY,
};
pub use errors::LakehouseError;
pub use gold_versions_table::{
    gold_versions_pairs, gold_versions_table, replaced_of, versions_of, versions_table_name,
    GOLD_VERSIONS_DIGEST_COLUMN, GOLD_VERSIONS_PNU_PARTITION, GOLD_VERSIONS_REMOVAL_COLUMN,
    GOLD_VERSION_SEQ_COLUMN,
};
pub use housing_permit_basis_outline::SILVER_HOUSING_PERMIT_BASIS_OUTLINE;
pub use hub_lane_family::{
    hub_family_lane_by_export, hub_family_lane_by_id, hub_family_lane_error, hub_family_lanes,
    HubFamilyLane,
};
pub use industrial_complex_gold_pointer::{
    IndustrialComplexGoldPointer, IndustrialComplexGoldPointerPublished,
};
pub use industrial_complex_jsonl_transport::{
    bronze_industrial_complexes_raw_jsonl_columns, BRONZE_INDUSTRIAL_COMPLEXES_RAW_JSONL,
    INDUSTRIAL_COMPLEX_DEVELOPMENT_STAGE_WIRE_VALUES, INDUSTRIAL_COMPLEX_KIND_WIRE_VALUES,
    INDUSTRIAL_COMPLEX_LOT_SALES_STATUS_WIRE_VALUES, INDUSTRIAL_COMPLEX_PARENT_METHOD_WIRE_VALUES,
    INDUSTRIAL_COMPLEX_SILVER_JOB_DERIVED_COLUMNS, INDUSTRIAL_COMPLEX_STATUS_WIRE_VALUES,
};
pub use intelligence_document::{
    GOLD_COMPLEX_DOCUMENT_FACTS, INTELLIGENCE_DOCUMENT_FACT, INTELLIGENCE_DOCUMENT_FACT_OUTCOME,
    INTELLIGENCE_DOCUMENT_TEXT_OUTCOME, INTELLIGENCE_DOCUMENT_TEXT_PAGE,
};
pub use juso_road_address::SILVER_JUSO_ROAD_ADDRESS;
pub use lakehouse::{
    current_tables, industrial_complex_lakehouse_contract_by_table_name,
    industrial_complex_lakehouse_contracts, ComputedCurrentTable, CurrentRowsError,
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseEditionRead, LakehouseLayer,
    LakehouseLoadUnit, LakehousePhysicalFormat, LakehouseRowKey, LakehouseRowVersions,
    LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution, NewestEditionError,
    COMPUTED_CURRENT_TABLES, COMPUTED_DAY_CRON, COMPUTED_DAY_TIMEZONE, CURRENT_OF_PROPERTY,
    CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE, CURRENT_SNAPSHOT_PROPERTY,
    CURRENT_TABLE_SUFFIX, GOLD_ADMINISTRATIVE_BOUNDARY_SERVED, GOLD_BUILDING_PANEL,
    GOLD_COMPLEX_CATALOG, GOLD_COMPLEX_SPATIAL_LOCATOR, GOLD_INDUSTRIAL_COMPLEX_BOUNDARY_SERVED,
    GOLD_LAND_USE_ZONE_AREA_BY_TILE, GOLD_LINEAGE_REVIEW_QUEUE, GOLD_NUMBER_WITHOUT_PLACE,
    GOLD_PARCEL_PANEL, GOLD_PLACE_ID_BRIDGE, GOLD_PLACE_ID_CHANGELOG, GOLD_PLACE_ID_REGISTRY,
    GOLD_PLACE_NUMBER, REFERENCE_LEGAL_DONG_CODE_CHANGE, REFERENCE_LEGAL_DONG_CODE_SNAPSHOT,
    SILVER_ADMINISTRATIVE_BOUNDARIES, SILVER_BUILDING_REGISTER_FLOORS,
    SILVER_BUILDING_REGISTER_TITLES, SILVER_BUILDING_REGISTER_UNITS,
    SILVER_BUILDING_REGISTER_UNIT_AREAS, SILVER_COMPLEX_PARCEL_MEMBERSHIPS,
    SILVER_COURT_AUCTION_APPRAISAL, SILVER_COURT_AUCTION_APPRAISAL_POINT,
    SILVER_COURT_AUCTION_APPRAISAL_REPORT, SILVER_COURT_AUCTION_APPRAISAL_REPORT_READ,
    SILVER_COURT_AUCTION_CASE, SILVER_COURT_AUCTION_CASE_DELIVERY,
    SILVER_COURT_AUCTION_CASE_DOCUMENT_READ, SILVER_COURT_AUCTION_CASE_FILING,
    SILVER_COURT_AUCTION_CASE_OBJECT, SILVER_COURT_AUCTION_CASE_PARTY,
    SILVER_COURT_AUCTION_CASE_RELATED, SILVER_COURT_AUCTION_CODE,
    SILVER_COURT_AUCTION_DIVIDEND_NOTICE, SILVER_COURT_AUCTION_DIVIDEND_OBJECT,
    SILVER_COURT_AUCTION_ITEM, SILVER_COURT_AUCTION_ITEM_ANNEX, SILVER_COURT_AUCTION_ITEM_DETAIL,
    SILVER_COURT_AUCTION_ITEM_OBJECT, SILVER_COURT_AUCTION_ITEM_PHOTO,
    SILVER_COURT_AUCTION_ITEM_SCHEDULE, SILVER_COURT_AUCTION_ITEM_SPEC,
    SILVER_COURT_AUCTION_SALE_NOTICE, SILVER_COURT_AUCTION_SALE_NOTICE_ITEM,
    SILVER_COURT_AUCTION_SALE_RESULT, SILVER_COURT_AUCTION_SALE_SPECIFICATION_READ,
    SILVER_COURT_AUCTION_SURVEY, SILVER_COURT_AUCTION_SURVEY_OBJECT,
    SILVER_COURT_AUCTION_SURVEY_TENANT, SILVER_INDUSTRIAL_COMPLEXES,
    SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES, SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT,
    SILVER_INDUSTRIAL_COMPLEX_NOTICE_DETAIL, SILVER_INDUSTRIAL_LAND_SALE_NOTICE_ATTACHMENT,
    SILVER_INDUSTRIAL_LAND_SALE_NOTICE_FETCH_ATTEMPT, SILVER_LAND_CHARACTERISTIC,
    SILVER_LAND_FOREST_LEDGER, SILVER_LAND_INDIVIDUAL_PRICE, SILVER_LAND_OWNERSHIP,
    SILVER_LAND_RIGHT_REGISTRATION, SILVER_LAND_TRANSFER_HISTORY, SILVER_LAND_TRANSFER_RELATION,
    SILVER_LAND_USE_PLAN, SILVER_LAND_USE_ZONE_AREA, SILVER_LAND_USE_ZONE_CODES,
    SILVER_LEGAL_DONG_CODE_CURRENT, SILVER_MAP_EDIT_LEDGER, SILVER_ONBID_ANNOUNCEMENT,
    SILVER_ONBID_ANNOUNCEMENT_BID_RESULT, SILVER_ONBID_ANNOUNCEMENT_DETAIL,
    SILVER_ONBID_ITEM_BID_INFO, SILVER_ONBID_ITEM_BID_RESULT, SILVER_ONBID_REAL_ESTATE_ITEM,
    SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL, SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
    SILVER_PARCEL_BOUNDARIES, SILVER_PARCEL_LINEAGE, SILVER_PARCEL_LINEAGE_RUN,
    SILVER_PARCEL_NUMBER_CHANGE_HISTORY, SILVER_PARCEL_REGISTRY, SILVER_REAL_TRANSACTION,
    SILVER_REAL_TRANSACTION_REJECTED, SILVER_REGISTERED_FACTORY, SILVER_SIGUNGU_CROSSWALK,
};
pub use lakehouse_lineage_event::{
    validate_lakehouse_lineage_event, LakehouseLineageEventError,
    LAKEHOUSE_LINEAGE_EVENT_SCHEMA_VERSION, LAKEHOUSE_LINEAGE_EVENT_TYPE,
};
pub use lakehouse_quality::{
    evaluate_lakehouse_quality_rules, LakehouseQualityError, LakehouseQualityEvaluation,
    LakehouseQualityRules, LAKEHOUSE_QUALITY_RULES_SCHEMA_VERSION,
};
pub use lakehouse_registry::{
    LakehouseArtifactFormat, LakehouseAssetKind, LakehouseAssetStatus, LakehouseCatalogProvider,
    LakehouseDataAsset, LakehouseDatasetVersion, LakehouseDatasetVersionState,
    LakehouseEnvironment, LakehouseNamespaceStatus, LakehouseObjectArtifact, LakehouseOwnerService,
    LakehouseRegistryLayer, LakehouseStorageNamespace, LakehouseStorageProvider,
    ParseLakehouseRegistryWireError,
};
pub use lakehouse_run_summary::{
    required_quality_metric_names, SparkRunIcebergReadbackValidation, SparkRunInput,
    SparkRunSummary, SparkRunSummaryError, SparkRunTarget, SparkRunWriteDisposition,
    SparkRunWriteMode, SPARK_RUN_SUMMARY_SCHEMA_VERSION,
};
pub use parcel_marker::GOLD_PARCEL_MARKER;
pub use place_filter_attribute::GOLD_PLACE_FILTER_ATTRIBUTE;
pub use place_link::{GOLD_PLACE_BUILDING_PANEL, GOLD_PLACE_LAND_PANEL, GOLD_PLACE_LINK};
pub use real_estate_broker::{SILVER_REAL_ESTATE_BROKER_MEMBER, SILVER_REAL_ESTATE_BROKER_OFFICE};
pub use search_name::GOLD_SEARCH_NAME;
pub use unit_official_price::{SILVER_UNIT_OFFICIAL_PRICE, SILVER_UNIT_OFFICIAL_PRICE_VERSIONS};
pub use unit_price_panel::GOLD_UNIT_PRICE_PANEL;
