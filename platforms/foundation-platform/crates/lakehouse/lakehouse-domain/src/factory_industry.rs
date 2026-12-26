//! The industry each registered factory reports, one row a factory.
//!
//! The factory register names no industry. `gold.factory_industry` gives a factory the one its company reports to the
//! employment and accident insurance (`silver.employment_insurance_workplace`) at the same place, or in the same
//! 시군구 where the name is one business's, and says by which rule. Never guessed from the products it makes.
use crate::lakehouse::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat, LakehouseRowKey,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
};
use crate::registered_factory::column;

const FACTORY_INDUSTRY_COLUMNS: &[LakehouseColumn] = &[
    column("factory_id", "string", true),
    column("place_id", "string", false),
    // In force; of a factory no place was found for, its 시군구 with five zeros, or null.
    column("legal_dong_code", "string", false),
    column("company_name", "string", true),
    // The register names an industrial complex for it.
    column("in_complex", "boolean", true),
    // The register's rows of the company at the place.
    column("factory_count", "int", true),
    // Five-digit codes of 한국표준산업분류 11차; empty where none is reported.
    column("industry_codes_json", "string", true),
    // `same_place`, `one_business_in_country` or `same_dong_or_road`; null where no workplace is the factory's.
    column("industry_basis", "string", false),
    // The most workers a matched workplace reports.
    column("worker_count", "int", false),
    column("source_snapshot_id", "string", true),
    column("published_at_utc", "timestamp", true),
    column("row_digest", "string", true),
];

/// The registered factories and the industries they report, built whole in one pass.
pub const GOLD_FACTORY_INDUSTRY: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.factory_industry"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["factory_id"]),
        twin: Some("gold.factory_industry"),
    },
    columns: FACTORY_INDUSTRY_COLUMNS,
    partition_spec: &[],
    sort_order: &["factory_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "factory_id is <place_id>:<company name>, or :<company name>:<address> where no place was found",
        "company_name is not empty",
    ],
    load: LakehouseLoadUnit::Derived,
};
