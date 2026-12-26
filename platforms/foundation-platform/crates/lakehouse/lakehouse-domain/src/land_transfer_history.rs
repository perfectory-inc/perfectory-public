//! Named `AL_D157` CSV attributes; every parcel event remains in the timeline, and
//! the relation lines read from its reason sentences.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};

const SILVER_LAND_TRANSFER_HISTORY_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "legal_dong_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "legal_dong_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "ledger_kind_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "ledger_kind_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "jibun",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "transfer_history_seq",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "closure_seq",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "land_category_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "land_category",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "area_m2",
        logical_type: "double",
        required: false,
    },
    LakehouseColumn {
        name: "reason_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "reason",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "moved_at",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "erased_at",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "parcel_history_seq",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "data_reference_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source_sigungu_code",
        logical_type: "string",
        required: false,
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
    // `removed` on a removal marker; null on every row the source holds.
    LakehouseColumn {
        name: "row_state",
        logical_type: "string",
        required: false,
    },
];

/// Canonical source attributes without a second parcel geometry.
pub const SILVER_LAND_TRANSFER_HISTORY: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.land_transfer_history"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // A release appends only the rows of its changed keys and a removal marker per vanished
    // key. The source repeats a key within a release, so a key's version is every row of its
    // newest release: ordered by the release, all ties current.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        // 토지이력순번 orders a parcel's events; 토지이동이력순번 is the event's own number over the 시군구.
        key: &["pnu", "parcel_history_seq"],
        // Then the commit instant: a vintage loaded again outranks its earlier load.
        newest_first: &["source_snapshot_id", "ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: true,
    }),
    columns: SILVER_LAND_TRANSFER_HISTORY_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "transfer_history_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["pnu_not_null", "transfer_history_seq_not_null"],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        // The kind of the change that first named the row since the last full file.
        object_suffix_separator: Some("#"),
    },
};

const SILVER_LAND_TRANSFER_RELATION_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "transfer_history_seq",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "reason_code",
        logical_type: "string",
        required: true,
    },
    // `registration_conversion_from` (10), `registration_conversion_to` (11), `jibun_change_from` (43).
    LakehouseColumn {
        name: "relation_kind",
        logical_type: "string",
        required: true,
    },
    // The other parcel's 지번 as the sentence names it: `산12-3`, `12`; null when unparsed.
    LakehouseColumn {
        name: "related_jibun",
        logical_type: "string",
        required: false,
    },
    // The row's 법정동, the ledger digit (2 for 산) and the 본번·부번; null when unparsed.
    LakehouseColumn {
        name: "related_pnu",
        logical_type: "string",
        required: false,
    },
    // `parsed` or `unparsed`: a sentence of another form is kept and counted, never guessed.
    LakehouseColumn {
        name: "parse_status",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "reason",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "moved_at",
        logical_type: "string",
        required: false,
    },
    // The build: the history snapshot it read and the rules' version.
    LakehouseColumn {
        name: "source_record_id",
        logical_type: "string",
        required: true,
    },
    // A line is read from a table, not a file: always null. The removal markers' order names it.
    LakehouseColumn {
        name: "source_line_number",
        logical_type: "long",
        required: false,
    },
    // The history snapshot the build read.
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
    // `removed` on the marker of a line the history no longer holds.
    LakehouseColumn {
        name: "row_state",
        logical_type: "string",
        required: false,
    },
];

/// The relation lines of the land movement history.
///
/// One row per current event whose reason sentence names the other parcel of an official link
/// (등록전환 10·11, 지번변경 43), read from its fixed form. The lineage lane builds it from the
/// history's current rows when the history or the rules moved, and appends only the lines that
/// changed and a marker per line gone.
pub const SILVER_LAND_TRANSFER_RELATION: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.land_transfer_relation"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // Keyed as the history is; a build's instant orders a key's versions.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["pnu", "transfer_history_seq"],
        newest_first: &["ingested_at_utc"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: false,
    }),
    columns: SILVER_LAND_TRANSFER_RELATION_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "transfer_history_seq"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "(pnu, transfer_history_seq) unique",
        "relation_kind is registration_conversion_from, registration_conversion_to or jibun_change_from",
        "parse_status is parsed or unparsed",
        "related_pnu is present exactly when parse_status is parsed",
    ],
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};
