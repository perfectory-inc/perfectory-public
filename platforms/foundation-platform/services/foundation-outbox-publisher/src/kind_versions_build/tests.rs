use super::*;

mod explained;
pub(crate) mod opening;

/// The lane that builds `table`.
fn build_of(table: &str) -> anyhow::Result<&'static KindBuild> {
    kind_builds()
        .find(|kind| kind.table == table)
        .with_context(|| format!("no lane builds {table}"))
}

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

#[test]
fn a_partial_run_sees_every_change_of_what_its_lane_reads_by_ranges() {
    for kind in kind_builds() {
        if let Some(stage) = kind.sido_stage() {
            let unseen = unseen_ranged_inputs(stage);
            assert!(unseen.is_empty(), "{}: {unseen:?}", kind.table);
        }
    }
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

/// A run refuses to report a check `describe-checks` does not answer: the code location would refuse
/// the run.
#[test]
fn a_check_no_declaration_names_is_not_reported() -> anyhow::Result<()> {
    let declared = declared(build_of("gold.factory_industry")?)?;
    let record = json!({"table": "gold.factory_industry", "check": "not_declared", "passed": true});
    assert!(checks::report("gold.factory_industry", &declared, &record).is_err());
    let counts = json!({"table": "gold.factory_industry", "check": "rows_and_keys",
                        "passed": true, "sido": "99", "rows": 1});
    checks::report("gold.factory_industry", &declared, &counts)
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
        plan::whole_table_bounds(
            "gold.search_name",
            Some(&hundred_rows()),
            (95, &diff),
            0.01,
            None,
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

/// The whole table's commit, as a 시도's: a change of what most of its rows say is refused, but for the one the code
/// explains.
#[test]
fn a_table_committed_whole_admits_only_the_change_that_is_explained() -> anyhow::Result<()> {
    let base = hundred_rows();
    let changed = versions::Diff {
        changed: 90,
        ..versions::Diff::default()
    };
    let bounds = |explained: Option<&str>| {
        plan::whole_table_bounds(
            "gold.search_name",
            Some(&base),
            (100, &changed),
            0.01,
            explained.map(str::to_owned),
        )
    };
    let refused = bounds(None).err().map(|why| why.to_string());
    assert!(
        refused
            .as_ref()
            .is_some_and(|why| why.contains("90 of gold.search_name's 100 current rows")),
        "{refused:?}"
    );
    assert_eq!(bounds(Some("the code"))?.as_deref(), Some("the code"));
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

    for kind in kind_builds() {
        for gate in [ROW_LOSS_GATE, CHANGED_KEY_SHARE_GATE] {
            assert!(
                judges(gate, kind.table)?,
                "{gate} does not name {}",
                kind.table
            );
        }
        // The coverage is judged on a table keyed by the parcel's place first that serves
        // sections (`*_json`).
        let versions = contract(kind.table)?;
        let sections = versions
            .columns
            .iter()
            .any(|column| column.name.ends_with("_json"));
        let by_parcel = versions
            .current_row_latest()
            .is_some_and(|latest| latest.key.first() == Some(&PLACE_ID_COLUMN));
        assert_eq!(
            judges(COVERAGE_GATE, kind.table)?,
            sections && by_parcel,
            "{COVERAGE_GATE} on {}",
            kind.table
        );
    }
    Ok(())
}
