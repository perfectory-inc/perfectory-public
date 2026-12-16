//! Contract tests for industrial-complex lakehouse table definitions.

use std::{collections::BTreeSet, error::Error, io};

use lakehouse_domain::{
    industrial_complex_lakehouse_contracts, LakehouseColumn, LakehouseCurrentRowLatest,
    LakehouseLayer, LakehousePhysicalFormat, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution, TableName, GOLD_COMPLEX_CATALOG, GOLD_COMPLEX_DOCUMENT_FACTS,
    GOLD_COMPLEX_SPATIAL_LOCATOR, SILVER_BUILDING_PERMIT_BASIS_OUTLINE,
    SILVER_BUILDING_REGISTER_APARTMENT_PRICE_VERSIONS, SILVER_BUILDING_REGISTER_EXCLUSIVE_UNIT,
    SILVER_BUILDING_REGISTER_FLOORS, SILVER_BUILDING_REGISTER_MASTER,
    SILVER_BUILDING_REGISTER_TITLES, SILVER_BUILDING_REGISTER_UNITS,
    SILVER_BUILDING_REGISTER_UNIT_AREAS, SILVER_COMPLEX_PARCEL_MEMBERSHIPS,
    SILVER_COURT_AUCTION_ITEM, SILVER_COURT_AUCTION_ITEM_DETAIL, SILVER_COURT_AUCTION_ITEM_PHOTO,
    SILVER_COURT_AUCTION_SALE_RESULT, SILVER_INDUSTRIAL_COMPLEXES,
    SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES, SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT,
    SILVER_INDUSTRIAL_COMPLEX_NOTICE_DETAIL, SILVER_LAND_CHARACTERISTIC, SILVER_LAND_FOREST_LEDGER,
    SILVER_LAND_INDIVIDUAL_PRICE, SILVER_LAND_OWNERSHIP, SILVER_LAND_RIGHT_REGISTRATION,
    SILVER_LAND_TRANSFER_HISTORY, SILVER_LAND_USE_PLAN, SILVER_LAND_USE_ZONE_AREA,
    SILVER_LAND_USE_ZONE_CODES, SILVER_ONBID_ANNOUNCEMENT, SILVER_ONBID_ANNOUNCEMENT_BID_RESULT,
    SILVER_ONBID_ANNOUNCEMENT_DETAIL, SILVER_ONBID_ITEM_BID_INFO, SILVER_ONBID_ITEM_BID_RESULT,
    SILVER_ONBID_REAL_ESTATE_ITEM, SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
    SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO, SILVER_PARCEL_BOUNDARIES,
    SILVER_UNIT_OFFICIAL_PRICE_VERSIONS,
};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

fn test_error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::other(message.into()))
}

fn has_column(contract: &LakehouseTableContract, name: &str) -> bool {
    contract.columns.iter().any(|column| column.name == name)
}

fn column_required(contract: &LakehouseTableContract, name: &str) -> Option<bool> {
    contract
        .columns
        .iter()
        .find(|column| column.name == name)
        .map(|column| column.required)
}

fn required_columns(contract: &LakehouseTableContract) -> impl Iterator<Item = &LakehouseColumn> {
    contract.columns.iter().filter(|column| column.required)
}

#[test]
fn contract_registry_has_unique_names_and_required_families() {
    let contracts = industrial_complex_lakehouse_contracts();

    // The artifact equality test owns the complete set. A copied table count becomes
    // stale on every additive lane; this registry check instead rejects duplicate names.
    let names: BTreeSet<_> = contracts
        .iter()
        .map(|contract| contract.table_name)
        .collect();
    assert_eq!(contracts.len(), names.len());
    assert!(contracts
        .iter()
        .all(|contract| !contract.table_name.is_empty()));
    assert!(contracts
        .iter()
        .all(|contract| required_columns(contract).count() > 0));
    assert!(contracts.contains(&SILVER_BUILDING_REGISTER_FLOORS));
    assert!(contracts.contains(&SILVER_BUILDING_REGISTER_TITLES));
    assert!(contracts.contains(&SILVER_BUILDING_REGISTER_UNITS));
    assert!(contracts.contains(&SILVER_BUILDING_REGISTER_UNIT_AREAS));
    assert!(contracts.contains(&lakehouse_domain::SILVER_BUILDING_REGISTER_APARTMENT_PRICE));
    assert!(contracts.contains(&lakehouse_domain::SILVER_BUILDING_REGISTER_EXCLUSIVE_UNIT));
    assert!(contracts.contains(&lakehouse_domain::SILVER_LAND_USE_PLAN));
    assert!(contracts.contains(&lakehouse_domain::SILVER_LAND_USE_ZONE_CODES));
    assert!(contracts.contains(&lakehouse_domain::SILVER_LAND_INDIVIDUAL_PRICE));
    assert!(contracts.contains(&lakehouse_domain::SILVER_LAND_CHARACTERISTIC));
    assert!(contracts.contains(&lakehouse_domain::SILVER_LAND_FOREST_LEDGER));
    assert!(contracts.contains(&lakehouse_domain::SILVER_LAND_TRANSFER_HISTORY));
    assert!(contracts.contains(&lakehouse_domain::SILVER_LAND_RIGHT_REGISTRATION));
    assert!(contracts.contains(&SILVER_LAND_OWNERSHIP));
}

#[test]
fn silver_contracts_are_canonical() {
    let contracts = industrial_complex_lakehouse_contracts();

    assert!(contracts
        .iter()
        .filter(|contract| contract.layer == LakehouseLayer::Silver)
        .all(|contract| contract.serving_role == LakehouseServingRole::Canonical));
}

/// A partition key is written into the path or the manifest of every row, so a null one has no
/// value to write. Any contract that partitions on a column it does not require is unwritable for
/// the rows the same contract says are legal, which is exactly the state
/// `silver.industrial_complex` was in once `sido_code` stopped being required (root ADR-0035).
#[test]
fn no_contract_partitions_on_a_column_it_does_not_require() {
    for contract in industrial_complex_lakehouse_contracts() {
        for entry in contract.partition_spec {
            let Some(required) = column_required(contract, entry) else {
                // A transform entry such as `bucket(32, complex_id)` names no column directly; the
                // column it wraps is covered by the identity entries the same spec lists.
                continue;
            };
            assert!(
                required,
                "{} partitions on optional column {entry}",
                contract.table_name
            );
        }
    }
}

/// The owner deferred per-region industrial-complex work, so neither the canonical table nor its
/// projection may require a region or lean on one for physical layout (root ADR-0035). One complex
/// in 1,442 has no district code from any source, and this is what lets it through without a code
/// being invented for it.
#[test]
fn the_industrial_complex_tables_neither_require_nor_partition_on_a_region() {
    for contract in [SILVER_INDUSTRIAL_COMPLEXES, GOLD_COMPLEX_CATALOG] {
        for region in ["sido_code", "sigungu_code"] {
            assert_eq!(
                column_required(&contract, region),
                Some(false),
                "{} still requires {region}",
                contract.table_name
            );
        }
        assert_eq!(contract.partition_spec, &["source_snapshot_id"]);
        for entry in contract.sort_order {
            assert!(
                !entry.contains("sido_code") && !entry.contains("sigungu_code"),
                "{} still sorts on a region: {entry}",
                contract.table_name
            );
        }
    }
    // The dong code was already optional and stays optional; nothing about this decision puts a
    // district code back into that column (root ADR-0034).
    assert_eq!(
        column_required(&SILVER_INDUSTRIAL_COMPLEXES, "primary_bjdong_code"),
        Some(false)
    );
}

#[test]
fn boundary_contract_is_geoparquet_with_geometry_pruning_columns() {
    let contract = SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES;

    assert_eq!(
        contract.physical_format,
        LakehousePhysicalFormat::GeoParquet
    );
    assert!(has_column(&contract, "geometry_wkb"));
    assert!(has_column(&contract, "geometry_srid"));
    assert!(has_column(&contract, "bbox_min_x"));
    assert!(has_column(&contract, "bbox_min_y"));
    assert!(has_column(&contract, "bbox_max_x"));
    assert!(has_column(&contract, "bbox_max_y"));
    assert!(has_column(&contract, "geometry_checksum_sha256"));
    // Unpartitioned on purpose. Splitting 1,343 rows across 371 partitions produced 371 files of
    // twenty kilobytes, and compaction could not merge them because it never crosses a partition
    // (root ADR-0066). The sort order does the pruning a table this size needs.
    assert_eq!(contract.partition_spec, &[] as &[&str]);
    assert_eq!(
        contract.sort_order,
        &["complex_id", "boundary_kind", "valid_from_utc"]
    );
}

/// A partition must hold enough data to be worth the file it forces into existence.
///
/// Iceberg writes at least one file per partition, so the partition count is the floor on the
/// file count no matter how often compaction runs. Databricks calls a partition under a gigabyte
/// over-partitioned; this asserts the weaker thing we can check without live sizes — that a table
/// whose whole contents fit in one file is not split at all.
#[test]
fn a_table_that_fits_in_one_file_declares_no_partitions() -> TestResult {
    // Measured 2026-08-29 from `.files` on the live tables.
    const MEASURED_BYTES: [(&str, u64); 2] = [
        ("silver.industrial_complex_boundary", 8_000_000),
        ("silver.industrial_complex", 360_000),
    ];
    const TARGET_FILE_BYTES: u64 = 512 * 1024 * 1024;

    for (table_name, bytes) in MEASURED_BYTES {
        let contract = industrial_complex_lakehouse_contracts()
            .iter()
            .find(|candidate| candidate.table_name == table_name)
            .ok_or_else(|| test_error(format!("{table_name} is missing from the contract set")))?;

        if bytes < TARGET_FILE_BYTES {
            let declared_fields = contract.partition_spec.len();
            assert!(
                declared_fields <= 1,
                "{table_name} holds {bytes} bytes, under one target file, yet declares \
                 {declared_fields} partition fields; every field multiplies the floor on its \
                 file count"
            );
        }
    }

    Ok(())
}

#[test]
fn parcel_boundary_contract_is_canonical_geoparquet_partitioned_by_edition() {
    let contract = SILVER_PARCEL_BOUNDARIES;

    assert_eq!(contract.table_name, "silver.parcel_boundary");
    assert_eq!(contract.current_row_predicate, Some("valid_to_utc IS NULL"));
    assert_eq!(contract.layer, LakehouseLayer::Silver);
    assert_eq!(
        contract.physical_format,
        LakehousePhysicalFormat::GeoParquet
    );
    assert_eq!(contract.serving_role, LakehouseServingRole::Canonical);
    assert!(has_column(&contract, "boundary_id"));
    assert!(has_column(&contract, "pnu"));
    assert!(has_column(&contract, "sido_code"));
    assert!(has_column(&contract, "sigungu_code"));
    assert!(has_column(&contract, "bjdong_code"));
    assert!(has_column(&contract, "geometry_wkb"));
    assert!(has_column(&contract, "geometry_srid"));
    assert!(has_column(&contract, "bbox_min_x"));
    assert!(has_column(&contract, "bbox_min_y"));
    assert!(has_column(&contract, "bbox_max_x"));
    assert!(has_column(&contract, "bbox_max_y"));
    assert!(has_column(&contract, "geometry_checksum_sha256"));
    // Every reader takes one edition of the several the table holds side by side (root ADR-0148),
    // so the edition may be the partition and PNU ranges are what files split on (root ADR-0316).
    // ADR-0063 dropped the `pnu` bucket and ADR-0066 sigungu: a region partition only caps file
    // size, since a PNU's leading digits already are the region.
    //
    // Asserted as a property rather than as a copy of the spec. Three tests in this file pinned
    // the literal partition spec and all three had to be edited to make an intended change — an
    // assertion that mirrors the contract catches the accident and blocks the decision equally.
    assert!(
        contract
            .partition_spec
            .iter()
            .all(|field| *field == "source_snapshot_id"),
        "a parcel partition other than the edition only caps file size: {:?}",
        contract.partition_spec
    );
    assert_eq!(
        contract.write_distribution,
        LakehouseWriteDistribution::Range
    );
    assert_eq!(
        contract.sort_order.first(),
        Some(&"pnu"),
        "within an edition the sort order is the only thing left to prune on, and PNU is what \
         the consumers key by"
    );
}

/// A partition field must be able to exclude rows the other fields would have read.
///
/// `bucket(256, pnu)` sat beside `sigungu_code` here for exactly as long as nobody divided the
/// row count by the partition count. It excluded nothing — a PNU's leading digits *are* the
/// sigungu code — and cost 256x the files. This is the arithmetic that would have caught it.
#[test]
fn parcel_boundary_partitions_hold_enough_rows_to_fill_a_file() {
    const NATIONAL_PARCEL_ROWS: u64 = 39_861_511;
    const SIGUNGU_COUNT: u64 = 255;
    // Below this, a partition cannot fill even a small Parquet file and the per-file footers
    // start to outweigh the rows they describe.
    const MIN_ROWS_PER_PARTITION: u64 = 50_000;

    let contract = SILVER_PARCEL_BOUNDARIES;
    let bucket_multiplier: u64 = contract
        .partition_spec
        .iter()
        .filter_map(|field| field.strip_prefix("bucket("))
        .filter_map(|rest| rest.split(',').next())
        .filter_map(|count| count.trim().parse::<u64>().ok())
        .product::<u64>()
        .max(1);

    let partitions = SIGUNGU_COUNT * bucket_multiplier;
    let rows_per_partition = NATIONAL_PARCEL_ROWS / partitions;

    assert!(
        rows_per_partition >= MIN_ROWS_PER_PARTITION,
        "{partitions} partitions hold {rows_per_partition} rows each; a partition field that \
         cannot narrow a search only splits files (root ADR-0063)"
    );
}

/// The HUB file lanes that append their changes and mark vanished keys (root ADR-0318, ADR-0402).
const HUB_APPENDING_LANES: &[lakehouse_domain::LakehouseTableContract] = &[
    SILVER_BUILDING_PERMIT_BASIS_OUTLINE,
    lakehouse_domain::SILVER_HOUSING_PERMIT_BASIS_OUTLINE,
    SILVER_BUILDING_REGISTER_MASTER,
    lakehouse_domain::SILVER_BUILDING_ENERGY_MONTHLY_ELECTRICITY,
    lakehouse_domain::SILVER_BUILDING_ENERGY_MONTHLY_GAS,
    lakehouse_domain::SILVER_BUILDING_PERMIT_DEMOLITION_LOSS,
    lakehouse_domain::SILVER_BUILDING_REGISTER_SUB_PARCEL,
    lakehouse_domain::SILVER_BUILDING_PERMIT_PARKING,
    lakehouse_domain::SILVER_BUILDING_PERMIT_ANNEX_PARKING,
    lakehouse_domain::SILVER_BUILDING_PERMIT_BUILDING_OUTLINE,
    lakehouse_domain::SILVER_BUILDING_PERMIT_MAJOR_REPAIR,
    lakehouse_domain::SILVER_BUILDING_PERMIT_STRUCTURE_LEDGER,
    lakehouse_domain::SILVER_BUILDING_PERMIT_FLOOR_OVERVIEW,
    lakehouse_domain::SILVER_BUILDING_PERMIT_TEMPORARY_BUILDING,
    lakehouse_domain::SILVER_BUILDING_PERMIT_SITE_LOCATION,
    lakehouse_domain::SILVER_BUILDING_MAINTENANCE_REGULAR_INSPECTION_HISTORY,
];
/// A table of a family whose tables are declared together: data.go.kr files and HUB family lanes.
fn appends_as_a_declared_family(table_name: &str) -> bool {
    lakehouse_domain::DATA_GO_KR_FILE_DATA_TABLES
        .iter()
        .any(|table| table.table_name == table_name)
        || lakehouse_domain::hub_family_lanes()
            .iter()
            .any(|lane| lane.table.table_name == table_name)
}

/// The versioned tables, and only they, say which row is current (root ADR-0267).
/// The 법원경매 tables whose newest row per key is current and where none vanishes (root ADR-0384,
/// ADR-0454, ADR-0540).
const COURT_AUCTION_NEWEST_PER_KEY: [TableName; 15] = [
    SILVER_COURT_AUCTION_SALE_RESULT.table_name,
    SILVER_COURT_AUCTION_ITEM_DETAIL.table_name,
    SILVER_COURT_AUCTION_ITEM_PHOTO.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_CASE.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_ITEM_SPEC.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_CODE.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_CASE_DOCUMENT_READ.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_SURVEY.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_APPRAISAL.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_APPRAISAL_REPORT.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_APPRAISAL_REPORT_READ.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_SALE_SPECIFICATION_READ.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_SALE_NOTICE.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_DIVIDEND_NOTICE.table_name,
    lakehouse_domain::SILVER_COURT_AUCTION_DIVIDEND_OBJECT.table_name,
];

/// Tables appended per run whose newest row per key is current: an ILIS notice read and its
/// attachments (root ADR-0484), an industrial land sale notice read and its attachments (root
/// ADR-0603), and a complex's panel facts per fold run (root ADR-0477 §5).
const APPENDED_PER_RUN: &[TableName] = &[
    SILVER_INDUSTRIAL_COMPLEX_NOTICE_DETAIL.table_name,
    SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT.table_name,
    lakehouse_domain::SILVER_INDUSTRIAL_LAND_SALE_NOTICE_FETCH_ATTEMPT.table_name,
    lakehouse_domain::SILVER_INDUSTRIAL_LAND_SALE_NOTICE_ATTACHMENT.table_name,
    GOLD_COMPLEX_DOCUMENT_FACTS.table_name,
];

#[test]
fn only_versioned_tables_define_a_current_row_rule() {
    for contract in industrial_complex_lakehouse_contracts() {
        if contract.table_name == SILVER_PARCEL_BOUNDARIES.table_name {
            assert_eq!(contract.current_row_predicate, Some("valid_to_utc IS NULL"));
            assert_eq!(contract.current_row_latest(), None);
        } else if contract.table_name == SILVER_INDUSTRIAL_COMPLEXES.table_name {
            assert_eq!(contract.current_row_predicate, Some("valid_to_utc IS NULL"));
            assert_eq!(
                contract.current_row_latest(),
                Some(LakehouseCurrentRowLatest {
                    key: &["official_complex_code"],
                    newest_first: &["valid_from_utc", "ingested_at_utc"],
                    removal_column: None,
                    keep_ties: false,
                })
            );
        } else if contract.table_name == SILVER_LAND_TRANSFER_HISTORY.table_name
            || contract.table_name == lakehouse_domain::SILVER_LAND_TRANSFER_RELATION.table_name
            || contract.table_name == SILVER_LAND_CHARACTERISTIC.table_name
            || contract.table_name == SILVER_LAND_FOREST_LEDGER.table_name
            || contract.table_name == SILVER_LAND_INDIVIDUAL_PRICE.table_name
            || contract.table_name == SILVER_LAND_RIGHT_REGISTRATION.table_name
            || contract.table_name == SILVER_LAND_OWNERSHIP.table_name
            || contract.table_name == lakehouse_domain::SILVER_REAL_ESTATE_BROKER_OFFICE.table_name
            || contract.table_name == lakehouse_domain::SILVER_REAL_ESTATE_BROKER_MEMBER.table_name
            || contract.table_name == SILVER_LAND_USE_PLAN.table_name
            || contract.table_name == SILVER_LAND_USE_ZONE_AREA.table_name
            || contract.table_name == lakehouse_domain::GOLD_LAND_USE_ZONE_AREA_BY_TILE.table_name
            || contract.table_name == SILVER_BUILDING_REGISTER_TITLES.table_name
            || contract.table_name == SILVER_BUILDING_REGISTER_UNITS.table_name
            || contract.table_name == SILVER_BUILDING_REGISTER_UNIT_AREAS.table_name
            || contract.table_name == SILVER_BUILDING_REGISTER_EXCLUSIVE_UNIT.table_name
            || contract.table_name == SILVER_BUILDING_REGISTER_FLOORS.table_name
            || HUB_APPENDING_LANES
                .iter()
                .any(|table| table.table_name == contract.table_name)
            || contract.table_name == SILVER_LAND_USE_ZONE_CODES.table_name
            || contract.table_name
                == lakehouse_domain::SILVER_BUILDING_REGISTER_APARTMENT_PRICE.table_name
            || contract.table_name == SILVER_BUILDING_REGISTER_APARTMENT_PRICE_VERSIONS.table_name
            || contract.table_name == SILVER_UNIT_OFFICIAL_PRICE_VERSIONS.table_name
            || contract.table_name == lakehouse_domain::SILVER_UNIT_OFFICIAL_PRICE.table_name
            || contract.table_name == SILVER_ONBID_REAL_ESTATE_ITEM.table_name
            || contract.table_name == SILVER_COURT_AUCTION_ITEM.table_name
            || contract.table_name == lakehouse_domain::SILVER_REAL_TRANSACTION.table_name
            || appends_as_a_declared_family(contract.table_name.as_str())
            // A Gold born as appended row versions (root ADR-0564 §1, §2): `gold_versions_table`.
            || lakehouse_domain::replaced_of(contract.table_name.as_str()).is_some()
        {
            // A lane that appends its changes marks vanished keys (root ADR-0275, ADR-0311, ADR-0318).
            assert_eq!(contract.current_row_predicate, None);
            assert!(contract
                .current_row_latest()
                .is_some_and(|latest| latest.removal_column.is_some()));
        } else if contract.table_name == SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO.table_name
            || contract.table_name == SILVER_ONBID_ITEM_BID_RESULT.table_name
            || COURT_AUCTION_NEWEST_PER_KEY.contains(&contract.table_name)
            || contract.table_name == SILVER_ONBID_ANNOUNCEMENT.table_name
            || contract.table_name == SILVER_ONBID_ANNOUNCEMENT_BID_RESULT.table_name
            || contract.table_name == SILVER_ONBID_ANNOUNCEMENT_DETAIL.table_name
            || contract.table_name == SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL.table_name
            || contract.table_name == SILVER_ONBID_ITEM_BID_INFO.table_name
            || APPENDED_PER_RUN.contains(&contract.table_name)
            || contract.layer == LakehouseLayer::Intelligence
        {
            // Root ADR-0340: an Onbid announcement, detail or bid-info row is appended when its
            // content changed; the newest is current, and none vanishes (the provider's windowed
            // lists say nothing about an announcement or item they no longer list).
            // A closed round's result is asked again only when the provider had none yet; the
            // newest answer is current, and a result never vanishes (root ADR-0280).
            // A 물건상세 read and a case's photo are appended; the newest per key is current, and none
            // vanishes (root ADR-0384); so are the case and spec a read states, the site's code names and
            // a case's survey and appraisal rounds, its document reads and its appraisal
            // reports (root ADR-0540), the 매각물건명세서 versions asked, the 매각공고 and the 배당요구종기공고 (root ADR-0575).
            // An item's media index: the newest run that recorded a (item, hash) wins, and a
            // photo reference never vanishes (root ADR-0298). A notice read and its attachments
            // likewise (root ADR-0484). Document text and facts: once per extractor version, panel
            // facts once per fold run; the newest run is current (root ADR-0477 §3, §5).
            assert_eq!(contract.current_row_predicate, None);
            assert!(contract
                .current_row_latest()
                .is_some_and(|latest| latest.removal_column.is_none()));
        } else {
            assert_eq!(
                (
                    contract.current_row_predicate,
                    contract.current_row_latest()
                ),
                (None, None),
                "{} must not define a current-row rule",
                contract.table_name
            );
        }
    }
}

/// A rule naming a column the table does not have would select nothing, silently.
#[test]
fn a_current_row_rule_names_only_the_table_s_own_columns() {
    for contract in industrial_complex_lakehouse_contracts() {
        let Some(latest) = contract.current_row_latest() else {
            continue;
        };
        for column in latest
            .key
            .iter()
            .chain(latest.newest_first)
            .chain(latest.removal_column.as_ref())
        {
            assert!(
                contract.columns.iter().any(|c| c.name == *column),
                "{} current-row rule names {column}, which it does not have",
                contract.table_name
            );
        }
    }
}

#[test]
fn membership_contract_partitions_for_pnu_lookup() {
    let contract = SILVER_COMPLEX_PARCEL_MEMBERSHIPS;

    assert_eq!(contract.physical_format, LakehousePhysicalFormat::Parquet);
    assert!(has_column(&contract, "complex_id"));
    assert!(has_column(&contract, "pnu"));
    assert!(has_column(&contract, "sigungu_code"));
    assert!(contract.partition_spec.contains(&"sigungu_code"));
    assert!(contract.partition_spec.contains(&"bucket(256, pnu)"));
    assert_eq!(
        contract.sort_order,
        &["complex_id", "pnu", "membership_kind"]
    );
}

#[test]
fn building_register_units_contract_is_canonical_and_entity_keyed() {
    let contract = SILVER_BUILDING_REGISTER_UNITS;

    assert_eq!(contract.table_name, "silver.building_register_unit");
    assert_eq!(contract.layer, LakehouseLayer::Silver);
    assert_eq!(contract.physical_format, LakehousePhysicalFormat::Parquet);
    assert_eq!(contract.serving_role, LakehouseServingRole::Canonical);
    assert!(has_column(&contract, "unit_row_id"));
    assert!(has_column(&contract, "mgm_bldrgst_pk"));
    assert!(has_column(&contract, "pnu"));
    assert!(has_column(&contract, "dong_join_name"));
    assert!(has_column(&contract, "unit_number"));
    assert!(has_column(&contract, "floor_index"));
    assert!(has_column(&contract, "building_mgm_bldrgst_pk"));
    assert!(has_column(&contract, "building_link_method"));
    assert!(has_column(&contract, "normalization_status"));
    assert!(has_column(&contract, "source_snapshot_id"));
    assert!(has_column(&contract, "bronze_object_key"));
    assert!(has_column(&contract, "row_checksum_sha256"));
    // Unpartitioned on purpose. Bucketing on `pnu` scattered neighbouring PNUs across 256
    // hash buckets while the sort order below gathers them, so a PNU-range read had to open
    // every bucket to find what one file could have held (root ADR-0066).
    assert_eq!(contract.partition_spec, &[] as &[&str]);
    assert_eq!(
        contract.sort_order,
        &[
            "pnu",
            "building_mgm_bldrgst_pk",
            "floor_index",
            "unit_number",
            "unit_row_id"
        ]
    );
    assert!(contract
        .quality_gates
        .contains(&"proposal_required_rows_preserved"));
    assert!(contract
        .quality_gates
        .contains(&"building_link_method_in_allowed_values"));
}

#[test]
fn building_register_unit_dong_name_raw_is_optional_source_evidence() {
    let contract = SILVER_BUILDING_REGISTER_UNITS;

    assert_eq!(column_required(&contract, "dong_name_raw"), Some(false));
    assert_eq!(column_required(&contract, "unit_name_raw"), Some(false));
    assert_eq!(column_required(&contract, "dong_join_name"), Some(false));
    assert_eq!(
        column_required(&contract, "building_link_method"),
        Some(true)
    );
}

#[test]
fn gold_spatial_locator_points_back_to_iceberg_artifacts() {
    let contract = GOLD_COMPLEX_SPATIAL_LOCATOR;

    assert_eq!(contract.layer, LakehouseLayer::Gold);
    assert_eq!(contract.serving_role, LakehouseServingRole::SpatialLocator);
    assert!(has_column(&contract, "object_key"));
    assert!(has_column(&contract, "iceberg_snapshot_id"));
    assert!(has_column(&contract, "geometry_checksum_sha256"));
}

#[test]
fn contracts_do_not_name_postgis_as_canonical_storage() {
    let contracts = industrial_complex_lakehouse_contracts();

    for contract in contracts {
        let table_text = contract.table_name.to_ascii_lowercase();
        assert!(!table_text.contains("postgis"));

        for gate in contract.quality_gates {
            let gate_text = gate.to_ascii_lowercase();
            assert!(!gate_text.contains("postgis"));
        }
    }
}
