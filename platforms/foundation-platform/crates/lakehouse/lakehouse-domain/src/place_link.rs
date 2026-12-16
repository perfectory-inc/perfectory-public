//! Where each source row lies, and the first Gold keyed by where (root ADR-0646 §2-3).
//!
//! `gold.place_link` is step 2's one output: for each source row, the place id its PNU had on the
//! row's own date, the method that placed it, or the reason none did. `gold.place_building_panel`
//! is step 3's first Gold: the building register titles of each place id, read through the link
//! alone (no PNU key). `gold.place_land_panel` holds the land sources' documents of each place id,
//! one row a source: the columns today's `gold.parcel_panel` serves of each land source, keyed by
//! place id. All are tables of appended row versions under their own names (root ADR-0626 rule 7).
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

const LINK_COLUMNS: &[LakehouseColumn] = &[
    column("source", "string", true),
    column("scope", "string", true),
    column("row_key", "string", true),
    column("vintage_date", "date", true),
    column("source_pnu", "string", false),
    column("place_id", "string", false),
    column("method", "string", false),
    column("method_kind", "string", false),
    column("method_version", "long", false),
    column("unresolved_reason", "string", false),
    column("rules_version", "string", true),
    column("published_at_utc", "timestamp", true),
];

/// Step 2's one output and step 3's one place input (root ADR-0646 §2.1).
///
/// The key is the source, the 시도 of the source row's own code (a row that moves 시도 is another
/// key, as a bridge period of another scope is) and the source's row key. `source_pnu` is content,
/// never a key: no Gold joins two sources on it (§3).
pub const GOLD_PLACE_LINK: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.place_link"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["source", "scope", "row_key"]),
        twin: Some("gold.place_link"),
    },
    columns: LINK_COLUMNS,
    partition_spec: &["source", "scope"],
    sort_order: &["row_key"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "a row holds a place_id and its method, or an unresolved_reason, never both",
        "method_kind is official or inferred",
    ],
    load: LakehouseLoadUnit::Derived,
};

const BUILDING_PANEL_COLUMNS: &[LakehouseColumn] = &[
    column("scope", "string", true),
    column("place_id", "string", true),
    column("title_count", "long", true),
    column("buildings_json", "string", true),
    column("published_at_utc", "timestamp", true),
];

/// The building register titles of each place id (root ADR-0646 §3, the first slice of PR 4a):
/// a shadow no reader serves yet.
pub const GOLD_PLACE_BUILDING_PANEL: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.place_building_panel"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["scope", "place_id"]),
        twin: Some("gold.place_building_panel"),
    },
    columns: BUILDING_PANEL_COLUMNS,
    partition_spec: &["scope"],
    sort_order: &["place_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["title_count is the length of buildings_json"],
    load: LakehouseLoadUnit::Derived,
};

const LAND_PANEL_COLUMNS: &[LakehouseColumn] = &[
    column("scope", "string", true),
    column("source", "string", true),
    column("place_id", "string", true),
    column("row_count", "long", true),
    column("documents_json", "string", true),
    column("published_at_utc", "timestamp", true),
];

/// The land sources' documents of each place id (root ADR-0646 §3, coordinator 2026-12-10).
///
/// One row a (source, place id), its documents the fields `gold.parcel_panel` serves of that source
/// (the land characteristics' are its `characteristics_json`) with the source's own PNU as content.
/// A shadow no reader serves yet.
pub const GOLD_PLACE_LAND_PANEL: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.place_land_panel"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["scope", "source", "place_id"]),
        twin: Some("gold.place_land_panel"),
    },
    columns: LAND_PANEL_COLUMNS,
    partition_spec: &["scope"],
    sort_order: &["source", "place_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["row_count is the length of documents_json"],
    load: LakehouseLoadUnit::Derived,
};
