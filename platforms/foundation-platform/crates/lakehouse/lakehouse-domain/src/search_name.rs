//! The names text search finds, one row a name.
//!
//! `gold.search_name` holds every name the search index serves: the industrial complexes, the
//! 법정동 of every level, the registered factories, the roads of the register's road addresses. A build reads each source's current rows by its
//! contract's one rendering and the shared whole-table build appends the names whose digest moved
//! and a removal marker for a name that left, so the index follows the changed names only. Born as a
//! table of appended row versions under its own name: nothing is replaced.
use crate::lakehouse::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat, LakehouseRowKey,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
};

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

const SEARCH_NAME_COLUMNS: &[LakehouseColumn] = &[
    column("name_id", "string", true),
    column("kind", "string", true),
    column("name", "string", true),
    column("display_name", "string", true),
    column("aliases_json", "string", true),
    column("chosung", "string", true),
    column("sido", "string", false),
    column("sigungu", "string", false),
    column("legal_dong_code", "string", false),
    column("place_id", "string", false),
    column("complex_id", "string", false),
    column("lon", "double", false),
    column("lat", "double", false),
    // What the register says of a factory no parcel was found for; no other name has it.
    column("register_json", "string", false),
    column("source_snapshot_id", "string", true),
    column("published_at_utc", "timestamp", true),
    column("row_digest", "string", true),
];

/// The names the search index serves.
///
/// The key is `<kind>:<the source's key>`; the index's primary key is the same text. A name has no
/// partition: every source together is a few hundred thousand rows, built whole in one pass.
pub const GOLD_SEARCH_NAME: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.search_name"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["name_id"]),
        twin: Some("gold.search_name"),
    },
    columns: SEARCH_NAME_COLUMNS,
    partition_spec: &[],
    sort_order: &["name_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "name_id is kind:<source key>",
        "kind is complex, region, factory or road",
        "name is not empty",
    ],
    load: LakehouseLoadUnit::Derived,
};
