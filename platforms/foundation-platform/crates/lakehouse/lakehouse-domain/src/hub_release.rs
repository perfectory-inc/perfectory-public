//! The Silver table of a HUB `|` bulk file, as its dataset folder makes one.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};

/// The columns the export writes itself after those its file names and the numbers of the lots, in table order.
const LINEAGE: [(&str, &str, bool); 6] = [
    ("vintage", "string", true),
    ("source_record_id", "string", true),
    ("source_part_id", "string", true),
    ("source_line_number", "long", true),
    ("source_snapshot_id", "string", true),
    ("ingested_at_utc", "timestamp", true),
];
const REMOVAL: &str = "row_state";

/// Whether a HUB file's contract says what each of its columns is: the ones it names and the ones it
/// leaves `unused` are every index of the row, each once.
#[must_use]
pub fn every_column_is_said(
    column_count: usize,
    named: impl IntoIterator<Item = usize>,
    unused: &[(usize, String)],
) -> bool {
    let mut said = named
        .into_iter()
        .chain(unused.iter().map(|(index, _)| *index))
        .collect::<Vec<_>>();
    said.sort_unstable();
    said.into_iter().eq(0..column_count) && unused.iter().all(|(_, what)| !what.trim().is_empty())
}

/// The columns of a HUB Silver table: the ones its file names, the numbers composed of the lots a line names, the lineage
/// and the removal marker (`removed` on a marker, null on every row the source holds).
///
/// # Panics
///
/// When `ALL` is not the columns named, those of the lots and the seven every table has. In a constant that is a compile
/// error.
#[must_use]
pub const fn hub_release_columns<const NAMED: usize, const LOTS: usize, const ALL: usize>(
    named: [&'static str; NAMED],
    lots: [&'static str; LOTS],
) -> [LakehouseColumn; ALL] {
    assert!(ALL == NAMED + LOTS + LINEAGE.len() + 1);
    let mut columns = [column(REMOVAL, "string", false); ALL];
    let mut index = 0;
    while index < NAMED + LOTS {
        let name = if index < NAMED {
            named[index]
        } else {
            lots[index - NAMED]
        };
        columns[index] = column(name, "string", false);
        index += 1;
    }
    while index < NAMED + LOTS + LINEAGE.len() {
        let (name, kind, required) = LINEAGE[index - NAMED - LOTS];
        columns[index] = column(name, kind, required);
        index += 1;
    }
    columns
}

/// The Silver table of a HUB `|` bulk file. A monthly release appends only its changed keys and a removal marker per
/// vanished key; a key's version is its newest vintage's rows.
pub const fn hub_release_table(
    table_name: crate::TableName,
    key: &'static [&'static str],
    sort_order: &'static [&'static str],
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
            newest_first: &["vintage", "ingested_at_utc"],
            removal_column: Some(REMOVAL),
            not_content: &[],
            keep_ties: true,
        }),
        columns,
        partition_spec: &["vintage"],
        sort_order,
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: &["append_only", "vintage_not_null", "source_part_id_not_null"],
        load: LakehouseLoadUnit::Object {
            column: "source_part_id",
            object_prefix: None,
            object_suffix_separator: None,
        },
    }
}

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}
