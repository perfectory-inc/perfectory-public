//! The legal-dong code reference tables, parcel lineage and registry, and the place-id tables.
//! Moved out of `lakehouse.rs` unchanged.

use super::{
    LakehouseColumn, LakehouseEditionRead, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowKey, LakehouseRowVersions, LakehouseServingRole,
    LakehouseTableContract, LakehouseWriteDistribution,
};

pub(super) const REFERENCE_LEGAL_DONG_CODE_SNAPSHOT_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "region_cd",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "full_name",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "status",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "snapshot_date",
        logical_type: "date",
        required: true,
    },
    LakehouseColumn {
        name: "source_record_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "ingested_at_utc",
        logical_type: "timestamp",
        required: true,
    },
    // code.go.kr 전체 표가 더 주는 칸. 옛 전체자료 파일 적재분에는 없으므로 비어 있다.
    LakehouseColumn {
        name: "parent_cd",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "created_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "abolished_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "lowest_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "jumin_cd",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "jijuk_cd",
        logical_type: "string",
        required: false,
    },
];

/// Every snapshot of the official 법정동 code list.
///
/// The 전체자료 file carries code, full name and 존재/폐지 only; the code.go.kr full table adds the parent code,
/// 생성일, 폐지일, the lowest name and the 주민/지적 codes. Dates are `YYYYMMDD` text, blank when the
/// source leaves them blank.
pub const REFERENCE_LEGAL_DONG_CODE_SNAPSHOT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.legal_dong_code"),
    layer: LakehouseLayer::Reference,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Editions {
        edition_column: "snapshot_date",
        newest_first: &["snapshot_date"],
        per: &[],
        read: LakehouseEditionRead::Newest,
    },
    columns: REFERENCE_LEGAL_DONG_CODE_SNAPSHOT_COLUMNS,
    partition_spec: &[],
    sort_order: &["snapshot_date", "region_cd"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(snapshot_date, region_cd) unique",
        "region_cd is 10 digits",
        "status is 존재 or 폐지",
    ],
    // 스냅숏 파일 하나가 한 번의 적재다. 같은 파일을 두 번 넣지 않는다.
    load: LakehouseLoadUnit::Object {
        column: "source_record_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

pub(super) const REFERENCE_LEGAL_DONG_CODE_CHANGE_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "change_key",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "old_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "new_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "level",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "effective_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "rule_verdict",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "detail",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "derivation_run_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "recorded_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// Every 법정동 code change the data implies, old code → new code.
///
/// From downloaded data only. `source` names the evidence:
/// `derived:code-go-kr:date+name:<day>` (the date + name rule over the full table),
/// `derived:parcel-jibun:<snapshots>` (the 지번 sets of two parcel snapshots),
/// `official:parcel-history` (`silver.parcel_number_change_history`, the 필지고유번호변동연혁 links), `derived:children` (a 시군구 or
/// 시도 rolled up from its 동) or `steward:<who>`. Append-only: a change is recorded once, keyed by
/// `change_key`; a load is one derivation run or one steward decision. A derived pair that official
/// evidence of the same change contradicts is withdrawn by a `supersession` row naming it:
/// the row stays, and every view reads the pair in force instead.
pub const REFERENCE_LEGAL_DONG_CODE_CHANGE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.legal_dong_code_change"),
    layer: LakehouseLayer::Reference,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: None,
    },
    columns: REFERENCE_LEGAL_DONG_CODE_CHANGE_COLUMNS,
    partition_spec: &[],
    sort_order: &["effective_date", "old_code"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "change_key unique",
        "kind is pair or supersession",
        "a pair names old_code and new_code",
        "a supersession names the pair it withdraws in old_code and new_code",
    ],
    // 도출 실행 한 번(표 키 + 실행 시각), 또는 스튜어드 결정 파일 하나가 한 번의 적재다. 이미 있는
    // change_key 는 적재 전에 걸러 내므로 같은 변경을 다시 도출해도 다시 넣지 않는다.
    load: LakehouseLoadUnit::Object {
        column: "derivation_run_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

pub(super) const SILVER_SIGUNGU_CROSSWALK_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "build_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "level",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "old_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "new_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "effective_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "source",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "legal_dong_snapshot_date",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "legal_dong_snapshot_record",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "change_table_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "built_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

pub(super) const SILVER_LEGAL_DONG_CODE_CURRENT_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "level",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "current_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "status",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "hops",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "last_hop_effective",
        logical_type: "string",
        required: false,
    },
];

/// Each code the code change table moves, resolved to the code in force today.
///
/// SSOT item 1: the one resolution every stage reads. A current table computed from the change table at its head and
/// the run's day (`current_tables`' computed kind): the commit of the change table and
/// the pairing lane's run replace its rows.
pub const SILVER_LEGAL_DONG_CODE_CURRENT: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.legal_dong_code_current"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["code"]),
        twin: None,
    },
    columns: SILVER_LEGAL_DONG_CODE_CURRENT_COLUMNS,
    partition_spec: &[],
    sort_order: &["code"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["code unique", "status is current, split or cycle"],
    load: LakehouseLoadUnit::Derived,
};

/// The 시군구 crosswalk the HUB exports compose PNUs through.
///
/// It is the 시군구 view of the code change table (one record of code changes, this
/// is its view, not a second record), one build per pairing run, old → new like the table.
///
/// A build holds the merged 시도 the cadastral parcel set does not carry yet (`level` `sido`, one row
/// per superseded 시도 code) and the 시군구 pairs from one onto the other (`level` `sigungu`), with the
/// full-table snapshot and the change table snapshot it was built from (the pairing
/// lane writes it on AWS, where the host's projection file cannot be read). A reader takes the newest
/// build and refuses one whose change table snapshot is not the table's current one.
pub const SILVER_SIGUNGU_CROSSWALK: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.sigungu_crosswalk"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    // A build is an edition: the newest is the crosswalk (`run-lineage-stewardship`).
    row_versions: LakehouseRowVersions::Editions {
        edition_column: "build_id",
        newest_first: &["built_at_utc"],
        per: &[],
        read: LakehouseEditionRead::Newest,
    },
    columns: SILVER_SIGUNGU_CROSSWALK_COLUMNS,
    partition_spec: &[],
    sort_order: &["build_id", "level", "old_code"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(build_id, level, old_code, new_code) unique",
        "level is sido or sigungu",
        "a sido row names 2-digit codes and a sigungu row 5-digit codes",
        "one build names one change table snapshot",
    ],
    // 짝짓기 실행 한 번(빌드)이 한 번의 적재다.
    load: LakehouseLoadUnit::Object {
        column: "build_id",
        object_prefix: None,
        object_suffix_separator: None,
    },
};

pub(super) const SILVER_PARCEL_LINEAGE_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "predecessor_pnu",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "successor_pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "relation",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "cardinality",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "effective_date",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "grade",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "evidence_kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "evidence_ref",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "from_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "to_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "rules_version",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "derivation_run_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "derived_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// Old parcel -> new parcel, with relation, grade and evidence, for one pair of cadastral snapshots.
/// Append-only; the effective link is the highest grade per parcel.
pub const SILVER_PARCEL_LINEAGE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.parcel_lineage"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: Some("lineage_steward_read.steward_resolved"),
    },
    columns: SILVER_PARCEL_LINEAGE_COLUMNS,
    partition_spec: &[],
    sort_order: &["to_snapshot_id", "successor_pnu"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "grade is official, inferred, code_derived, evidence_strong, evidence_weak, needs_review or pending",
        "relation is code_change, jurisdiction_transfer, registration_conversion, jibun_change, parcel_number_change, merge, split, resurvey or other",
        "a rules v3 row is 1:1: evidence_kind is the method that made it and grade the method's kind, official or inferred",
        "predecessor_pnu is empty only for pending",
        "polygon overlap is never evidence",
    ],
    // 스냅숏 쌍·규칙 판마다 도출 한 번이 한 번의 적재다. 같은 도출을 두 번 쌓지 않는다.
    load: LakehouseLoadUnit::Run {
        column: "derivation_run_id",
    },
};

pub(super) const SILVER_PARCEL_LINEAGE_RUN_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "from_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "to_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "sido",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "rules_version",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "derivation_run_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "row_count",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "derived_at_utc",
        logical_type: "timestamp",
        required: true,
    },
    LakehouseColumn {
        name: "marker_id",
        logical_type: "string",
        required: true,
    },
];

/// One derivation of one bundle of `silver.parcel_lineage`, an edition pair and one sido of the later
/// edition: which run its readers read.
///
/// Written after the run's rows, also when it made none: the readers of a bundle read the rows of its
/// latest marker, so a run that made no link leaves the bundle with none.
/// Append-only.
pub const SILVER_PARCEL_LINEAGE_RUN: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.parcel_lineage_run"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: None,
    },
    columns: SILVER_PARCEL_LINEAGE_RUN_COLUMNS,
    partition_spec: &[],
    sort_order: &["to_snapshot_id", "sido"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "one marker per bundle (an edition pair and one sido of the later edition) and derivation, written after its rows, a row_count of 0 included",
        "a bundle's readers read the rows of its latest marker whose rows the lineage holds in full (parcel_lineage_stage::current_lineage)",
    ],
    // 묶음의 도출 한 번이 표지 한 번이다. 같은 실행을 다시 고르면(방법을 껐다 켬) 새 표지가 선다.
    load: LakehouseLoadUnit::Run {
        column: "marker_id",
    },
};

pub(super) const SILVER_PARCEL_REGISTRY_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "parcel_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "status",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "valid_from",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "valid_to",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "redirect_to",
        logical_type: "string",
        required: false,
    },
    // The method of the lineage link that carried the id to this PNU (its `evidence_kind`, a
    // `parcel-lineage.contract.json` `link_methods` line or `steward`), on the row a carry opens;
    // [`LEDGER_ONLY_METHOD`] on the row of a lot no edition had drawn; none on the others. The bridge names it on the
    // period.
    LakehouseColumn {
        name: "method",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "to_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "id_rules_version",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "derivation_run_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "recorded_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// Bitemporal parcel registry: which stable `parcel_id` a PNU carried, from when to when.
/// Rows only open, close or redirect; folding them in date order gives the registry now.
///
/// Every row names the edition it registered: readers fold as of an edition.
pub const SILVER_PARCEL_REGISTRY: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.parcel_registry"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: Some("parcel_registry_stage.editions_through"),
    },
    columns: SILVER_PARCEL_REGISTRY_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu", "valid_from"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "status is current, historic or redirected",
        "redirect_to is set only for redirected",
        "a parcel_id is never issued for a second parcel",
        "every parcel of a promoted snapshot has exactly one current parcel_id",
    ],
    // 스냅숏 전이(또는 등급 상승 재실행) 한 번이 한 번의 적재다.
    load: LakehouseLoadUnit::Run {
        column: "derivation_run_id",
    },
};

pub(super) const GOLD_PLACE_ID_REGISTRY_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "unit",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "scope",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "place_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "status",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "current_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "redirect_to",
        logical_type: "string",
        required: false,
    },
    // A parcel that ended: the point its marker stood on in its last shape, none for a place that stands.
    LakehouseColumn {
        name: "last_lon",
        logical_type: "double",
        required: false,
    },
    LakehouseColumn {
        name: "last_lat",
        logical_type: "double",
        required: false,
    },
    // The place standing on that spot today, none where the served edition draws no lot. Where to look, not the same
    // land.
    LakehouseColumn {
        name: "now_at",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "release_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// Every id a unit ever served and its status now (the GERS registry).
pub const GOLD_PLACE_ID_REGISTRY: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.place_id_registry"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["unit", "scope", "place_id"]),
        twin: Some("gold.place_id_registry"),
    },
    columns: GOLD_PLACE_ID_REGISTRY_COLUMNS,
    partition_spec: &["unit", "scope"],
    sort_order: &["place_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "one row per (unit, scope, place_id)",
        "status is current, historic or redirected",
        "redirect_to is set only for redirected",
        "last_lon, last_lat and now_at are set only for a parcel that is historic",
    ],
    // silver.parcel_registry · silver.administrative_boundary 에서 발행마다 (unit, scope) 단위로 다시 쓴다.
    load: LakehouseLoadUnit::Derived,
};

pub(super) const GOLD_PLACE_ID_BRIDGE_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "unit",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "scope",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "place_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "valid_from",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "valid_to",
        logical_type: "string",
        required: false,
    },
    // The method that made the line (`parcel-lineage.contract.json` `link_methods`): a code
    // change's line names `code_change_official`; a period the registry gave names the one of its row, or none.
    LakehouseColumn {
        name: "method",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "release_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// `method` of the row of [`SILVER_PARCEL_REGISTRY`] that opened a lot no edition had drawn, and of its line of
/// [`GOLD_PLACE_ID_BRIDGE`]: the land and forest ledger alone held it.
pub const LEDGER_ONLY_METHOD: &str = "ledger_only";

/// `valid_from` of a line of [`GOLD_PLACE_ID_BRIDGE`] whose number no edition we hold drew: when it began
/// is not known.
pub const PLACE_ID_BRIDGE_UNKNOWN_START: &str = "";

/// Id <-> source code (PNU or legal-dong code) with the period the pair held.
pub const GOLD_PLACE_ID_BRIDGE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.place_id_bridge"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["unit", "scope", "place_id", "code", "valid_from"]),
        twin: Some("gold.place_id_bridge"),
    },
    columns: GOLD_PLACE_ID_BRIDGE_COLUMNS,
    partition_spec: &["unit", "scope"],
    sort_order: &["place_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "a code maps to one place_id at any time",
        "valid_to is empty only for the open period",
        "valid_from is empty only for a number no parcel edition we hold drew",
    ],
    // silver.parcel_registry · silver.administrative_boundary 에서 발행마다 (unit, scope) 단위로 다시 쓴다.
    load: LakehouseLoadUnit::Derived,
};

pub(super) const GOLD_PLACE_NUMBER_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "place_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "place_unit",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "release_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// Every PNU a parcel place standing today has held, and the place it now asks for: the by-PNU
/// lanes' `places` index, one row an entry.
///
/// The bridge says it too, but by (region, place) and with the periods of retired places: the index
/// is baked and patched by PNU, so it is a table of its own of the same release.
pub const GOLD_PLACE_NUMBER: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.place_number"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["pnu"]),
        twin: Some("gold.place_number"),
    },
    columns: GOLD_PLACE_NUMBER_COLUMNS,
    partition_spec: &["truncate(2, pnu)"],
    sort_order: &["pnu"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "one row per pnu",
        "place_id is a place whose registry status is current",
    ],
    // gold.place_id_registry · gold.place_id_bridge 와 같은 발행에서 만든다.
    load: LakehouseLoadUnit::Derived,
};

pub(super) const GOLD_NUMBER_WITHOUT_PLACE_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "reason",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "has_building",
        logical_type: "boolean",
        required: true,
    },
];

/// The numbers an official register names and no place has ever held, each with why.
///
/// `not_on_map` is a number the land and forest ledger holds and no edition of the parcel map has drawn,
/// `not_in_ledger` one a building register names and the ledger does not hold. No document is made of
/// either: this table is where they are kept and counted, and a number that gets a place leaves it.
pub const GOLD_NUMBER_WITHOUT_PLACE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.number_without_place"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["pnu"]),
        twin: None,
    },
    columns: GOLD_NUMBER_WITHOUT_PLACE_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["pnu unique", "reason is not_on_map or not_in_ledger"],
    load: LakehouseLoadUnit::Derived,
};

pub(super) const GOLD_PLACE_ID_CHANGELOG_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "unit",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "scope",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "place_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "change",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "from_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "to_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "redirect_to",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "previous_release_id",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "release_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// What each release changed: added, retired, renumbered, redirected ids.
pub const GOLD_PLACE_ID_CHANGELOG: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.place_id_changelog"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: None,
    },
    columns: GOLD_PLACE_ID_CHANGELOG_COLUMNS,
    partition_spec: &["unit", "scope"],
    sort_order: &["place_id"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "change is added, retired, renumbered or redirected",
    ],
    // 발행 한 번이 한 번의 적재다. 같은 발행을 두 번 쌓지 않는다.
    load: LakehouseLoadUnit::Run {
        column: "release_id",
    },
};

pub(super) const GOLD_LINEAGE_REVIEW_QUEUE_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "unit",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "subject_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "item_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "status",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "candidates_json",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "evidence_etag",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "from_snapshot_id",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "to_snapshot_id",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];

/// The parcels a person has to decide: best lineage grade `needs_review` or `pending`, no steward
/// row yet.
pub const GOLD_LINEAGE_REVIEW_QUEUE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.lineage_review_queue"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["unit", "subject_code"]),
        // Its versions table since the queue moved to Lakekeeper with the
        // lineage lane.
        twin: Some("gold.lineage_review_queue"),
    },
    columns: GOLD_LINEAGE_REVIEW_QUEUE_COLUMNS,
    partition_spec: &["unit"],
    sort_order: &["subject_code"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "one row per (unit, subject_code)",
        "status is needs_review or pending",
        "item_id is the UUIDv5 of lineage-review:<unit>:<subject_code>",
        "evidence_etag is the sha256 of status, a newline, and candidates_json",
    ],
    // silver.parcel_lineage 에서 매번 다시 쓴다. 결정은 이 표가 아니라 계보 행으로 쌓인다.
    load: LakehouseLoadUnit::Derived,
};
