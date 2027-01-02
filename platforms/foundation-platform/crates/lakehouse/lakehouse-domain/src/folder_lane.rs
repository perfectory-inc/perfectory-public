//! The lanes the dataset folders make, and the shapes of a table that takes V-World's files and of one built from other
//! tables.
//!
//! What a folder says is written out as Rust in [`crate::dataset_folders`].

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowKey, LakehouseRowVersions, LakehouseServingRole,
    LakehouseTableContract, LakehouseWriteDistribution,
};

/// A lane that reads a source's file into the table of its folder.
#[derive(Debug)]
pub struct FolderLane {
    /// The name it goes by in `LANE` and its evidence.
    pub id: &'static str,
    /// The `LANE` whose one run loads it with other tables, none where its own does.
    pub run_by: Option<&'static str>,
    /// The table.
    pub table: &'static LakehouseTableContract,
    /// The publisher command that exports a release.
    pub export: &'static str,
    /// The prefix of the settings the export reads its input and output from.
    pub env_prefix: &'static str,
    /// The file within the ZIP, `{region}` and `{vintage}` where each has its own.
    pub member: &'static str,
    /// The header of a file that has one; none of the building HUB's.
    pub header: &'static [&'static str],
    /// The column read from each place of the header, none where no column reads it.
    pub columns: &'static [Option<&'static str>],
    /// What parts the cells of a line.
    pub delimiter: &'static str,
    /// How its source's daily changes differ from its full files, of one that lays them on.
    pub changes: Option<FolderChanges>,
    /// Its source contract, as the exports and the Silver refresh read one.
    pub source_document: &'static str,
}

/// How the daily change files of a source differ from its full ones.
#[derive(Debug)]
pub struct FolderChanges {
    /// What the name of such a file starts with.
    pub member_prefix: &'static str,
    /// The one column the change files name otherwise: the full files' name, theirs.
    pub renamed: Option<(&'static str, &'static str)>,
    /// A row the full files leave out, over the table's columns: a line that gives one ends its key.
    pub ended_when: &'static str,
    /// What an ending line names its row by, for a provider that leaves the key out of it.
    pub named_by: &'static [&'static str],
}

/// A lane of the Silver refresh whose export is a command with rules of its own.
#[derive(Debug)]
pub struct FolderRefresh {
    /// The table.
    pub table: &'static str,
    /// Its source contract, as the Silver refresh reads one.
    pub source_document: &'static str,
}

/// The build of a folder that makes its table from other tables.
#[derive(Debug)]
pub struct FolderBuild {
    /// The table.
    pub table: &'static str,
    /// The publisher command that builds it.
    pub job: &'static str,
    /// The folder under `datasets/`.
    pub folder: &'static str,
    /// The publisher's stage that makes the table, none where the folder's SQL does.
    pub stage: Option<&'static str>,
}

/// The folder's lane that `export` runs, if any.
#[must_use]
pub fn folder_lane_by_export(export: &str) -> Option<&'static FolderLane> {
    crate::FOLDER_LANES
        .iter()
        .find(|lane| lane.export == export)
}

/// The folder's lane `id`, if any. A stage's text is its lanes' rows, and the one that asks calls it by this name.
#[must_use]
pub fn hub_family_lane_by_id(id: &str) -> Option<&'static FolderLane> {
    crate::FOLDER_LANES.iter().find(|lane| lane.id == id)
}

/// The columns the load adds to V-World's. `row_state` is `removed` on a removal marker and null on every row the source
/// holds. The last is of a file that can hold two equal rows of two things: how many there were, null for one.
const STAMPS: [(&str, &str, bool); 5] = [
    ("source_record_id", "string", true),
    ("source_snapshot_id", "string", true),
    ("ingested_at_utc", "timestamp", true),
    ("row_state", "string", false),
    ("source_row_count", "int", false),
];

/// The columns of a table of V-World's files: the ones named, each with its type and whether every row has it, and the
/// stamps.
///
/// # Panics
///
/// When `ALL` is not the columns named and the stamps. In a constant that is a compile error.
#[must_use]
pub const fn vworld_release_columns<const NAMED: usize, const ALL: usize>(
    named: [(&'static str, &'static str, bool); NAMED],
) -> [LakehouseColumn; ALL] {
    assert!(ALL == NAMED + STAMPS.len() || ALL + 1 == NAMED + STAMPS.len());
    let mut columns = [column(STAMPS[0]); ALL];
    let mut index = 0;
    while index < NAMED {
        columns[index] = column(named[index]);
        index += 1;
    }
    while index < ALL {
        columns[index] = column(STAMPS[index - NAMED]);
        index += 1;
    }
    columns
}

pub const fn column(
    (name, logical_type, required): (&'static str, &'static str, bool),
) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

/// What one current row is of a Gold built from other tables. The table that keeps its versions is made from it, its
/// partition too ([`crate::gold_versions_table`]): the 시도 of one keyed by the parcel, and none of one a build commits whole.
#[must_use]
pub const fn built_table(
    table_name: crate::TableName,
    key: &'static [&'static str],
    sort_order: &'static [&'static str],
    write_distribution: LakehouseWriteDistribution,
    rules: &'static [&'static str],
    columns: &'static [LakehouseColumn],
) -> LakehouseTableContract {
    LakehouseTableContract {
        table_name,
        layer: LakehouseLayer::Gold,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Projection,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::Replaced {
            key: LakehouseRowKey::Columns(key),
        },
        columns,
        partition_spec: &[],
        sort_order,
        write_distribution,
        quality_gates: rules,
        load: LakehouseLoadUnit::Derived,
    }
}

/// A Silver table whose folder says each part of it: a command of the publisher loads a source's files into it, or computes
/// it from other tables.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "each is a field of the contract, as its folder says it"
)]
pub const fn loaded_table(
    table_name: crate::TableName,
    current_row_predicate: Option<&'static str>,
    row_versions: LakehouseRowVersions,
    partition_spec: &'static [&'static str],
    sort_order: &'static [&'static str],
    write_distribution: LakehouseWriteDistribution,
    rules: &'static [&'static str],
    load: LakehouseLoadUnit,
    columns: &'static [LakehouseColumn],
) -> LakehouseTableContract {
    LakehouseTableContract {
        table_name,
        layer: LakehouseLayer::Silver,
        physical_format: format_of(columns),
        serving_role: LakehouseServingRole::Canonical,
        current_row_predicate,
        row_versions,
        columns,
        partition_spec,
        sort_order,
        write_distribution,
        quality_gates: rules,
        load,
    }
}

/// A table with a shape is `GeoParquet`.
const fn format_of(columns: &[LakehouseColumn]) -> LakehousePhysicalFormat {
    let mut index = 0;
    while index < columns.len() {
        if matches!(columns[index].logical_type.as_bytes(), b"binary") {
            return LakehousePhysicalFormat::GeoParquet;
        }
        index += 1;
    }
    LakehousePhysicalFormat::Parquet
}

/// The Silver table of a V-World dataset, a file a 시도 of each edition or one of the nation. A release appends only the rows of its changed
/// keys and a removal marker per vanished key; a key's version is every row of its newest release.
#[must_use]
pub const fn vworld_release_table(
    table_name: crate::TableName,
    key: &'static [&'static str],
    sort_order: &'static [&'static str],
    newest_first: &'static [&'static str],
    rules: &'static [&'static str],
    object_suffix_separator: Option<&'static str>,
    columns: &'static [LakehouseColumn],
) -> LakehouseTableContract {
    LakehouseTableContract {
        table_name,
        layer: LakehouseLayer::Silver,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Canonical,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
            key,
            // Then the commit instant: a vintage loaded again outranks its earlier load.
            newest_first,
            removal_column: Some("row_state"),
            not_content: &[],
            keep_ties: true,
        }),
        columns,
        partition_spec: &[],
        sort_order,
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: rules,
        load: LakehouseLoadUnit::Object {
            column: "source_record_id",
            object_prefix: None,
            object_suffix_separator,
        },
    }
}
