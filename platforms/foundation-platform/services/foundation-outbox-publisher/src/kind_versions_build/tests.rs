use foundation_publisher_silver::place_door::NUMBERS_SOURCE;

use super::*;

mod explained;
mod opening;

#[test]
fn the_head_is_read_by_the_literal_ranges_of_the_changed_sigungu() -> anyhow::Result<()> {
    assert_eq!(
        part_ranges("pnu", &["41110".to_owned(), "41199".to_owned(), "99999".to_owned()])?,
        "(pnu >= '41110' AND pnu < '41111') OR (pnu >= '41199' AND pnu < '41200') OR (pnu >= '99999')"
    );
    assert_eq!(
        part_ranges("pnu", &["09999".to_owned()])?,
        "(pnu >= '09999' AND pnu < '10000')"
    );
    assert!(part_ranges("pnu", &[]).is_err());
    for bad in ["4111", "411100", "4111a", ""] {
        assert!(
            part_ranges("pnu", &[bad.to_owned()]).is_err(),
            "{bad:?} was taken"
        );
    }
    Ok(())
}

#[test]
fn a_run_is_asked_for_sido_by_their_two_digits_or_for_none() -> anyhow::Result<()> {
    assert_eq!(requested_partitions(None)?, None);
    assert_eq!(
        requested_partitions(Some("41, 11,41"))?,
        Some(BTreeSet::from(["11".to_owned(), "41".to_owned()]))
    );
    for bad in ["", " , ", "4", "411", "4a", "11,national"] {
        assert!(
            requested_partitions(Some(bad)).is_err(),
            "{bad:?} was taken"
        );
    }
    Ok(())
}

/// Every lane on the shared driver.
const LANES: [&KindBuild; 15] = [
    &REGISTER_MASTERS_BUILD,
    &DEMOLITIONS_BUILD,
    &ENERGY_BUILD,
    &SUB_PARCELS_BUILD,
    &BUILDING_PERMITS_BUILD,
    &PARCEL_PANEL_BUILD,
    &BUILDING_PROFILE_BUILD,
    &OWNERSHIP_BUILD,
    &FACTORIES_BUILD,
    &PUBLIC_AUCTION_BUILD,
    &REAL_TRANSACTION_BUILD,
    &UNIT_PRICE_BUILD,
    &COURT_AUCTION_BUILD,
    &BOUNDARY_SERVED_BUILD,
    &PARCEL_MARKER_BUILD,
];

#[test]
fn what_a_lane_declares_beyond_its_sql_fits_how_it_commits() -> anyhow::Result<()> {
    for kind in LANES {
        let stage = kind
            .sido_stage()?
            .context("a lane of LANES is partitioned by 시도")?;
        let per_sido_commits = !matches!(
            kind.partitioning,
            Partitioning::FolderAtOnce(_)
                | Partitioning::Sido {
                    per_sido_commits: false,
                    ..
                }
        );
        if !per_sido_commits {
            // W143: a table committed whole holds every 시도's staged files on the task's disk until
            // its one commit, and a run that dies keeps nothing (the parcel profile's partial runs
            // filled the disk, 2026-12-12..15). Only a kind that places its national inputs
            // itself stays whole: a run of one 시도 would read them all.
            assert!(
                stage.whole_table_inputs() == stage.inputs()
                    || stage.row_sets().iter().any(|set| set.prepared.is_some()),
                "{} is committed whole though its inputs are split by 시도: it commits a 시도 at a time",
                kind.table
            );
        }
        // A ranged read has no spool a partial run could compare: its input is whole-table.
        for read in stage.ranged_reads() {
            assert!(
                stage.whole_table_inputs().contains(&read.input),
                "{} reads {} by its ranges",
                kind.table,
                read.input
            );
        }
    }
    Ok(())
}

#[test]
fn a_sido_s_range_bounds_its_keys_and_the_last_one_is_open() -> anyhow::Result<()> {
    assert_eq!(sido_range("pnu", "41")?, "(pnu >= '41' AND pnu < '42')");
    assert_eq!(sido_range("pnu", "09")?, "(pnu >= '09' AND pnu < '10')");
    assert_eq!(sido_range("pnu", "99")?, "(pnu >= '99' AND pnu < '9:')");
    for bad in ["4", "411", "4'", "+1"] {
        assert!(sido_range("pnu", bad).is_err(), "{bad} was taken");
    }
    Ok(())
}

/// A head of a hundred rows.
fn hundred_rows() -> versions::Base {
    versions::Base {
        snapshot_id: 1,
        version_seq: 1,
        pins: BTreeMap::new(),
        currents: BTreeMap::new(),
        code_version: "1".to_owned(),
        served_edition: None,
        current_records: 100,
        fingerprint: (0, 0),
    }
}

/// A place that ended takes its row with it: only the rows of the places that stand can be lost.
#[test]
fn a_table_is_held_to_the_rows_of_the_places_that_stand() -> anyhow::Result<()> {
    let left = |ended: u64| {
        let diff = versions::Diff {
            removed: 5,
            ended,
            ..versions::Diff::default()
        };
        whole_table_bounds(
            "gold.parcel_sub_parcel",
            Some(&hundred_rows()),
            (95, &diff),
            0.01,
            None,
            || Ok(None),
            || Ok(0),
        )
    };
    assert_eq!(left(5)?, None);
    let refused = left(3).err().map(|why| why.to_string());
    assert!(
        refused
            .as_ref()
            .is_some_and(|why| why.contains("fewer than the 96 its 97")),
        "{refused:?}"
    );
    Ok(())
}

/// The whole table's commit, as a 시도's: a new reference date on most of its documents is no unexplained change, and a
/// change of what most of them say of the same date is refused. What the code explains is never counted.
#[test]
fn a_table_committed_whole_admits_a_new_reference_date_alone() -> anyhow::Result<()> {
    let base = hundred_rows();
    let changed = versions::Diff {
        changed: 90,
        ..versions::Diff::default()
    };
    let bounds = |explained: Option<&str>, advanced: &dyn Fn() -> anyhow::Result<u64>| {
        whole_table_bounds(
            "gold.unit_official_price",
            Some(&base),
            (100, &changed),
            0.01,
            None,
            || Ok(explained.map(str::to_owned)),
            advanced,
        )
    };
    assert_eq!(bounds(None, &|| Ok(90))?, None);
    let refused = bounds(None, &|| Ok(0)).err().map(|why| why.to_string());
    assert!(
        refused
            .as_ref()
            .is_some_and(|why| why.contains("90 of gold.unit_official_price's 100 current rows")),
        "{refused:?}"
    );
    let uncounted = || anyhow::bail!("counted");
    assert_eq!(
        bounds(Some("the code"), &uncounted)?.as_deref(),
        Some("the code")
    );
    Ok(())
}

#[test]
fn a_spool_is_removed_when_its_run_ends() -> anyhow::Result<()> {
    let work = tempfile::tempdir()?;
    let path = work.path().join("spool");
    std::fs::create_dir_all(path.join("stale"))?;
    {
        let spool = Spool::new(path.clone())?;
        assert!(!spool.path().join("stale").exists());
        std::fs::write(spool.path().join("part.parquet"), b"x")?;
    }
    assert!(!path.exists());
    Ok(())
}

/// A kind's commit reports its verdicts on the acceptance gates it judges as its table's checks, and
/// the list names the table for each (`implementation.tables`):
/// else the verdict, and so the run, is refused.
#[test]
fn the_gate_list_names_every_kind_table_for_the_gates_its_commit_judges() -> anyhow::Result<()> {
    use crate::gold_versions_commit::COVERAGE_GATE;
    use crate::gold_versions_support::{CHANGED_KEY_SHARE_GATE, ROW_LOSS_GATE};
    use foundation_publisher_core::acceptance_gates::judges;

    for kind in KIND_BUILDS {
        for gate in [ROW_LOSS_GATE, CHANGED_KEY_SHARE_GATE] {
            assert!(
                judges(gate, kind.table)?,
                "{gate} does not name {}",
                kind.table
            );
        }
        // The coverage is judged on a table keyed by the parcel's place first that serves
        // sections (`*_json`), but for one held to its input's places (`input_places_check`).
        let versions = contract(kind.table)?;
        let held_to_input = kind.result_checks()?.iter().any(|check| {
            check.name == foundation_publisher_silver::kind_versions_stage::INPUT_PLACES_CHECK
        });
        let sections = content_columns(versions)
            .iter()
            .any(|column| column.ends_with("_json"));
        let by_parcel = versions
            .current_row_latest()
            .is_some_and(|latest| latest.key.first() == Some(&PLACE_ID_COLUMN));
        assert_eq!(
            judges(COVERAGE_GATE, kind.table)?,
            sections && by_parcel && !held_to_input,
            "{COVERAGE_GATE} on {}",
            kind.table
        );
    }
    Ok(())
}

/// The unit prices' registers follow the building Gold's build: its versions table,
/// the building profile, serves its readers itself on AWS, so the pins are its
/// own build's; the Spark `gold.building_panel` left in Basin is no build a run there can read.
#[test]
fn the_unit_prices_follow_the_building_profile_s_own_build() -> anyhow::Result<()> {
    let contract: Value = serde_json::from_str(REBUILD_CONTRACT)?;
    let followed = contract["tables"][UNIT_PRICE_BUILD.replaced]["pins_from"]["gold_table"]
        .as_str()
        .context("the unit prices follow no Gold")?;
    assert_eq!(
        lakehouse_domain::versions_of(followed),
        Some(BUILDING_PROFILE_BUILD.table)
    );
    assert!(serves_itself(BUILDING_PROFILE_BUILD.table));
    assert!(serves_itself(UNIT_PRICE_BUILD.table));
    assert!(!serves_itself(followed), "{followed} is no versions table");
    Ok(())
}

/// A table whose rows are another's is compared with it only over the 시도 the two built from the
/// same parcels, by the same numbers.
#[test]
fn only_a_sido_built_from_the_same_parcels_is_compared_with_the_other_table() {
    let from = |parcels: i64, code: &str| versions::BuiltFrom {
        pins: [PLACES_SOURCE, NUMBERS_SOURCE]
            .map(|table| (table.as_str().to_owned(), parcels))
            .into(),
        code_version: code.to_owned(),
        served_edition: "edition-b".to_owned(),
        editions: BTreeMap::new(),
    };
    let states = |code: &str, sidos: &[(&str, i64, u64, Option<u128>)]| {
        let mut states = versions::PartitionStates::default();
        for (sido, parcels, rows, sum) in sidos {
            states.record(
                sido,
                &format!("{code}-{parcels}"),
                &from(*parcels, code),
                *rows,
                *sum,
            );
        }
        states
    };
    let points = states(
        "points",
        &[
            ("91", 1, 3, Some(30)),
            ("92", 1, 3, Some(30)),
            ("93", 1, 2, Some(30)),
            ("94", 1, 3, Some(30)),
            ("95", 1, 3, Some(30)),
            ("96", 1, 3, Some(30)),
            ("97", 1, 3, Some(30)),
        ],
    );
    let mut shapes = states(
        "shapes",
        &[
            ("91", 1, 3, Some(30)),
            // Another sum, another count, an older reading, and a sum not kept; 96 is not built.
            ("92", 1, 3, Some(31)),
            ("93", 1, 3, Some(30)),
            ("94", 2, 4, Some(40)),
            ("95", 1, 3, None),
        ],
    );
    // Built before a place's numbers were read: its rows may stand under others.
    let mut by_no_number = from(1, "shapes");
    by_no_number.pins.remove(NUMBERS_SOURCE.as_str());
    shapes.record("97", "shapes-before", &by_no_number, 3, Some(31));
    assert_eq!(
        same_rows::compare_rows(&points, &shapes),
        (4, vec!["92".to_owned(), "93".to_owned()])
    );
}
