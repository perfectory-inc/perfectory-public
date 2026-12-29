//! The map edit ledger and the served boundary tables (industrial complex, administrative, parcel).
//! Moved out of `lakehouse.rs` unchanged.

use super::{
    LakehouseColumn, LakehouseEditionRead, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowKey, LakehouseRowVersions, LakehouseServingRole,
    LakehouseTableContract, LakehouseWriteDistribution,
};

pub(super) const SILVER_MAP_EDIT_LEDGER_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "unit",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "change_seq",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "feature_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "op",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_geojson",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "geometry_wkb",
        logical_type: "binary",
        required: false,
    },
    LakehouseColumn {
        name: "geometry_srid",
        logical_type: "int",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_checksum_sha256",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "properties_json",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "editor",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "edited_at",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "export_batch_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "ingested_at_utc",
        logical_type: "timestamp",
        required: true,
    },
    // The source state the edit is pinned to, written once when it is first
    // ledgered: the release it was saved over, the Silver snapshot that release was built from, and
    // the target's geometry checksum there (null when the source lacked the id). An edit whose
    // `base_source_snapshot_id` is null could not be pinned, and is stale.
    LakehouseColumn {
        name: "base_release_id",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "base_source_snapshot_id",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "base_geometry_checksum_sha256",
        logical_type: "string",
        required: false,
    },
];

/// Append-only lakehouse ledger of admin polygon edits.
pub const SILVER_MAP_EDIT_LEDGER: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.map_edit_ledger"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: None,
    },
    columns: SILVER_MAP_EDIT_LEDGER_COLUMNS,
    partition_spec: &[],
    sort_order: &["unit", "change_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "geometry_srid is the Silver CRS of the unit",
        "(unit, change_seq) unique",
        "op is upsert or delete",
        "an upsert carries geometry_wkb and geometry_geojson; a delete carries neither",
        "append_only",
    ],
    // 한 번의 내보내기가 편집 묶음 하나를 덧붙인다. 같은 change_seq 는 두 번 들어가지 않는다.
    load: LakehouseLoadUnit::Run {
        column: "export_batch_id",
    },
};

/// The tables born empty, read as empty while they hold no snapshot.
///
/// Their lane appends only events (a commit refuses an empty append), so the first commit is the
/// first event and a table that holds no snapshot holds no event yet, which is how Iceberg reads it.
/// A build reads one as empty then and pins it from its first commit; any other input that holds no
/// snapshot is one whose load has not run, and the build waits for it. The map-edit ledger: the store
/// held no edit when the fold moved to AWS (W135, its first ledger run on 2026-12-10 found nothing
/// pending in either unit). The closings: nothing is closed until a person first asks for it.
pub const BORN_EMPTY_TABLES: [&str; 2] = [
    SILVER_MAP_EDIT_LEDGER.table_name.as_str(),
    crate::SILVER_PUBLIC_CLOSING.table_name.as_str(),
];

pub(super) const GOLD_MAP_EDIT_STALE_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "unit",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "change_seq",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "feature_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "op",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "outcome",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "reason",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "silver_iceberg_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "export_batch_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "judged_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// The staff edits a served-Gold build does not apply.
///
/// The source changed under them. A row is appended each time an edit's outcome changes, so the
/// current list is, per unit and feature, the newest edit whose newest row is `stale`. Customers
/// see the official polygon for those; staff redraw them through the edit API.
pub const GOLD_MAP_EDIT_STALE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.map_edit_stale"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: None,
    },
    columns: GOLD_MAP_EDIT_STALE_COLUMNS,
    partition_spec: &[],
    sort_order: &["unit", "change_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "outcome is stale or applied; reason names why a stale edit is not applied and is null for an applied one",
        "a row is appended only when an edit's outcome changes; an edit with no row was applied",
        "append_only",
    ],
    // 접기 한 번(그 내보내기 묶음)이 결과가 바뀐 편집의 행을 덧붙인다.
    load: LakehouseLoadUnit::Run {
        column: "export_batch_id",
    },
};

pub(super) const GOLD_INDUSTRIAL_COMPLEX_BOUNDARY_SERVED_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "complex_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "official_complex_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_wkb",
        logical_type: "binary",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_srid",
        logical_type: "int",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_checksum_sha256",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "origin",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "silver_iceberg_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "edits_through_change_seq",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
    // ILIS's level of the complex: 0 or null a complex, above it a part of one, which the map leaves out.
    LakehouseColumn {
        name: "hierarchy_level",
        logical_type: "int",
        required: false,
    },
];

/// Gold projection of industrial complex boundaries, a complex's parts among them: current official Silver boundaries with every ledgered admin edit applied.
pub const GOLD_INDUSTRIAL_COMPLEX_BOUNDARY_SERVED: LakehouseTableContract =
    LakehouseTableContract {
        table_name: crate::TableName::new("gold.industrial_complex_boundary_served"),
        layer: LakehouseLayer::Gold,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Projection,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::Replaced {
            key: LakehouseRowKey::Columns(&["complex_id"]),
            // Its versions table since it moved to AWS.
            twin: Some("gold.industrial_complex_boundary"),
        },
        columns: GOLD_INDUSTRIAL_COMPLEX_BOUNDARY_SERVED_COLUMNS,
        partition_spec: &[],
        sort_order: &["complex_id"],
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: &[
            "geometry_srid = 5186",
            "one row per complex_id",
            "origin is source or edit",
            "geometry_checksum_sha256 is 64 lowercase hex",
        ],
        // silver.industrial_complex_boundary 와 silver.map_edit_ledger 에서 파생. 생산자가 overwrite 로 돌아 덮어쓴다.
        load: LakehouseLoadUnit::Derived,
    };

pub(super) const SILVER_ADMINISTRATIVE_BOUNDARIES_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "administrative_unit_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "scope_kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "canonical_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "display_name",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "parent_canonical_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "parent_display_name",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_wkb",
        logical_type: "binary",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_srid",
        logical_type: "int",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_checksum_sha256",
        logical_type: "string",
        required: true,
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
];

/// Canonical Silver `GeoParquet` table for legal-dong administrative boundaries, one
/// append-only snapshot per collected source.
pub const SILVER_ADMINISTRATIVE_BOUNDARIES: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.administrative_boundary"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::GeoParquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Editions {
        edition_column: "source_snapshot_id",
        newest_first: &["ingested_at_utc"],
        per: &[],
        read: LakehouseEditionRead::Newest,
    },
    columns: SILVER_ADMINISTRATIVE_BOUNDARIES_COLUMNS,
    partition_spec: &[],
    sort_order: &["source_snapshot_id", "canonical_code"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "geometry_srid = 4326",
        "(canonical_code, source_snapshot_id) unique",
        "administrative_unit_id is kept across renumbering; a new place gets the UUIDv5 of scope:legal-dong:<its first code>",
        "canonical_code is 10 digits",
        "geometry_checksum_sha256 is 64 lowercase hex",
        "append_only",
    ],
    // 한 번의 적재가 수집 원천 스냅숏 하나를 통째로 덧붙인다. 같은 source_snapshot_id 는 두 번 들어가지 않는다.
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

pub(super) const GOLD_ADMINISTRATIVE_BOUNDARY_SERVED_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "administrative_unit_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "scope_kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "canonical_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "display_name",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_wkb",
        logical_type: "binary",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_srid",
        logical_type: "int",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_checksum_sha256",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "origin",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "silver_iceberg_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "edits_through_change_seq",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// The administrative boundaries exactly as they are tiled: the newest Silver snapshot with every
/// ledgered `admin` edit applied.
pub const GOLD_ADMINISTRATIVE_BOUNDARY_SERVED: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.administrative_boundary_served"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["administrative_unit_id"]),
        // Its versions table since it moved to AWS.
        twin: Some("gold.administrative_boundary"),
    },
    columns: GOLD_ADMINISTRATIVE_BOUNDARY_SERVED_COLUMNS,
    partition_spec: &[],
    sort_order: &["administrative_unit_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "geometry_srid = 4326",
        "one row per administrative_unit_id",
        "(scope_kind, canonical_code) unique",
        "origin is source or edit",
        "geometry_checksum_sha256 is 64 lowercase hex",
    ],
    // silver.administrative_boundary 와 silver.map_edit_ledger 에서 파생. 생산자가 overwrite 로 돌아 덮어쓴다.
    load: LakehouseLoadUnit::Derived,
};

pub(super) const GOLD_PARCEL_BOUNDARY_SERVED_COLUMNS: &[LakehouseColumn] = &[
    // Null only on the rows written before the table was kept per place.
    LakehouseColumn {
        name: "place_id",
        logical_type: "string",
        required: false,
    },
    // The 법정동 the place was born in, which never changes: the build's part.
    LakehouseColumn {
        name: "place_unit",
        logical_type: "string",
        required: false,
    },
    // The place's current number: a label, which changes while the place stands.
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_wkb",
        logical_type: "binary",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_srid",
        logical_type: "int",
        required: true,
    },
    LakehouseColumn {
        name: "geometry_checksum_sha256",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "origin",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "silver_iceberg_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "edits_through_change_seq",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// The parcel boundaries exactly as they are tiled: one Silver `source_snapshot_id` with every
/// ledgered `parcels` edit applied, built on the Spark executors.
pub const GOLD_PARCEL_BOUNDARY_SERVED: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.parcel_boundary_served"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["pnu"]),
        // Its versions table since it moved to AWS.
        twin: Some("gold.parcel_boundary"),
    },
    columns: GOLD_PARCEL_BOUNDARY_SERVED_COLUMNS,
    // No partitions, for the reason silver.parcel_boundary has none: every reader takes the
    // whole snapshot.
    partition_spec: &[],
    sort_order: &["pnu"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "geometry_srid = 4326",
        "one row per pnu",
        "origin is source or edit",
        "geometry_checksum_sha256 is 64 lowercase hex",
    ],
    // silver.parcel_boundary 의 한 판과 silver.map_edit_ledger 에서 파생. 생산자가 overwrite 로 돌아 덮어쓴다.
    load: LakehouseLoadUnit::Derived,
};
