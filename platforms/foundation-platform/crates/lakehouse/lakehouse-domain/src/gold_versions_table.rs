//! The table of appended row versions a Gold is, made from its shape.
//!
//! A shape is a contract that says what one current row of the table is: its key, its columns and its
//! gates ([`LakehouseRowVersions::Replaced`]), under the table's own name. The table carries every
//! column of the shape as it is, then `row_digest` when the shape has none, then `version_seq` and
//! `row_state`. A commit appends the rows of the keys it changed, all with one `version_seq` (the
//! table's commit number, which the publisher assigns), and a key that left appends a row marked
//! `removed`. The current rows are the newest per key that are not removal markers
//! ([`LakehouseTableContract::current_row_latest`]). Nothing of it is written by hand: it follows
//! from the shape.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit, LakehouseRowKey,
    LakehouseRowVersions, LakehouseTableContract,
};

/// The table's commit number, the same on every row of one commit.
///
/// The newest build commit's `foundation.version-seq` + 1. It orders a key's versions; neither `published_at_utc` (a string the
/// producer stamps when it starts) nor the snapshot id (not in time order) does.
pub const GOLD_VERSION_SEQ_COLUMN: &str = "version_seq";
/// `removed` on the row a key that left appends (`REMOVED_MARKER`), null on every other row: the
/// name Silver's removal markers use.
pub const GOLD_VERSIONS_REMOVAL_COLUMN: &str = "row_state";
/// The partition of a table keyed by PNU first: the 시도 (17 values).
///
/// A by-PNU shard then skips
/// other 시도's appended files by manifest bounds, and compaction merges files across versions,
/// which a partition per commit (`source_snapshot_id`) would forbid.
pub const GOLD_VERSIONS_PNU_PARTITION: &str = "truncate(2, pnu)";
/// A parcel table's place, by which its versions are kept: the number beside it is the place's label.
pub const PLACE_ID_COLUMN: &str = "place_id";
/// The 법정동 a parcel table's place was born in, which nothing moves: its leading digits say in which 시도 and part a row is
/// built and packed.
pub const PLACE_UNIT_COLUMN: &str = "place_unit";
/// The partition column a shape may name per commit, which its table drops.
const PER_COMMIT_PARTITION: &str = "source_snapshot_id";
/// The Golds with no partition: not keyed by PNU, partitioned per
/// commit only, and small enough that every reader reads them whole and a build commits them in one
/// pass. The industrial-complex profiles: 1,442 rows, about 0.6 MB (2026-11-22). The
/// administrative boundaries: one row per 읍면동, about 3,600. The
/// complex boundaries: one row per complex, about 1,300. The names text search serves:
/// a few hundred thousand, built whole. The factories' industries: one row a factory, about 220,000.
const UNPARTITIONED: &[&str] = &[
    "gold.industrial_complex_profile",
    "gold.administrative_boundary",
    "gold.industrial_complex_boundary",
    "gold.search_name",
    "gold.factory_industry",
];
/// The digest of a row's content a commit diffs by: a key is appended when it moved.
pub const GOLD_VERSIONS_DIGEST_COLUMN: &str = "row_digest";
/// The gate a digest the table adds to its shape holds of its current rows.
const ADDED_DIGEST_GATE: &str = "of the current rows: row_digest contains content only";

fn leak_str(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn leak_slice<T>(values: Vec<T>) -> &'static [T] {
    Box::leak(values.into_boxed_slice())
}

/// The table of `shape`, under the same name.
///
/// # Errors
/// Refuses a shape that is not a Gold of one row a column key, one that already
/// has a `version_seq` or `row_state` column, and one left with no partition that is not declared
/// small enough to have none.
pub fn gold_versions_table(
    shape: &LakehouseTableContract,
) -> Result<LakehouseTableContract, String> {
    let name = shape.table_name;
    let LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(key),
    } = shape.row_versions
    else {
        return Err(format!(
            "{name} is not one row a column key: no table of appended row versions is made from it"
        ));
    };
    if shape.layer != LakehouseLayer::Gold || key.is_empty() {
        return Err(format!("{name} is not a keyed Gold table"));
    }
    // A parcel number is its place's label and changes while the place stands, so a table keyed by it would move every
    // row of a renumbered 동: the place stands in the key where the number did. The number stays the label column, and with
    // it the partition and the order of the files. Only the table that says whose place a number is, is the number's own.
    let by_pnu = key.first() == Some(&"pnu");
    let key = if by_pnu && name != crate::lakehouse::GOLD_PLACE_NUMBER.table_name {
        if let Some(missing) = [PLACE_ID_COLUMN, PLACE_UNIT_COLUMN]
            .iter()
            .find(|name| !shape.columns.iter().any(|column| column.name == **name))
        {
            return Err(format!(
                "{name} is keyed by the parcel number and has no {missing}: its versions are its place's"
            ));
        }
        leak_slice([&[PLACE_ID_COLUMN][..], &key[1..]].concat())
    } else {
        key
    };
    if let Some(taken) = shape.columns.iter().find(|column| {
        [GOLD_VERSION_SEQ_COLUMN, GOLD_VERSIONS_REMOVAL_COLUMN].contains(&column.name)
    }) {
        return Err(format!(
            "the shape of {name} already has a {} column: its table cannot add one",
            taken.name
        ));
    }
    let (columns, digest_added) = versioned_columns(shape);
    let partition_spec = if by_pnu {
        vec![GOLD_VERSIONS_PNU_PARTITION]
    } else {
        shape
            .partition_spec
            .iter()
            .copied()
            .filter(|column| *column != PER_COMMIT_PARTITION)
            .collect()
    };
    if partition_spec.is_empty() && !UNPARTITIONED.contains(&name.as_str()) {
        return Err(format!(
            "{name} is partitioned by commit only and its key does not start with pnu: its table has \
             no partition"
        ));
    }
    // The shape's gates hold of the current rows; of the rows as stored, two more do.
    let mut quality_gates = vec![
        "append_only",
        leak_str(format!(
            "({}, {GOLD_VERSION_SEQ_COLUMN}) unique",
            key.join(", ")
        )),
    ];
    quality_gates.extend(
        shape
            .quality_gates
            .iter()
            .map(|gate| leak_str(format!("of the current rows: {gate}"))),
    );
    if digest_added {
        quality_gates.push(ADDED_DIGEST_GATE);
    }
    Ok(LakehouseTableContract {
        table_name: name,
        layer: LakehouseLayer::Gold,
        physical_format: shape.physical_format,
        serving_role: shape.serving_role,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
            key,
            newest_first: &[GOLD_VERSION_SEQ_COLUMN],
            removal_column: Some(GOLD_VERSIONS_REMOVAL_COLUMN),
            not_content: &[],
            keep_ties: false,
        }),
        columns: leak_slice(columns),
        partition_spec: leak_slice(partition_spec),
        sort_order: shape.sort_order,
        write_distribution: shape.write_distribution,
        quality_gates: leak_slice(quality_gates),
        load: LakehouseLoadUnit::Derived,
    })
}

/// The columns of `shape` and those its table adds, and whether the digest is one of them.
fn versioned_columns(shape: &LakehouseTableContract) -> (Vec<LakehouseColumn>, bool) {
    let mut columns = shape.columns.to_vec();
    // A commit appends the keys whose digest moved. A shape that states no digest (the
    // boundaries) gets one here, after its own columns, and the table's producer computes it.
    let digest_added = !columns
        .iter()
        .any(|column| column.name == GOLD_VERSIONS_DIGEST_COLUMN);
    if digest_added {
        columns.push(LakehouseColumn {
            name: GOLD_VERSIONS_DIGEST_COLUMN,
            logical_type: "string",
            required: true,
        });
    }
    columns.extend([
        LakehouseColumn {
            name: GOLD_VERSION_SEQ_COLUMN,
            logical_type: "long",
            required: true,
        },
        LakehouseColumn {
            name: GOLD_VERSIONS_REMOVAL_COLUMN,
            logical_type: "string",
            required: false,
        },
    ]);
    (columns, digest_added)
}

/// `table`'s own name, when it is a Gold made from a shape.
// one-off: until the by-PNU bakes, whose code asks by this name and the next, are built anew.
#[must_use]
pub fn versions_of(table: &str) -> Option<&'static str> {
    gold_versions_tables_outside_the_lanes()
        .iter()
        .chain(crate::by_pnu_kind::by_pnu_kind_tables())
        .find(|gold| gold.table_name == *table)
        .map(|gold| gold.table_name.as_str())
}

/// The same answer as [`versions_of`].
// one-off: until the by-PNU bakes, whose code asks by this name, are built anew.
#[must_use]
pub fn replaced_of(table: &str) -> Option<&'static str> {
    versions_of(table)
}

/// The shapes of the Golds outside the by-PNU lanes. The parcel boundaries are
/// read by the parcel tile bake through its handoff (with the geometry handoff). The
/// unit prices and the parcel profile are their lanes' Golds, which the lanes name as
/// constants, not by a kind line (`by_pnu_lanes`), as is the building profile, whose building lane
/// names it. The steward queue is read by the steward database through its handoff, which the
/// queue's producer writes. The place-id release's registry and bridge are keyed by (unit, scope,
/// id); its numbers are read by the parcel lane's index bake and, as the door of the place, by every
/// table of the parcels. The industrial-complex profile is read whole by the canonical load and the
/// profile and edge exports. The administrative and complex boundaries are read by their tile bakes
/// and the map-edit fold lane. The search names are read by the search index's sync alone, the
/// parcels' marker points by the listings' map, and the factories' industries by their file's sync.
const VERSIONED_OUTSIDE_THE_LANES: &[&LakehouseTableContract] = &[
    &crate::lakehouse::GOLD_PARCEL_BOUNDARY_SERVED,
    &crate::parcel_panel::GOLD_PARCEL_PROFILE,
    &crate::building_panel::GOLD_BUILDING_PROFILE,
    &crate::lakehouse::GOLD_LINEAGE_REVIEW_QUEUE,
    &crate::unit_price_panel::GOLD_UNIT_OFFICIAL_PRICE,
    &crate::lakehouse::GOLD_PLACE_ID_REGISTRY,
    &crate::lakehouse::GOLD_PLACE_ID_BRIDGE,
    &crate::lakehouse::GOLD_PLACE_NUMBER,
    &crate::lakehouse::GOLD_COMPLEX_CATALOG,
    &crate::lakehouse::GOLD_ADMINISTRATIVE_BOUNDARY_SERVED,
    &crate::lakehouse::GOLD_INDUSTRIAL_COMPLEX_BOUNDARY_SERVED,
    &crate::search_name::GOLD_SEARCH_NAME,
    &crate::factory_industry::GOLD_FACTORY_INDUSTRY,
    &crate::parcel_marker::GOLD_PARCEL_MARKER,
];

/// The Golds outside the by-PNU lanes, each made from its shape; empty when one cannot be
/// (the test below refuses that).
#[must_use]
pub fn gold_versions_tables_outside_the_lanes() -> &'static [LakehouseTableContract] {
    static TABLES: std::sync::OnceLock<Vec<LakehouseTableContract>> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        VERSIONED_OUTSIDE_THE_LANES
            .iter()
            .map(|shape| gold_versions_table(shape))
            .collect::<Result<_, _>>()
            .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lakehouse::{LakehousePhysicalFormat, LakehouseServingRole};
    use crate::LakehouseWriteDistribution;

    const fn column(
        name: &'static str,
        logical_type: &'static str,
        required: bool,
    ) -> LakehouseColumn {
        LakehouseColumn {
            name,
            logical_type,
            required,
        }
    }

    fn shape(
        key: &'static [&'static str],
        columns: &'static [LakehouseColumn],
        partition_spec: &'static [&'static str],
    ) -> LakehouseTableContract {
        LakehouseTableContract {
            table_name: crate::TableName::new("gold.example"),
            layer: LakehouseLayer::Gold,
            physical_format: LakehousePhysicalFormat::Parquet,
            serving_role: LakehouseServingRole::Projection,
            current_row_predicate: None,
            row_versions: LakehouseRowVersions::Replaced {
                key: LakehouseRowKey::Columns(key),
            },
            columns,
            partition_spec,
            sort_order: key,
            write_distribution: LakehouseWriteDistribution::Range,
            quality_gates: &["one row per key"],
            load: LakehouseLoadUnit::Derived,
        }
    }

    const BY_PNU: &[LakehouseColumn] = &[
        column("pnu", "string", true),
        column("things_json", "string", true),
        column("place_id", "string", false),
        column("place_unit", "string", false),
        column("row_digest", "string", true),
        column("source_snapshot_id", "string", true),
    ];

    #[test]
    fn a_pnu_keyed_gold_is_versioned_by_commit_number_and_partitioned_by_sido() -> Result<(), String>
    {
        let table = gold_versions_table(&shape(&["pnu"], BY_PNU, &["source_snapshot_id"]))?;
        assert_eq!(table.table_name, "gold.example");
        assert_eq!(
            table.current_row_latest(),
            Some(LakehouseCurrentRowLatest {
                key: &["place_id"],
                newest_first: &["version_seq"],
                removal_column: Some("row_state"),
                not_content: &[],
                keep_ties: false,
            })
        );
        // Every column of the shape as it is (name, type, required), then the two.
        assert_eq!(&table.columns[..BY_PNU.len()], BY_PNU);
        assert_eq!(
            &table.columns[BY_PNU.len()..],
            [
                column("version_seq", "long", true),
                column("row_state", "string", false)
            ]
        );
        assert_eq!(table.partition_spec, ["truncate(2, pnu)"]);
        assert_eq!(table.sort_order, ["pnu"]);
        assert_eq!(
            table.quality_gates,
            [
                "append_only",
                "(place_id, version_seq) unique",
                "of the current rows: one row per key"
            ]
        );
        Ok(())
    }

    /// The number is a label of the row: the partition and the order of the files are still by it.
    #[test]
    fn a_parcels_gold_is_keyed_by_the_place_and_laid_out_by_its_number() -> Result<(), String> {
        const NO_PLACE: &[LakehouseColumn] = &[column("pnu", "string", true)];
        let placed = shape(&["pnu", "building_id"], BY_PNU, &["source_snapshot_id"]);
        let table = gold_versions_table(&placed)?;
        assert_eq!(
            table.current_row_latest().map(|latest| latest.key),
            Some(["place_id", "building_id"].as_slice())
        );
        assert_eq!(table.partition_spec, [GOLD_VERSIONS_PNU_PARTITION]);
        assert_eq!(table.sort_order, ["pnu", "building_id"]);
        assert!(table
            .quality_gates
            .contains(&"(place_id, building_id, version_seq) unique"));
        // One that does not carry its place is refused.
        assert!(gold_versions_table(&shape(&["pnu"], NO_PLACE, &[])).is_err());
        // The table that says whose place a number is stays the number's.
        let numbers = gold_versions_table(&crate::lakehouse::GOLD_PLACE_NUMBER)?;
        assert_eq!(
            numbers.current_row_latest().map(|latest| latest.key),
            Some(["pnu"].as_slice())
        );
        Ok(())
    }

    #[test]
    fn a_gold_keyed_otherwise_keeps_its_partition_less_the_commit() -> Result<(), String> {
        const BY_REGION: &[LakehouseColumn] = &[
            column("dataset_slug", "string", true),
            column("region_code", "string", true),
        ];
        let table = gold_versions_table(&shape(
            &["dataset_slug", "region_code"],
            BY_REGION,
            &["dataset_slug", "source_snapshot_id"],
        ))?;
        assert_eq!(table.partition_spec, ["dataset_slug"]);
        Ok(())
    }

    #[test]
    fn every_shape_outside_the_lanes_has_its_table() {
        assert_eq!(
            gold_versions_tables_outside_the_lanes().len(),
            VERSIONED_OUTSIDE_THE_LANES.len()
        );
    }

    /// The key of each, the 시도 partition, its columns and the two of a version.
    #[test]
    fn the_lane_golds_are_made_from_their_shapes() -> Result<(), String> {
        for (key, shape) in [
            (
                ["place_id"].as_slice(),
                &crate::parcel_panel::GOLD_PARCEL_PROFILE,
            ),
            (
                ["place_id"].as_slice(),
                &crate::building_panel::GOLD_BUILDING_PROFILE,
            ),
            (
                ["place_id", "building_id"].as_slice(),
                &crate::unit_price_panel::GOLD_UNIT_OFFICIAL_PRICE,
            ),
        ] {
            let name = shape.table_name;
            let table = gold_versions_tables_outside_the_lanes()
                .iter()
                .find(|table| table.table_name == name)
                .ok_or_else(|| format!("{name} is not derived"))?;
            assert_eq!(
                table.partition_spec,
                [GOLD_VERSIONS_PNU_PARTITION],
                "{name}"
            );
            assert_eq!(
                table.current_row_latest().map(|latest| latest.key),
                Some(key),
                "{name}"
            );
            assert_eq!(table.columns.len(), shape.columns.len() + 2, "{name}");
        }
        Ok(())
    }

    #[test]
    fn a_shape_that_states_no_digest_gets_one_after_its_columns() -> Result<(), String> {
        let tables = gold_versions_tables_outside_the_lanes();
        let table = tables
            .iter()
            .find(|table| table.table_name == "gold.parcel_boundary")
            .ok_or("the parcel boundaries have no table")?;
        let stated = crate::lakehouse::GOLD_PARCEL_BOUNDARY_SERVED.columns;
        assert!(!stated
            .iter()
            .any(|column| column.name == GOLD_VERSIONS_DIGEST_COLUMN));
        let names: Vec<_> = table.columns.iter().map(|column| column.name).collect();
        let mut expected: Vec<_> = stated.iter().map(|column| column.name).collect();
        expected.extend(["row_digest", "version_seq", "row_state"]);
        assert_eq!(names, expected);
        assert_eq!(table.partition_spec, [GOLD_VERSIONS_PNU_PARTITION]);
        assert!(table.quality_gates.contains(&ADDED_DIGEST_GATE));
        Ok(())
    }

    #[test]
    fn the_complex_profile_has_no_partition() -> Result<(), String> {
        let table = gold_versions_tables_outside_the_lanes()
            .iter()
            .find(|table| table.table_name == "gold.industrial_complex_profile")
            .ok_or("the industrial-complex profile has no table")?;
        assert!(table.partition_spec.is_empty());
        assert_eq!(
            table.current_row_latest().map(|latest| latest.key),
            Some(["complex_id"].as_slice())
        );
        assert!(table.quality_gates.contains(&ADDED_DIGEST_GATE));
        Ok(())
    }

    #[test]
    fn a_shape_with_a_digest_keeps_it_and_its_table_adds_none() -> Result<(), String> {
        let table = gold_versions_table(&shape(&["pnu"], BY_PNU, &["source_snapshot_id"]))?;
        let digests = table
            .columns
            .iter()
            .filter(|column| column.name == GOLD_VERSIONS_DIGEST_COLUMN)
            .count();
        assert_eq!(digests, 1);
        assert!(!table.quality_gates.contains(&ADDED_DIGEST_GATE));
        Ok(())
    }

    #[test]
    fn a_shape_no_table_can_be_made_from_is_refused() {
        const TAKEN: &[LakehouseColumn] = &[
            column("pnu", "string", true),
            column("row_state", "string", false),
        ];
        const BY_REGION: &[LakehouseColumn] = &[column("region_code", "string", true)];
        let mut silver = shape(&["pnu"], BY_PNU, &["source_snapshot_id"]);
        silver.layer = LakehouseLayer::Silver;
        let mut keyless = shape(&["pnu"], BY_PNU, &["source_snapshot_id"]);
        keyless.row_versions = LakehouseRowVersions::Replaced {
            key: LakehouseRowKey::Keyless { reason: "fixture" },
        };
        for table in [
            shape(&["pnu"], TAKEN, &["source_snapshot_id"]),
            // Only the commit partition, and no PNU to partition by.
            shape(&["region_code"], BY_REGION, &["source_snapshot_id"]),
            silver,
            keyless,
        ] {
            assert!(gold_versions_table(&table).is_err(), "{table:?}");
        }
        // A table made from a shape is none itself: its rule is newest-per-key already.
        let table = gold_versions_table(&shape(&["pnu"], BY_PNU, &["source_snapshot_id"]));
        assert!(table.is_ok_and(|table| gold_versions_table(&table).is_err()));
    }
}
