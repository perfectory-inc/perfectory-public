//! The table of appended row versions a Gold is born as, beside the table a `MERGE` replaces rows
//! of.
//!
//! `gold.<t>_versions` carries every column of `gold.<t>` as it is, then `row_digest` when `gold.<t>`
//! has none, then `version_seq` and `row_state`. A commit appends the rows of the keys it changed, all with one `version_seq` (the
//! table's commit number, which the publisher assigns), and a key that left appends a row marked
//! `removed`. The current rows are the newest per key that are not removal markers
//! ([`LakehouseTableContract::current_row_latest`]). Nothing of the shape is written by hand: it
//! follows from the replaced table's contract.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit, LakehouseRowKey,
    LakehouseRowVersions, LakehouseTableContract,
};

/// What the versions table is named after the table it replaces before its component switches to
/// the Lakekeeper catalog; after it, the replaced contract's `twin` names it. Only
/// [`versions_table_name`] writes it: every other pairing asks [`versions_of`] or [`replaced_of`].
// names-are-declared-once: the one pre-switch form of a versions table's name.
const PRE_SWITCH_SUFFIX: &str = "_versions";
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
/// The partition column a replaced Gold has per commit, which its versions table drops.
const PER_COMMIT_PARTITION: &str = "source_snapshot_id";
/// The replaced Golds whose versions table has no partition: not keyed by PNU, partitioned per
/// commit only, and small enough that every reader reads them whole and a build commits them in one
/// pass. The industrial-complex catalog: 1,442 rows, about 0.6 MB (2026-11-22). The served
/// administrative boundaries: one row per 읍면동, about 3,600. The served
/// complex boundaries: one row per complex, about 1,300 (addendum 6). The names text search serves:
/// a few hundred thousand, built whole. The factories' industries: one row a factory, about 220,000.
const UNPARTITIONED: &[&str] = &[
    "gold.complex_catalog",
    "gold.administrative_boundary_served",
    "gold.industrial_complex_boundary_served",
    "gold.search_name",
    "gold.factory_industry",
];
/// The digest of a row's content a commit diffs by: a key is appended when it moved.
pub const GOLD_VERSIONS_DIGEST_COLUMN: &str = "row_digest";
/// The gate a digest the versions table adds holds of its current rows.
const ADDED_DIGEST_GATE: &str = "of the current rows: row_digest contains content only";

fn leak_str(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn leak_slice<T>(values: Vec<T>) -> &'static [T] {
    Box::leak(values.into_boxed_slice())
}

/// The versions table of `replaced`.
///
/// # Errors
/// Refuses a table that is not a Gold a load replaces rows of by a column key, one that already
/// has a `version_seq` or `row_state` column, and one left with no partition that is not declared
/// small enough to have none.
pub fn gold_versions_table(
    replaced: &LakehouseTableContract,
) -> Result<LakehouseTableContract, String> {
    let name = replaced.table_name;
    let LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(key),
        twin,
    } = replaced.row_versions
    else {
        return Err(format!(
            "{name} is not a table a load replaces rows of by a column key: it has no versions table"
        ));
    };
    if replaced.layer != LakehouseLayer::Gold || key.is_empty() {
        return Err(format!("{name} is not a keyed Gold table"));
    }
    // A parcel number is its place's label and changes while the place stands, so a table keyed by it would move every
    // row of a renumbered 동: the place stands in the key where the number did. The number stays the label column, and with
    // it the partition and the order of the files. Only the table that says whose place a number is, is the number's own.
    let by_pnu = key.first() == Some(&"pnu");
    let key = if by_pnu && name != crate::lakehouse::GOLD_PLACE_NUMBER.table_name {
        if let Some(missing) = [PLACE_ID_COLUMN, PLACE_UNIT_COLUMN]
            .iter()
            .find(|name| !replaced.columns.iter().any(|column| column.name == **name))
        {
            return Err(format!(
                "{name} is keyed by the parcel number and has no {missing}: its versions are its place's"
            ));
        }
        leak_slice([&[PLACE_ID_COLUMN][..], &key[1..]].concat())
    } else {
        key
    };
    if let Some(taken) = replaced.columns.iter().find(|column| {
        [GOLD_VERSION_SEQ_COLUMN, GOLD_VERSIONS_REMOVAL_COLUMN].contains(&column.name)
    }) {
        return Err(format!(
            "{name} already has a {} column: its versions table cannot add one",
            taken.name
        ));
    }
    let (columns, digest_added) = versioned_columns(replaced);
    let partition_spec = if by_pnu {
        vec![GOLD_VERSIONS_PNU_PARTITION]
    } else {
        replaced
            .partition_spec
            .iter()
            .copied()
            .filter(|column| *column != PER_COMMIT_PARTITION)
            .collect()
    };
    if partition_spec.is_empty() && !UNPARTITIONED.contains(&name.as_str()) {
        return Err(format!(
            "{name} is partitioned by commit only and its key does not start with pnu: its versions \
             table has no partition"
        ));
    }
    // The replaced table's gates hold of the current rows; of the rows as stored, two more do.
    let mut quality_gates = vec![
        "append_only",
        leak_str(format!(
            "({}, {GOLD_VERSION_SEQ_COLUMN}) unique",
            key.join(", ")
        )),
    ];
    quality_gates.extend(
        replaced
            .quality_gates
            .iter()
            .map(|gate| leak_str(format!("of the current rows: {gate}"))),
    );
    if digest_added {
        quality_gates.push(ADDED_DIGEST_GATE);
    }
    Ok(LakehouseTableContract {
        table_name: crate::TableName::new(
            twin.unwrap_or_else(|| leak_str(versions_table_name(&name, None))),
        ),
        layer: LakehouseLayer::Gold,
        physical_format: replaced.physical_format,
        serving_role: replaced.serving_role,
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
        sort_order: replaced.sort_order,
        write_distribution: replaced.write_distribution,
        quality_gates: leak_slice(quality_gates),
        load: LakehouseLoadUnit::Derived,
    })
}

/// The columns of `replaced` and those its versions table adds, and whether the digest is one of them.
fn versioned_columns(replaced: &LakehouseTableContract) -> (Vec<LakehouseColumn>, bool) {
    let mut columns = replaced.columns.to_vec();
    // A commit appends the keys whose digest moved. A replaced table whose producer writes no
    // digest (the served parcel boundaries, which a Spark job overwrites whole every edition) gets
    // one here, after its own columns: the versions table's producer computes it, and the replaced
    // table's producer and readers are untouched while it is still served.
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

/// The name of `replaced`'s table of appended row versions: `twin`, the name its contract states
/// once its component switched, else the pre-switch `<replaced>_versions`.
#[must_use]
pub fn versions_table_name(replaced: &str, twin: Option<&str>) -> String {
    twin.map_or_else(|| format!("{replaced}{PRE_SWITCH_SUFFIX}"), str::to_owned)
}

/// Every (replaced Gold, its versions table) pair the contracts declare: the Golds outside the
/// lanes and every kind line that says `versions_table` (`by_pnu_kind`).
#[must_use]
pub fn gold_versions_pairs() -> &'static [(&'static str, &'static str)] {
    static PAIRS: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    PAIRS.get_or_init(|| {
        let replaced = VERSIONED_OUTSIDE_THE_LANES
            .iter()
            .copied()
            .chain(crate::by_pnu_kind::by_pnu_kind_tables().iter());
        replaced
            .filter_map(|table| match table.row_versions {
                LakehouseRowVersions::Replaced { twin, .. } => {
                    Some((table.table_name.as_str(), twin))
                }
                _ => None,
            })
            .map(|(name, twin)| {
                (
                    name,
                    twin.unwrap_or_else(|| leak_str(versions_table_name(name, None))),
                )
            })
            .filter(|(_, versions)| {
                gold_versions_tables_outside_the_lanes()
                    .iter()
                    .chain(crate::by_pnu_kind::by_pnu_kind_tables())
                    .any(|table| table.table_name == *versions)
            })
            .collect()
    })
}

/// The versions table of the replaced Gold `replaced`, if it has one.
#[must_use]
pub fn versions_of(replaced: &str) -> Option<&'static str> {
    gold_versions_pairs()
        .iter()
        .find(|(name, _)| *name == replaced)
        .map(|(_, versions)| *versions)
}

/// The replaced Gold of the versions table `versions`, if it is one.
#[must_use]
pub fn replaced_of(versions: &str) -> Option<&'static str> {
    gold_versions_pairs()
        .iter()
        .find(|(_, name)| *name == versions)
        .map(|(replaced, _)| *replaced)
}

/// The Golds outside the by-PNU lanes that have a versions table. The served parcel boundaries are
/// read by the parcel tile bake through its handoff (with the geometry handoff). The
/// unit price Gold and the parcel panel are their lanes' Golds, which the lanes name as
/// constants, not by a kind line (`by_pnu_lanes`), as is the building panel, whose building lane
/// names it. The steward queue is read by the steward database through its handoff, which the
/// queue's producer writes. The place-id release's registry and bridge are keyed by (unit, scope,
/// id); its numbers are read by the parcel lane's index bake and, as the door of the place, by every table of the parcels. The industrial-complex catalog is read whole by the canonical load and the
/// profile and edge exports. The served administrative and
/// complex boundaries are read by their tile bakes and the map-edit fold lane. The search names are read by the search index's sync alone. The places' filter
/// attributes are read by the place list and count, the parcels' marker points by the listings' map, and the
/// factories' industries by their file's sync.
const VERSIONED_OUTSIDE_THE_LANES: &[&LakehouseTableContract] = &[
    &crate::lakehouse::GOLD_PARCEL_BOUNDARY_SERVED,
    &crate::parcel_panel::GOLD_PARCEL_PANEL,
    &crate::building_panel::GOLD_BUILDING_PANEL,
    &crate::lakehouse::GOLD_LINEAGE_REVIEW_QUEUE,
    &crate::unit_price_panel::GOLD_UNIT_PRICE_PANEL,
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

/// The versions tables of the Golds outside the by-PNU lanes; empty when one cannot be derived
/// (the test below refuses that).
#[must_use]
pub fn gold_versions_tables_outside_the_lanes() -> &'static [LakehouseTableContract] {
    static TABLES: std::sync::OnceLock<Vec<LakehouseTableContract>> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        VERSIONED_OUTSIDE_THE_LANES
            .iter()
            .map(|replaced| gold_versions_table(replaced))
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

    fn replaced(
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
                twin: None,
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
        let table = gold_versions_table(&replaced(&["pnu"], BY_PNU, &["source_snapshot_id"]))?;
        assert_eq!(table.table_name, "gold.example_versions");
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
        // Every column of the replaced table as it is (name, type, required), then the two.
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
        let placed = replaced(&["pnu", "building_id"], BY_PNU, &["source_snapshot_id"]);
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
        assert!(gold_versions_table(&replaced(&["pnu"], NO_PLACE, &[])).is_err());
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
        let table = gold_versions_table(&replaced(
            &["dataset_slug", "region_code"],
            BY_REGION,
            &["dataset_slug", "source_snapshot_id"],
        ))?;
        assert_eq!(table.partition_spec, ["dataset_slug"]);
        Ok(())
    }

    #[test]
    fn every_gold_outside_the_lanes_has_its_versions_table() {
        assert_eq!(
            gold_versions_tables_outside_the_lanes().len(),
            VERSIONED_OUTSIDE_THE_LANES.len()
        );
    }

    /// The key of each, the 시도 partition, its columns and the two of a version.
    #[test]
    fn the_lane_golds_have_their_versions_tables() -> Result<(), String> {
        for (name, key, replaced) in [
            (
                "gold.parcel_profile",
                ["place_id"].as_slice(),
                &crate::parcel_panel::GOLD_PARCEL_PANEL,
            ),
            (
                "gold.building_profile",
                ["place_id"].as_slice(),
                &crate::building_panel::GOLD_BUILDING_PANEL,
            ),
            (
                "gold.unit_official_price",
                ["place_id", "building_id"].as_slice(),
                &crate::unit_price_panel::GOLD_UNIT_PRICE_PANEL,
            ),
        ] {
            let panel = gold_versions_tables_outside_the_lanes()
                .iter()
                .find(|table| table.table_name == name)
                .ok_or_else(|| format!("{name} is not derived"))?;
            assert_eq!(
                panel.partition_spec,
                [GOLD_VERSIONS_PNU_PARTITION],
                "{name}"
            );
            assert_eq!(
                panel.current_row_latest().map(|latest| latest.key),
                Some(key),
                "{name}"
            );
            assert_eq!(panel.columns.len(), replaced.columns.len() + 2, "{name}");
        }
        Ok(())
    }

    #[test]
    fn the_served_parcel_boundaries_have_their_versions_table_with_a_digest_added(
    ) -> Result<(), String> {
        let tables = gold_versions_tables_outside_the_lanes();
        let table = tables
            .iter()
            .find(|table| table.table_name == "gold.parcel_boundary")
            .ok_or("the served parcel boundaries have no versions table")?;
        let replaced = crate::lakehouse::GOLD_PARCEL_BOUNDARY_SERVED.columns;
        assert!(
            !replaced
                .iter()
                .any(|column| column.name == GOLD_VERSIONS_DIGEST_COLUMN),
            "the Spark job writes the replaced table's columns, and it computes no digest"
        );
        let names: Vec<_> = table.columns.iter().map(|column| column.name).collect();
        let mut expected: Vec<_> = replaced.iter().map(|column| column.name).collect();
        expected.extend(["row_digest", "version_seq", "row_state"]);
        assert_eq!(names, expected);
        assert_eq!(table.partition_spec, [GOLD_VERSIONS_PNU_PARTITION]);
        assert!(table.quality_gates.contains(&ADDED_DIGEST_GATE));
        Ok(())
    }

    #[test]
    fn the_complex_catalog_has_an_unpartitioned_versions_table() -> Result<(), String> {
        let table = gold_versions_tables_outside_the_lanes()
            .iter()
            .find(|table| table.table_name == "gold.industrial_complex_profile")
            .ok_or("the industrial-complex catalog has no versions table")?;
        assert!(table.partition_spec.is_empty());
        assert_eq!(
            table.current_row_latest().map(|latest| latest.key),
            Some(["complex_id"].as_slice())
        );
        assert!(table.quality_gates.contains(&ADDED_DIGEST_GATE));
        Ok(())
    }

    #[test]
    fn a_table_with_a_digest_keeps_it_and_adds_none() -> Result<(), String> {
        let table = gold_versions_table(&replaced(&["pnu"], BY_PNU, &["source_snapshot_id"]))?;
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
    fn a_table_that_cannot_be_versioned_is_refused() {
        const TAKEN: &[LakehouseColumn] = &[
            column("pnu", "string", true),
            column("row_state", "string", false),
        ];
        const BY_REGION: &[LakehouseColumn] = &[column("region_code", "string", true)];
        let mut silver = replaced(&["pnu"], BY_PNU, &["source_snapshot_id"]);
        silver.layer = LakehouseLayer::Silver;
        let mut keyless = replaced(&["pnu"], BY_PNU, &["source_snapshot_id"]);
        keyless.row_versions = LakehouseRowVersions::Replaced {
            key: LakehouseRowKey::Keyless { reason: "fixture" },
            twin: None,
        };
        for table in [
            replaced(&["pnu"], TAKEN, &["source_snapshot_id"]),
            // Only the commit partition, and no PNU to partition by.
            replaced(&["region_code"], BY_REGION, &["source_snapshot_id"]),
            silver,
            keyless,
        ] {
            assert!(gold_versions_table(&table).is_err(), "{table:?}");
        }
        // Its own versions table has none: the rule is newest-per-key already.
        let versions = gold_versions_table(&replaced(&["pnu"], BY_PNU, &["source_snapshot_id"]));
        assert!(versions.is_ok_and(|table| gold_versions_table(&table).is_err()));
    }
}
