use super::rehearsal::Rehearsal;
use super::replaced::is_instant;
use super::*;

#[test]
fn the_head_is_read_by_the_literal_ranges_of_the_changed_sigungu() -> anyhow::Result<()> {
    assert_eq!(
        part_ranges(&["41110".to_owned(), "41199".to_owned(), "99999".to_owned()])?,
        "(pnu >= '41110' AND pnu < '41111') OR (pnu >= '41199' AND pnu < '41200') OR (pnu >= '99999')"
    );
    assert_eq!(
        part_ranges(&["09999".to_owned()])?,
        "(pnu >= '09999' AND pnu < '10000')"
    );
    assert!(part_ranges(&[]).is_err());
    for bad in ["4111", "411100", "4111a", ""] {
        assert!(part_ranges(&[bad.to_owned()]).is_err(), "{bad:?} was taken");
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
    &PLACE_FILTER_ATTRIBUTE_BUILD,
];

/// A kind line that names `place_identity` gives its table a `place_id` column (by_pnu_kind
/// derive); a stage that did not carry it would write every row's id as null, and the takeover
/// verdict would fail on every row (the factories are the first lane that carries it).
#[test]
fn every_lane_s_stage_carries_the_place_id_its_table_has() -> anyhow::Result<()> {
    for kind in LANES {
        let stage = kind
            .sido_stage()
            .context("a lane of LANES is partitioned by 시도")?;
        let has = contract(kind.replaced)?
            .columns
            .iter()
            .any(|column| column.name == "place_id");
        assert_eq!(has, stage.carries_place_id(), "{}", kind.table);
    }
    Ok(())
}

/// Root ADR-0596's cases the driver decides: an explanation is judged only on a run with a base
/// in which exactly its inputs moved and neither the code nor the served edition did.
#[test]
fn an_explanation_is_judged_only_where_it_alone_can_explain() {
    let stores = foundation_publisher_silver::parcel_nearby_stage::STORE_SOURCE.to_string();
    let declared = || NEARBY.change_explanation();
    assert!(explaining(declared(), &BTreeSet::from([stores.clone()]), true).is_some());
    assert!(
        explaining(
            declared(),
            &BTreeSet::from([stores.clone(), PARCEL_SOURCE.to_string()]),
            true
        )
        .is_none(),
        "the parcels moved too"
    );
    assert!(
        explaining(declared(), &BTreeSet::from([stores]), false).is_none(),
        "the code or the edition moved, or there is no base"
    );
    assert!(explaining(None, &BTreeSet::new(), true).is_none());
}

/// A check of the whole build and a batch read hold only for a table committed whole (the run
/// refuses the rest at its start), and a check's bound is an acceptance gate with a threshold for the
/// replaced table (root ADR-0647).
#[test]
fn what_a_lane_declares_beyond_its_sql_fits_how_it_commits() -> anyhow::Result<()> {
    for kind in LANES {
        let Partitioning::Sido {
            stage,
            per_sido_commits,
        } = kind.partitioning
        else {
            anyhow::bail!("{} is a lane of LANES, partitioned by 시도", kind.table);
        };
        let national = stage.national_checks();
        if per_sido_commits {
            assert!(national.is_empty(), "{}", kind.table);
            assert!(stage.batch_input().is_none(), "{}", kind.table);
            assert!(stage.change_explanation().is_none(), "{}", kind.table);
        } else {
            // W143: a table committed whole holds every 시도's staged files on the task's disk until
            // its one commit, and a run that dies keeps nothing (the parcel profile's partial runs
            // filled the disk, 2026-12-12..15). Only what judges every 시도 together keeps a lane
            // whole, or a kind built as of an instant, whose every run rebuilds every 시도 anyway.
            assert!(
                !national.is_empty()
                    || stage.batch_input().is_some()
                    || stage.change_explanation().is_some()
                    || stage.as_of_dependent(),
                "{} is committed whole with nothing that judges every 시도 together: it commits a \
                 시도 at a time (root ADR-0615 §6)",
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
        for gate in national.iter().filter_map(|check| check.bound) {
            assert!(
                foundation_publisher_core::acceptance_gates::threshold_for(gate, kind.replaced)
                    .is_ok(),
                "{} names the acceptance gate {gate}, which declares no threshold for {}",
                kind.table,
                kind.replaced
            );
        }
        if let Some(batch) = stage.batch_input() {
            assert!(stage.inputs().contains(&batch.input), "{}", kind.table);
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

/// Every Lakekeeper table a build reads is one its lane may select: the generated declaration
/// (scripts/catalog/declared_definitions.py generate, CI's generate-declared step) grants a lane
/// select only on the tables its job's definition edges start from, so an input added in code
/// without its edge is refused 403 in the run. 2026-12-18: the 실거래 build read the 토지이동이력
/// and 부속지번 without edges (fixed in f61fb0541f). The lane is the AWS lane whose `BUILD` is the
/// build's command (config/aws-platform.contract.json).
#[test]
fn every_lakekeeper_input_a_build_reads_is_one_its_lane_may_select() -> anyhow::Result<()> {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config");
    let read = |name: &str| -> anyhow::Result<Value> {
        let path = config.join(name);
        let text = std::fs::read_to_string(&path).with_context(|| {
            format!(
                "{} (the declaration: scripts/catalog/declared_definitions.py generate)",
                path.display()
            )
        })?;
        Ok(serde_json::from_str(&text)?)
    };
    let declaration = read("lakekeeper-declaration.v1.json")?;
    let lanes = read("aws-platform.contract.json")?["collect"]["lanes"].clone();
    let held: Vec<&str> = declaration["tables"]
        .as_array()
        .context("the declaration's tables")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut missing = Vec::new();
    for kind in KIND_BUILDS {
        let lane = lanes
            .as_object()
            .context("the AWS lanes")?
            .iter()
            .find(|(_, lane)| lane["environment"]["BUILD"] == kind.job)
            .map(|(id, _)| id.as_str())
            .with_context(|| format!("no AWS lane runs {}", kind.job))?;
        let inputs = match kind.partitioning {
            Partitioning::Sido { stage, .. } => stage.inputs(),
            Partitioning::Whole { stage, .. } => stage.inputs(),
        };
        let selected = declaration["lanes"][lane]["select"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for input in inputs {
            if held.contains(&input) && !selected.iter().any(|table| table == input) {
                missing.push(format!("{lane} ({}) reads {input}", kind.job));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "inputs with no definition edge into the build's job (its pipeline_graph_edges and the \
         definition's dependencies): {missing:?}"
    );
    Ok(())
}

/// A rehearsal writes every built row of a 시도, in PNU order, and records the file's rows and
/// digest: what the bake's gates read from the file alone (root ADR-0618 §9).
#[test]
fn a_rehearsal_writes_every_built_row_of_a_sido_with_its_digest() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let rehearsal = Rehearsal {
        edition: "synthetic__parcel-209906".to_owned(),
        dir: dir.path().join("rehearsal"),
    };
    std::fs::create_dir_all(&rehearsal.dir)?;
    let connection = foundation_publisher_silver::duckdb::Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE built AS SELECT * FROM (VALUES \
           ('9999910100100020000', 'b', 'x'), ('9999910100100010000', 'a', 'y')) t(pnu, doc, other);",
    )?;
    let file = rehearsal.write(&connection, "99", &["pnu", "doc"])?;
    assert_eq!(file["rows"], 2);
    assert_eq!(file["path"], "sido=99.parquet");
    let written = rehearsal.dir.join("sido=99.parquet");
    let bytes = std::fs::read(&written)?;
    assert_eq!(
        file["sha256"],
        format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes))
    );
    let text = written.to_str().context("UTF-8")?.replace('\\', "/");
    let pnus: Vec<String> = connection
        .prepare(&format!("SELECT * FROM read_parquet('{text}')"))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(pnus, ["9999910100100010000", "9999910100100020000"]);
    Ok(())
}

#[test]
fn an_instant_is_a_utc_rfc3339_time_and_nothing_else() {
    for good in ["2099-01-02T03:04:05Z", "2099-01-02T03:04:05.123Z"] {
        assert!(is_instant(good), "{good}");
    }
    for bad in [
        "2099-01-02 03:04:05",
        "2099-01-02T03:04:05+09:00",
        "2099-01-02T03:04:05Z'",
        "",
    ] {
        assert!(!is_instant(bad), "{bad}");
    }
}

#[test]
fn a_sido_s_range_bounds_its_keys_and_the_last_one_is_open() -> anyhow::Result<()> {
    assert_eq!(sido_range("41")?, "(pnu >= '41' AND pnu < '42')");
    assert_eq!(sido_range("09")?, "(pnu >= '09' AND pnu < '10')");
    assert_eq!(sido_range("99")?, "(pnu >= '99')");
    for bad in ["4", "411", "4'", "+1"] {
        assert!(sido_range(bad).is_err(), "{bad} was taken");
    }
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
/// the list names the table for each (`implementation.tables`, root ADR-0647 addendum on stage 5):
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
        // but for one held to its placed input's PNUs (`input_pnus_check`, root ADR-0272 addendum).
        let versions = contract(kind.table)?;
        let held_to_input = kind.result_checks().iter().any(|check| {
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
    for kind in LANES {
        if let Partitioning::Sido { stage, .. } = kind.partitioning {
            for check in stage.national_checks() {
                if let Some(gate) = check.bound {
                    assert!(
                        judges(gate, kind.table)?,
                        "{gate} does not name {}",
                        kind.table
                    );
                }
            }
        }
    }
    Ok(())
}

/// The unit prices' registers follow the building Gold's build (root ADR-0190): its versions table,
/// the building profile, serves its readers itself on AWS (root ADR-0646 PR 4a), so the pins are its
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
