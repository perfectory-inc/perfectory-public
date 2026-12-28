use super::*;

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
const LANES: [&KindBuild; 16] = [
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
    &NEARBY_BUILD,
    &COURT_AUCTION_BUILD,
    &BOUNDARY_SERVED_BUILD,
    &PARCEL_MARKER_BUILD,
];

/// A kind line that names `place_identity` gives its table a `place_id` column (by_pnu_kind
/// derive); a stage that did not carry it would write every row's id as null, and the takeover
/// verdict would fail on every row (the factories are the first lane that carries it).
#[test]
fn every_lane_s_stage_carries_the_place_id_its_table_has() -> anyhow::Result<()> {
    for kind in LANES {
        let stage = kind
            .sido_stage()?
            .context("a lane of LANES is partitioned by 시도")?;
        let has = contract(kind.replaced)?
            .columns
            .iter()
            .any(|column| column.name == "place_id");
        assert_eq!(has, stage.carries_place_id(), "{}", kind.table);
    }
    Ok(())
}

/// The cases the driver decides: an explanation is judged only on a run with a base
/// in which exactly its inputs moved and the code did not.
#[test]
fn an_explanation_is_judged_only_where_it_alone_can_explain() {
    let stores = foundation_publisher_silver::parcel_nearby_stage::STORE_SOURCE.to_string();
    let declared = || NEARBY.change_explanation();
    assert!(explaining(declared(), &BTreeSet::from([stores.clone()]), true).is_some());
    assert!(
        explaining(
            declared(),
            &BTreeSet::from([stores.clone(), PLACES_SOURCE.to_string()]),
            true
        )
        .is_none(),
        "the parcels moved too"
    );
    assert!(
        explaining(declared(), &BTreeSet::from([stores]), false).is_none(),
        "the code moved, or there is no base"
    );
    assert!(explaining(None, &BTreeSet::new(), true).is_none());
}

/// An explanation of a change holds only for a table committed whole (the run refuses the rest at its start).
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
        if per_sido_commits {
            assert!(stage.change_explanation().is_none(), "{}", kind.table);
        } else {
            // W143: a table committed whole holds every 시도's staged files on the task's disk until
            // its one commit, and a run that dies keeps nothing (the parcel profile's partial runs
            // filled the disk, 2026-12-12..15). Only what judges every 시도 together keeps a lane
            // whole, or a kind that places its national inputs itself: a run of one 시도 would
            // read them all.
            assert!(
                stage.change_explanation().is_some()
                    || stage.whole_table_inputs() == stage.inputs()
                    || stage.row_sets().iter().any(|set| set.prepared.is_some()),
                "{} is committed whole with nothing that judges every 시도 together: it commits a \
                 시도 at a time",
                kind.table
            );
        }
        if let Some(explanation) = stage.change_explanation() {
            assert!(
                explanation
                    .moved
                    .iter()
                    .all(|input| stage.inputs().contains(input)
                        && !stage.whole_table_inputs().contains(input)),
                "{} explains a move a partial run never sees",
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

/// The whole table's commit, as a 시도's: a new reference date on most of its documents is no unexplained change, and a
/// change of what most of them say of the same date is refused. What the code explains is never counted.
#[test]
fn a_table_committed_whole_admits_a_new_reference_date_alone() -> anyhow::Result<()> {
    let base = versions::Base {
        snapshot_id: 1,
        version_seq: 1,
        pins: BTreeMap::new(),
        currents: BTreeMap::new(),
        code_version: "1".to_owned(),
        served_edition: None,
        current_records: 100,
        fingerprint: (0, 0),
    };
    let bounds = |explained: Option<&str>, advanced: &dyn Fn() -> anyhow::Result<u64>| {
        whole_table_bounds(
            "gold.unit_official_price",
            Some(&base),
            (100, 90),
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
        // The coverage is judged on a table keyed by PNU first that serves sections (`*_json`),
        // but for one held to its placed input's PNUs (`input_pnus_check`).
        let versions = contract(kind.table)?;
        let held_to_input = kind.result_checks()?.iter().any(|check| {
            check.name == foundation_publisher_silver::kind_versions_stage::INPUT_PNUS_CHECK
        });
        let sections = content_columns(versions)
            .iter()
            .any(|column| column.ends_with("_json"));
        let by_pnu = versions
            .current_row_latest()
            .is_some_and(|latest| latest.key.first() == Some(&"pnu"));
        assert_eq!(
            judges(COVERAGE_GATE, kind.table)?,
            sections && by_pnu && !held_to_input,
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
/// same parcels.
#[test]
fn only_a_sido_built_from_the_same_parcels_is_compared_with_the_other_table() {
    let from = |parcels: i64, code: &str| versions::BuiltFrom {
        pins: BTreeMap::from([(PLACES_SOURCE.as_str().to_owned(), parcels)]),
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
        ],
    );
    let shapes = states(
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
    assert_eq!(
        same_rows::compare_rows(&points, &shapes),
        (4, vec!["92".to_owned(), "93".to_owned()])
    );
}
