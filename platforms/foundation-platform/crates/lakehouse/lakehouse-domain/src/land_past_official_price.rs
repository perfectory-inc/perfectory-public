//! What a parcel's land cost in the four years before a release's own year: the past columns of the
//! `VWorld` D150 land price DBF. This year's price is `silver.land_individual_price` alone (the D151 CSV,
//! which holds more parcels and the day it was announced), so no value is in two tables.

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

const SILVER_LAND_PAST_OFFICIAL_PRICE_COLUMNS: &[LakehouseColumn] = &[
    column("pnu", "string", true),
    // `A7`: the year the release prices. The four columns below are the years before it.
    column("base_year", "int", true),
    // `A16`..`A19`, won per square metre. The provider writes 0 for a year without a price.
    column("price_per_m2_1_year_before", "long", false),
    column("price_per_m2_2_years_before", "long", false),
    column("price_per_m2_3_years_before", "long", false),
    column("price_per_m2_4_years_before", "long", false),
    column("source_record_id", "string", true),
    column("source_snapshot_id", "string", true),
    column("ingested_at_utc", "timestamp", true),
    // `removed` on a removal marker; null on every row the source holds.
    column("row_state", "string", false),
];

/// The official land price of the four years before each release's year, one row per parcel.
pub const SILVER_LAND_PAST_OFFICIAL_PRICE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.land_past_official_price"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["pnu"],
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: false,
    }),
    columns: SILVER_LAND_PAST_OFFICIAL_PRICE_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "base_year"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["pnu_not_null", "base_year_not_null"],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};
