use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Context;
use chrono::NaiveDate;

use super::execute;
use super::lane::{ExportKind, Lane, LaneContract};
use super::release::{self, LedgerObject, Release};
use super::*;

const TITLE: &str = "hubgokr__building_register_main";
const UNIT: &str = "hubgokr__building_register_exclusive_unit";
const BASIS: &str = "hubgokr__building_register_basis_outline";

fn month(year: i32, month: u32) -> anyhow::Result<NaiveDate> {
    NaiveDate::from_ymd_opt(year, month, 1).context("valid month")
}

/// A ledger row as the hub collector writes it: first-of-month snapshot, `OPN<day>` file.
fn object(slug: &str, day: &str, updated: Option<u32>) -> anyhow::Result<LedgerObject> {
    use chrono::Datelike as _;
    let date = NaiveDate::parse_from_str(day, "%Y%m%d")?;
    Ok(LedgerObject {
        slug: slug.to_owned(),
        object_key: format!("bronze/source={slug}/OPN{day}SYNTHETIC.zip"),
        snapshot_date: month(date.year(), date.month())?,
        provider_updated_at: updated.and_then(|d| NaiveDate::from_ymd_opt(2099, 12, d)),
        size_bytes: 1024,
        checksum_sha256: "a".repeat(64),
    })
}

fn roles(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(role, slug)| ((*role).to_owned(), (*slug).to_owned()))
        .collect()
}

fn unit_roles() -> BTreeMap<String, String> {
    roles(&[("basis", BASIS), ("title", TITLE), ("unit", UNIT)])
}

// ---- release selection --------------------------------------------------

#[test]
fn the_newest_month_holding_every_role_is_the_release() -> anyhow::Result<()> {
    let ledger = [
        object(UNIT, "20990720", None)?,
        object(TITLE, "20990720", None)?,
        object(BASIS, "20990720", None)?,
        object(UNIT, "20990620", None)?,
        object(TITLE, "20990620", None)?,
        object(BASIS, "20990620", None)?,
    ];
    let release = release::select(&unit_roles(), &ledger)?;
    assert_eq!(release.month.first_day(), month(2099, 7)?);
    assert_eq!(release.vintage(), "209907");
    assert_eq!(release.valid_from_utc(), "2099-07-01T00:00:00Z");
    assert!(release.skipped_incomplete.is_empty());
    assert_eq!(
        release.object("unit")?.file_name(),
        "OPN20990720SYNTHETIC.zip"
    );
    Ok(())
}

#[test]
fn an_empty_table_replays_every_release_and_a_held_one_takes_only_the_later_ones(
) -> anyhow::Result<()> {
    // Append-only for all data (coordinator 2026-12-04): a rebuild replays the history, oldest first.
    let title = roles(&[("title", TITLE)]);
    let ledger = [
        object(TITLE, "20990820", None)?,
        object(TITLE, "20990620", None)?,
        object(TITLE, "20990720", None)?,
    ];
    let releases = release::select_all(&title, &ledger)?;
    let vintages = releases.iter().map(Release::vintage).collect::<Vec<_>>();
    assert_eq!(vintages, ["209906", "209907", "209908"]);
    let loads = |ingested: &BTreeSet<String>| {
        releases
            .iter()
            .filter(|release| {
                decide_run(
                    Lane::named("building-register-titles"),
                    release,
                    ingested,
                    None,
                ) == Decision::ExportAndLoad
            })
            .map(Release::vintage)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        loads(&BTreeSet::new()),
        vintages,
        "an empty table replays all, in order"
    );
    let held =
        BTreeSet::from([releases[0].run_identity(Lane::named("building-register-titles").id())]);
    assert_eq!(
        loads(&held),
        ["209907", "209908"],
        "a table holding 209906 takes the later ones"
    );
    let newest =
        BTreeSet::from([releases[2].run_identity(Lane::named("building-register-titles").id())]);
    assert!(
        loads(&newest).is_empty(),
        "nothing older than the newest held is loaded"
    );
    assert_eq!(release::select(&title, &ledger)?.vintage(), "209908");
    Ok(())
}

#[test]
fn a_newer_month_missing_a_role_is_skipped_not_loaded() -> anyhow::Result<()> {
    let ledger = [
        // 2099-08 has the units but not yet the title or basis export.
        object(UNIT, "20990820", None)?,
        object(UNIT, "20990720", None)?,
        object(TITLE, "20990720", None)?,
        object(BASIS, "20990720", None)?,
    ];
    let release = release::select(&unit_roles(), &ledger)?;
    assert_eq!(release.month.first_day(), month(2099, 7)?);
    assert_eq!(release.skipped_incomplete, [month(2099, 8)?]);
    Ok(())
}

#[test]
fn no_complete_month_is_refused() -> anyhow::Result<()> {
    let ledger = [
        object(UNIT, "20990820", None)?,
        object(TITLE, "20990720", None)?,
    ];
    let error = release::select(&unit_roles(), &ledger)
        .err()
        .context("an incomplete ledger has no release")?;
    assert!(
        error.to_string().contains("no complete release"),
        "{error:#}"
    );
    Ok(())
}

#[test]
fn two_objects_of_a_role_resolve_to_the_later_provider_update() -> anyhow::Result<()> {
    let title = roles(&[("title", TITLE)]);
    let mut first = object(TITLE, "20990720", Some(3))?;
    first.object_key = format!("bronze/source={TITLE}/OPN20990720FIRST.zip");
    let mut later = object(TITLE, "20990720", Some(9))?;
    later.object_key = format!("bronze/source={TITLE}/OPN20990720LATER.zip");
    let release = release::select(&title, &[first.clone(), later.clone()])?;
    assert_eq!(release.object("title")?, &later);
    // The order the ledger returns them in does not matter.
    let release = release::select(&title, &[later.clone(), first])?;
    assert_eq!(release.object("title")?, &later);
    Ok(())
}

#[test]
fn two_objects_with_the_same_update_date_and_the_same_bytes_are_one() -> anyhow::Result<()> {
    let title = roles(&[("title", TITLE)]);
    for updated in [Some(9), None] {
        let mut first = object(TITLE, "20990720", updated)?;
        first.object_key = format!("bronze/source={TITLE}/OPN20990720FIRST.zip");
        let mut second = first.clone();
        second.object_key = format!("bronze/source={TITLE}/OPN20990720SECOND.zip");
        for listed in [
            [first.clone(), second.clone()],
            [second.clone(), first.clone()],
        ] {
            let release = release::select(&title, &listed)?;
            assert_eq!(
                release.object("title")?,
                &first,
                "the first key, in any order"
            );
        }
        // The same checksum of another size is other bytes.
        second.size_bytes += 1;
        assert!(release::select(&title, &[first, second]).is_err());
    }
    Ok(())
}

#[test]
fn two_objects_with_the_same_or_no_update_date_are_refused() -> anyhow::Result<()> {
    let title = roles(&[("title", TITLE)]);
    for updated in [Some(9), None] {
        let mut first = object(TITLE, "20990720", updated)?;
        first.object_key = format!("bronze/source={TITLE}/OPN20990720FIRST.zip");
        let mut second = object(TITLE, "20990720", updated)?;
        second.checksum_sha256 = "b".repeat(64);
        let error = release::select(&title, &[first, second])
            .err()
            .context("a tie must not be broken by key order")?;
        assert!(
            error.to_string().contains("refusing to choose"),
            "{error:#}"
        );
    }
    Ok(())
}

#[test]
fn every_object_of_an_object_lane_is_a_release_in_publication_order() -> anyhow::Result<()> {
    // 월별 에너지: each object is one usage month; a later ledger month may carry an
    // earlier usage month again, with no provider update date to tell them apart.
    const ENERGY: &str = "hubgokr__building_energy_monthly_electricity";
    let energy = roles(&[("source", ENERGY)]);
    let mut republished = object(ENERGY, "20990913", None)?;
    republished.object_key = format!("bronze/source={ENERGY}/OPN20990913A.zip");
    let newest = object(ENERGY, "20990913", None)?;
    let first = object(ENERGY, "20990807", None)?;
    let releases = release::select_each(
        &energy,
        &[newest.clone(), first.clone(), republished.clone()],
    )?;
    let keys: Vec<&str> = releases
        .iter()
        .map(|release| release.object("source").map(|o| o.object_key.as_str()))
        .collect::<anyhow::Result<_>>()?;
    assert_eq!(
        keys,
        [
            first.object_key.as_str(),
            republished.object_key.as_str(),
            newest.object_key.as_str()
        ]
    );
    assert_eq!(
        releases.iter().map(Release::vintage).collect::<Vec<_>>(),
        ["209908", "209909", "209909"]
    );
    // One source only: a release of two roles is a month's, not an object's.
    assert!(release::select_each(&unit_roles(), &[first]).is_err());
    Ok(())
}

#[test]
fn an_object_lane_compares_only_the_buckets_its_release_holds() -> anyhow::Result<()> {
    let contract = Lane::named("building-energy-monthly-electricity").contract()?;
    assert!(contract.releases_each_object && contract.compare_release_buckets_only);
    assert_eq!(contract.compare_bucket_prefix_length, 6);
    // Without the release scope every month the object lacks would read as removed.
    let unscoped = crate::hub_register_lanes::ENERGY_ELECTRICITY
        .contract
        .replace(",\n      \"bucket_scope\": \"release\"", "");
    assert_ne!(
        unscoped,
        crate::hub_register_lanes::ENERGY_ELECTRICITY.contract
    );
    assert!(LaneContract::parse(
        Lane::named("building-energy-monthly-electricity"),
        &unscoped
    )
    .is_err());
    assert!(
        !Lane::named("building-register-master")
            .contract()?
            .releases_each_object
    );
    Ok(())
}

#[test]
fn a_release_whose_files_name_different_export_days_is_refused() -> anyhow::Result<()> {
    let ledger = [
        object(UNIT, "20990720", None)?,
        object(TITLE, "20990721", None)?,
        object(BASIS, "20990720", None)?,
    ];
    let error = release::select(&unit_roles(), &ledger)
        .err()
        .context("mixed export days must be refused")?;
    assert!(
        error
            .to_string()
            .contains("one provider month exported on one day"),
        "{error:#}"
    );
    Ok(())
}

#[test]
fn a_file_outside_its_ledger_month_or_source_is_refused() -> anyhow::Result<()> {
    let title = roles(&[("title", TITLE)]);
    let mut shifted = object(TITLE, "20990720", None)?;
    shifted.snapshot_date = month(2099, 6)?;
    assert!(release::select(&title, &[shifted]).is_err());
    let mut foreign = object(TITLE, "20990720", None)?;
    foreign.object_key = format!("bronze/source={UNIT}/OPN20990720SYNTHETIC.zip");
    assert!(release::select(&title, &[foreign]).is_err());
    let mut unhashed = object(TITLE, "20990720", None)?;
    unhashed.checksum_sha256 = "not-a-digest".to_owned();
    assert!(release::select(&title, &[unhashed]).is_err());
    Ok(())
}

#[test]
fn the_run_identity_names_the_lane_month_and_exact_bytes() -> anyhow::Result<()> {
    let title = roles(&[("title", TITLE)]);
    let release = release::select(&title, &[object(TITLE, "20990720", None)?])?;
    let identity = release.run_identity(Lane::named("building-register-titles").id());
    assert!(identity.starts_with("silver-refresh-building-register-titles-209907-"));
    assert!(
        !identity.contains([',', '@']),
        "the ingest registry cannot hold {identity}"
    );
    assert_eq!(
        identity,
        release.run_identity(Lane::named("building-register-titles").id()),
        "a re-run is the same load"
    );
    assert_eq!(
        release::run_identity_month(Lane::named("building-register-titles").id(), &identity)
            .as_deref(),
        Some("209907")
    );
    let mut recollected = object(TITLE, "20990720", None)?;
    recollected.checksum_sha256 = "b".repeat(64);
    let other = release::select(&title, &[recollected])?;
    assert_ne!(
        other.run_identity(Lane::named("building-register-titles").id()),
        identity,
        "other bytes are another release"
    );
    assert_eq!(
        release::run_identity_month(Lane::named("building-register-units").id(), &identity),
        None
    );
    Ok(())
}

// ---- lanes and their contracts ------------------------------------------------------------

/// Every lane loads through `DuckDB` inside the publisher, so a lane the path
/// cannot take (a partition it does not split by, a gate a whole append is not judged by) is a
/// contract error here, not a failed run.
#[test]
fn every_lane_is_one_the_duckdb_release_path_takes() -> anyhow::Result<()> {
    for lane in Lane::all() {
        let contract = lane.contract()?;
        duckdb_release::fits(&contract.table, &contract.compare_content)
            .with_context(|| lane.id().to_owned())?;
    }
    Ok(())
}

#[test]
fn every_lane_parses_by_its_instance_name_and_its_contract_is_valid() -> anyhow::Result<()> {
    assert_eq!(super::lane::hand_lane_error(), None);
    for lane in Lane::all() {
        assert_eq!(Lane::parse(lane.id())?, lane);
        let contract = lane.contract()?;
        assert_eq!(contract.table, lane.table());
        assert!(lane
            .id()
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'-'));
    }
    for unknown in [
        "",
        "building_register_titles",
        "building-register-floors",
        "Titles",
    ] {
        assert!(Lane::parse(unknown).is_err(), "accepted {unknown:?}");
    }
    Ok(())
}

/// The AWS contract's `run-silver-refresh` lanes start `LANE=<lane>`; this enum runs `<lane>`. A lane
/// only one of them knows is a job the publisher refuses, or a lane nothing ever starts. The host's
/// `foundation-silver-refresh@<lane>` units left with the host (W136, 2026-12-15).
#[test]
fn the_lanes_are_the_silver_refresh_lanes_of_the_aws_contract() -> anyhow::Result<()> {
    let aws: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../config/aws-platform.contract.json"
    ))?;
    let on_aws = aws["collect"]["lanes"]
        .as_object()
        .context("the AWS contract lists its lanes")?
        .values()
        .filter(|lane| lane["command"] == "run-silver-refresh")
        .filter_map(|lane| lane["environment"]["LANE"].as_str());
    let scheduled: BTreeSet<&str> = on_aws.collect();
    // A hand lane is its own instance; the HUB family lanes run in one.
    let known: BTreeSet<&str> = Lane::all()
        .into_iter()
        .filter(|lane| !matches!(lane, Lane::Family(_)))
        .map(Lane::id)
        .chain([FAMILY_INSTANCE])
        .collect();
    assert_eq!(
        scheduled, known,
        "the AWS silver refresh lanes, and the hand lanes with the family, differ"
    );
    assert!(
        Lane::parse(FAMILY_INSTANCE).is_err(),
        "the family is no lane"
    );
    Ok(())
}

#[test]
fn a_family_lane_line_is_not_the_run_outcome() {
    let line = "silver-refresh-outcome lane=housing-permit-unit-outline outcome=changed reason=exported_and_loaded";
    assert_eq!(
        family_lane_line(line),
        "silver-refresh-lane lane=housing-permit-unit-outline outcome=changed reason=exported_and_loaded"
    );
    assert_eq!(
        family_lane_line(&as_plan(line)),
        "silver-refresh-lane-plan lane=housing-permit-unit-outline outcome=would_change reason=exported_and_loaded"
    );
}

#[test]
fn the_lane_contracts_say_how_each_lane_runs() -> anyhow::Result<()> {
    let units = Lane::named("building-register-units").contract()?;
    assert_eq!(units.kind, ExportKind::Unit);
    assert_eq!(units.roles, unit_roles());
    let price = Lane::named("building-register-apartment-price").contract()?;
    assert!(!price.kind.loads_as_one_run());
    // The prices compare by unit and reference date into their table, which has
    // the versions shape under the entity's name.
    assert_eq!(price.table, "silver.building_register_apartment_price");
    assert!(price
        .compare_content
        .iter()
        .any(|column| column == "price_won"));
    assert_eq!(
        price.handoff_prefix.as_deref(),
        Some("work/hubgokr__building_register_apartment_price")
    );
    Ok(())
}

fn planted(lane: Lane, edit: impl FnOnce(&mut serde_json::Value)) -> anyhow::Result<String> {
    let (_, text) = lane.contract_source();
    let mut value: serde_json::Value = serde_json::from_str(text)?;
    edit(&mut value);
    Ok(value.to_string())
}

#[test]
fn a_contract_that_would_misload_its_lane_is_refused() -> anyhow::Result<()> {
    let refused: Vec<(Lane, Box<dyn FnOnce(&mut serde_json::Value)>)> = vec![
        // another lane's table
        (
            Lane::named("building-register-titles"),
            Box::new(|v| v["silver_refresh"]["table"] = "silver.building_register_unit".into()),
        ),
        // a role the export does not read
        (
            Lane::named("building-register-titles"),
            Box::new(|v| v["silver_refresh"]["roles"] = serde_json::json!({"unit": TITLE})),
        ),
        // the write mode and input batches the lanes named until every lane compared (2026-12)
        (
            Lane::named("building-register-titles"),
            Box::new(|v| {
                v["silver_refresh"]["load"] =
                    serde_json::json!({"write_mode": "overwrite", "input_file_batch_size": 0});
            }),
        ),
        // the Spark block the lanes carried before their load left Spark
        (
            Lane::named("building-register-titles"),
            Box::new(|v| {
                v["silver_refresh"]["spark"] =
                    serde_json::json!({"master": "local[8,8]", "driver_memory": "16g"});
            }),
        ),
        // a measured Spark step no run reads any more
        (
            Lane::named("building-register-apartment-price"),
            Box::new(|v| {
                v["silver_refresh"]["run_budget"] =
                    serde_json::json!({"step_seconds_max": 2774, "measured": "2026-10-20"});
            }),
        ),
        // an export the refresh cannot run
        (
            Lane::named("building-register-titles"),
            Box::new(|v| {
                v["silver_refresh"]["export"] =
                    "export-building-register-floor-silver-handoff".into()
            }),
        ),
        // a hand-picked release back in the contract, in the block or beside it
        (
            Lane::named("building-register-titles"),
            Box::new(|v| v["silver_refresh"]["selected_vintage"] = "209907".into()),
        ),
        (
            Lane::named("building-register-titles"),
            Box::new(|v| v["selected_vintage"] = "209907".into()),
        ),
        (
            Lane::named("building-register-apartment-price"),
            Box::new(|v| v["objects"] = serde_json::json!([])),
        ),
        // a part lane without its handoff prefix
        (
            Lane::named("building-register-apartment-price"),
            Box::new(|v| v["handoff_prefix"] = serde_json::Value::Null),
        ),
    ];
    for (lane, edit) in refused {
        let text = planted(lane, edit)?;
        assert!(LaneContract::parse(lane, &text).is_err(), "accepted {text}");
    }
    // The unedited contracts parse, so each refusal above is its planted break.
    for lane in [
        Lane::named("building-register-titles"),
        Lane::named("building-register-apartment-price"),
    ] {
        LaneContract::parse(lane, &planted(lane, |_| {})?)?;
    }
    Ok(())
}

/// Every lane compares its release with the table and appends only what changed: no lane appends or
/// overwrites a release whole, and no reason excuses one. `silver.land_forest_ledger` rewrote 39.9M
/// rows a week for about 5K changes, and the prices appended a whole national file
/// of about 202M rows each month until 2026-12.
#[test]
fn every_lane_compares_and_no_lane_writes_its_release_whole() -> anyhow::Result<()> {
    for lane in Lane::all() {
        assert!(
            !lane.contract()?.compare_content.is_empty(),
            "{} compares",
            lane.id()
        );
        let without = planted(lane, |v| {
            if let Some(block) = v["silver_refresh"].as_object_mut() {
                block.remove("compare");
            }
        })?;
        assert!(
            LaneContract::parse(lane, &without).is_err(),
            "{} parsed with no compare",
            lane.id()
        );
        let excused = planted(lane, |v| {
            if let Some(block) = v["silver_refresh"].as_object_mut() {
                block.remove("compare");
                block.insert(
                    "full_reason".to_owned(),
                    serde_json::json!({"reason": "r", "measured_cost": "c"}),
                );
            }
        })?;
        assert!(
            LaneContract::parse(lane, &excused).is_err(),
            "{} parsed with a full_reason",
            lane.id()
        );
    }
    Ok(())
}

// ---- unchanged or changed --------------------------------------------

fn title_release(day: &str) -> anyhow::Result<Release> {
    release::select(&roles(&[("title", TITLE)]), &[object(TITLE, day, None)?])
}

#[test]
fn a_release_the_table_already_records_is_unchanged() -> anyhow::Result<()> {
    let release = title_release("20990720")?;
    let identity = release.run_identity(Lane::named("building-register-titles").id());
    let ingested: BTreeSet<String> =
        [identity.clone(), "remote-manual-load-20990101".to_owned()].into();
    assert_eq!(
        decide_run(
            Lane::named("building-register-titles"),
            &release,
            &ingested,
            None
        ),
        Decision::Unchanged("already_loaded")
    );
    assert_eq!(
        outcome_line(Lane::named("building-register-titles"), &release.vintage(), &Decision::Unchanged("already_loaded"), &identity, None),
        format!("silver-refresh-outcome lane=building-register-titles outcome=unchanged reason=already_loaded release=209907 identity={identity} rows=0")
    );
    Ok(())
}

#[test]
fn a_newer_release_in_the_table_is_never_replaced_by_an_older_one() -> anyhow::Result<()> {
    let newer = title_release("20990820")?;
    let older = title_release("20990720")?;
    let ingested: BTreeSet<String> =
        [newer.run_identity(Lane::named("building-register-titles").id())].into();
    assert_eq!(
        decide_run(
            Lane::named("building-register-titles"),
            &older,
            &ingested,
            None
        ),
        Decision::Unchanged("newer_release_loaded")
    );
    // Another lane's identity is not this lane's release.
    let other: BTreeSet<String> =
        [newer.run_identity(Lane::named("building-register-units").id())].into();
    assert_eq!(
        decide_run(
            Lane::named("building-register-titles"),
            &older,
            &other,
            None
        ),
        Decision::ExportAndLoad
    );
    Ok(())
}

/// A run told to rebuild under a code version owes each release no commit recorded under it
/// (`code_change::owed`), records what it loads under it, and still never loads an older release
/// over a newer one, whatever version that one was loaded under.
#[test]
fn a_rebuild_loads_the_held_release_once_more_under_its_code_version() -> anyhow::Result<()> {
    let lane = Lane::named("building-register-titles");
    let (v1, v2) = ("1".repeat(64), "2".repeat(64));
    let release = title_release("20990720")?;
    let identity = release.run_identity(lane.id());
    let plain: BTreeSet<String> = [identity.clone()].into();
    assert_eq!(
        decide_run(lane, &release, &plain, Some(&v1)),
        Decision::ExportAndLoad
    );
    let under_v1: BTreeSet<String> = [code_change::recorded_as(&identity, Some(&v1))].into();
    assert_eq!(
        decide_run(lane, &release, &under_v1, Some(&v1)),
        Decision::Unchanged("already_loaded")
    );
    assert_eq!(
        decide_run(lane, &release, &under_v1, Some(&v2)),
        Decision::ExportAndLoad
    );
    assert_eq!(
        decide_run(lane, &release, &under_v1, None),
        Decision::Unchanged("already_loaded"),
        "a load under any version is a load"
    );
    let newer = title_release("20990820")?;
    let newer_under_v1: BTreeSet<String> = [code_change::recorded_as(
        &newer.run_identity(lane.id()),
        Some(&v1),
    )]
    .into();
    assert_eq!(
        decide_run(lane, &release, &newer_under_v1, Some(&v2)),
        Decision::Unchanged("newer_release_loaded")
    );
    assert_eq!(
        held_months(lane.id(), None, &newer_under_v1, &BTreeSet::new())
            .last()
            .map(String::as_str),
        Some("209908")
    );
    Ok(())
}

#[test]
fn a_release_the_table_lacks_is_exported_and_loaded() -> anyhow::Result<()> {
    let older = title_release("20990620")?;
    let release = title_release("20990720")?;
    let ingested: BTreeSet<String> =
        [older.run_identity(Lane::named("building-register-titles").id())].into();
    let decision = decide_run(
        Lane::named("building-register-titles"),
        &release,
        &ingested,
        None,
    );
    assert_eq!(decision, Decision::ExportAndLoad);
    let line = outcome_line(
        Lane::named("building-register-titles"),
        &release.vintage(),
        &decision,
        "x",
        Some(7),
    );
    assert!(line.starts_with("silver-refresh-outcome "));
    assert!(line
        .contains(" outcome=changed reason=exported_and_loaded release=209907 identity=x rows=7"));
    // A plan's line is never read as a run's: another prefix, and no `changed`.
    let plan = as_plan(&outcome_line(
        Lane::named("building-register-titles"),
        &release.vintage(),
        &decision,
        "x",
        None,
    ));
    assert!(plan.starts_with("silver-refresh-plan ") && plan.contains(" outcome=would_change "));
    assert!(!plan.contains("silver-refresh-outcome") && !plan.contains("=changed "));
    Ok(())
}

const PRICE: &str = "hubgokr__building_register_apartment_price";
const PRICE_PREFIX: &str = "work/hubgokr__building_register_apartment_price";

fn price_release(day: &str) -> anyhow::Result<Release> {
    release::select(&roles(&[("source", PRICE)]), &[object(PRICE, day, None)?])
}

fn hub_manifest(release: &Release, parts: &[u64]) -> anyhow::Result<HubManifest> {
    let stem = release
        .object("source")?
        .file_name()
        .trim_end_matches(".zip")
        .to_owned();
    let emitted = parts.iter().sum();
    Ok(HubManifest {
        schema_version: 1,
        status: "complete".to_owned(),
        input_object_key: release.object("source")?.object_key.clone(),
        output_object_prefix: PRICE_PREFIX.to_owned(),
        vintage: release.vintage(),
        rows_per_part: 10,
        rows_read: emitted + 1,
        rows_emitted: emitted,
        rejected_rows: 1,
        rejected_row_reasons: std::collections::BTreeMap::from([(
            "wrong_column_count".to_owned(),
            1,
        )]),
        pnu_ok: emitted - 1,
        pnu_bad: 1,
        parts: parts
            .iter()
            .enumerate()
            .map(|(index, rows)| HubPart {
                object_key: format!(
                    "{PRICE_PREFIX}/{stem}/run=synthetic/part-{:04}.parquet",
                    index + 1
                ),
                rows: *rows,
                bytes: 123,
            })
            .collect(),
    })
}

#[test]
fn a_part_lane_loads_a_release_once_whatever_the_work_store_still_holds() -> anyhow::Result<()> {
    let release = price_release("20990720")?;
    let manifest = hub_manifest(&release, &[10, 10, 3])?;
    validate_manifest(&manifest, PRICE_PREFIX, &release)?;
    assert_eq!(
        manifest_key(PRICE_PREFIX, &release)?,
        format!("{PRICE_PREFIX}/OPN20990720SYNTHETIC/manifest.json")
    );
    let (v1, v2) = ("1".repeat(64), "2".repeat(64));
    let recorded = |manifest: &HubManifest, under: Option<&str>| -> BTreeSet<String> {
        manifest
            .parts
            .iter()
            .map(|part| code_change::recorded_as(&part.object_key, under))
            .collect()
    };
    let decide = |ingested: &BTreeSet<String>, exported, rebuild| {
        decide_parts(PRICE_PREFIX, &release, exported, false, ingested, rebuild)
    };
    let loaded = Decision::Unchanged("already_loaded");
    // The manifest and its parts are gone from the work store after a week; the table's record is not.
    for (exported, owed) in [(true, Decision::LoadOnly), (false, Decision::ExportAndLoad)] {
        let nothing = BTreeSet::new();
        assert_eq!(decide(&nothing, exported, None)?, owed);
        for under in [None, Some(v1.as_str())] {
            let held = recorded(&manifest, under);
            assert_eq!(decide(&held, exported, None)?, loaded);
            assert_eq!(decide(&held, exported, Some(&v2))?, owed);
        }
        let rebuilt = recorded(&manifest, Some(&v2));
        assert_eq!(decide(&rebuilt, exported, Some(&v2))?, loaded);
        // Another ZIP of the month is another release: the provider published the month again.
        let again = hub_manifest(&price_release("20990725")?, &[5])?;
        assert_eq!(decide(&recorded(&again, None), exported, None)?, owed);
    }
    // A newer month's parts in the table hold this one back, unless each object is a release of its own.
    let newer = recorded(&hub_manifest(&price_release("20990820")?, &[5])?, None);
    assert_eq!(
        decide(&newer, false, None)?,
        Decision::Unchanged("newer_release_loaded")
    );
    let each = |ingested: &BTreeSet<String>| {
        decide_parts(PRICE_PREFIX, &release, false, true, ingested, None)
    };
    assert_eq!(each(&newer)?, Decision::ExportAndLoad);
    assert_eq!(each(&recorded(&manifest, None))?, loaded);
    Ok(())
}

#[test]
fn another_code_version_writes_other_keys_and_loads_the_same_months() -> anyhow::Result<()> {
    let release = price_release("20990720")?;
    let contract = Lane::named("building-register-apartment-price").contract()?;
    let (one, two) = (contract.clone().under("1"), contract.under("2"));
    let prefix = |contract: &LaneContract| contract.handoff_prefix.clone().unwrap_or_default();
    assert_ne!(prefix(&one), prefix(&two));
    assert_ne!(
        manifest_key(&prefix(&one), &release)?,
        manifest_key(&prefix(&two), &release)?
    );
    for lane in [prefix(&one), PRICE_PREFIX.to_owned()] {
        let part = |zip: &str| format!("{lane}/{zip}/run=x/part-0001.parquet");
        let key = part("OPN20990820SYNTHETIC");
        assert_eq!(part_month(&prefix(&two), &key).as_deref(), Some("209908"));
        assert_eq!(
            decide_parts(
                &prefix(&two),
                &release,
                false,
                false,
                &[part("OPN20990720SYNTHETIC")].into(),
                None
            )?,
            Decision::Unchanged("already_loaded")
        );
    }
    Ok(())
}

#[test]
fn a_manifest_of_another_release_or_with_broken_parts_is_refused() -> anyhow::Result<()> {
    let release = price_release("20990720")?;
    let good = hub_manifest(&release, &[10, 3])?;
    let breaks: Vec<Box<dyn Fn(&mut HubManifest)>> = vec![
        Box::new(|m| m.status = "partial".to_owned()),
        Box::new(|m| m.vintage = "209906".to_owned()),
        Box::new(|m| m.output_object_prefix = "work/other".to_owned()),
        Box::new(|m| m.rows_emitted += 1),
        Box::new(|m| m.parts.swap(0, 1)),
        Box::new(|m| {
            m.parts[1].object_key = m.parts[1].object_key.replace("run=synthetic", "run=other")
        }),
        Box::new(|m| m.parts[0].rows = 11),
        Box::new(|m| m.pnu_bad += 1),
        Box::new(|m| m.parts[0].bytes = 0),
        // a part short of rows_per_part before the last: a row went missing in the middle
        Box::new(|m| {
            m.parts[0].rows = 9;
            m.parts[1].rows = 4;
        }),
    ];
    for planted in breaks {
        let mut broken = good.clone();
        planted(&mut broken);
        assert!(validate_manifest(&broken, PRICE_PREFIX, &release).is_err());
    }
    Ok(())
}

// ---- what a changed run starts -------------------------------------------------------------

fn env_map(env: Vec<(String, String)>) -> BTreeMap<String, String> {
    env.into_iter().collect()
}

#[test]
fn the_unit_export_reads_exactly_the_release_the_ledger_picked() -> anyhow::Result<()> {
    let contract = Lane::named("building-register-units").contract()?;
    let release = release::select(
        &unit_roles(),
        &[
            object(UNIT, "20990720", None)?,
            object(TITLE, "20990720", None)?,
            object(BASIS, "20990720", None)?,
        ],
    )?;
    let work = Path::new("/data/work");
    let env = env_map(execute::export_environment(
        &contract, &release, "id-1", work,
    )?);
    let key =
        |name: &str| format!("FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_SILVER_HANDOFF_{name}");
    assert_eq!(env[&key("SOURCE_SLUG")], UNIT);
    assert_eq!(env[&key("SOURCE_OBJECT")], "OPN20990720SYNTHETIC.zip");
    assert_eq!(env[&key("TITLE_SOURCE_SLUG")], TITLE);
    assert_eq!(env[&key("BASIS_SOURCE_SLUG")], BASIS);
    assert_eq!(env[&key("SOURCE_SNAPSHOT_ID")], "id-1");
    assert_eq!(env[&key("VALID_FROM_UTC")], "2099-07-01T00:00:00Z");
    assert_eq!(env[&key("OUTPUT_FORMAT")], "parquet");
    assert_eq!(env[&key("CHUNK_ROWS")], "250000");
    assert_eq!(Path::new(&env[&key("BRONZE_ROOT")]), work);
    Ok(())
}

/// The floors are one run of the floor and title ZIPs the ledger
/// picked, exported without the host's ledger read or history witness and compared like the units.
#[test]
fn the_floor_export_reads_the_floor_and_title_the_ledger_picked() -> anyhow::Result<()> {
    const FLOOR: &str = "hubgokr__building_register_floor_overview";
    let contract = Lane::named("building-register-floor").contract()?;
    assert_eq!(contract.kind, ExportKind::Floor);
    assert!(contract.kind.loads_as_one_run());
    assert_eq!(contract.table, "silver.building_register_floor");
    assert!(!contract.compare_content.is_empty());
    let release = release::select(
        &roles(&[("floor", FLOOR), ("title", TITLE)]),
        &[
            object(FLOOR, "20990720", None)?,
            object(TITLE, "20990720", None)?,
        ],
    )?;
    let work = Path::new("/data/work");
    let env = env_map(execute::export_environment(
        &contract, &release, "id-4", work,
    )?);
    let key =
        |name: &str| format!("FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_SILVER_HANDOFF_{name}");
    assert_eq!(env[&key("SOURCE_SLUG")], FLOOR);
    assert_eq!(env[&key("SOURCE_OBJECT")], "OPN20990720SYNTHETIC.zip");
    assert_eq!(env[&key("TITLE_SOURCE_SLUG")], TITLE);
    assert_eq!(env[&key("TITLE_SOURCE_OBJECT")], "OPN20990720SYNTHETIC.zip");
    assert_eq!(env[&key("SOURCE_SNAPSHOT_ID")], "id-4");
    assert_eq!(env[&key("VALID_FROM_UTC")], "2099-07-01T00:00:00Z");
    assert_eq!(env[&key("OUTPUT_FORMAT")], "parquet");
    assert_eq!(env[&key("CHUNK_ROWS")], "250000");
    assert_eq!(Path::new(&env[&key("BRONZE_ROOT")]), work);
    assert!(
        env.keys()
            .all(|name| !name.contains("VERIFY_BRONZE_LEDGER")),
        "the ledger already chose the objects"
    );
    Ok(())
}

/// The unit areas load part by part, the way the part lanes do, so
/// no step of theirs is the 7,246s one-run load of 2026-10-20.
#[test]
fn the_unit_areas_load_part_by_part() -> anyhow::Result<()> {
    let contract = Lane::named("building-register-unit-areas").contract()?;
    assert_eq!(contract.kind, ExportKind::UnitArea);
    assert!(!contract.kind.loads_as_one_run());
    assert_eq!(
        contract.handoff_prefix.as_deref(),
        Some("work/hubgokr__building_register_exclusive_common_area")
    );
    assert!(
        contract.export_chunk_rows.is_some(),
        "the unit areas name their part size"
    );

    let release = release::select(
        &roles(&[(
            "unit_area",
            "hubgokr__building_register_exclusive_common_area",
        )]),
        &[object(
            "hubgokr__building_register_exclusive_common_area",
            "20990720",
            None,
        )?],
    )?;
    let env = env_map(execute::export_environment(
        &contract,
        &release,
        "id-3",
        Path::new("/w"),
    )?);
    let key = |name: &str| {
        format!("FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_{name}")
    };
    assert_eq!(
        env[&key("OUTPUT_OBJECT_PREFIX")],
        "work/hubgokr__building_register_exclusive_common_area"
    );
    assert_eq!(env[&key("CHUNK_ROWS")], "1000000");
    // 2026-11-07 07:00: the part path named its object by the role `source`, which this lane
    // calls `unit_area`, and every run stopped at "the release has no source object".
    assert_eq!(
        manifest_key(
            contract.handoff_prefix.as_deref().context("prefix")?,
            &release
        )?,
        "work/hubgokr__building_register_exclusive_common_area/OPN20990720SYNTHETIC/manifest.json"
    );
    Ok(())
}

#[test]
fn a_unit_area_contract_that_loads_the_release_whole_is_refused() -> anyhow::Result<()> {
    // Synthetic: a part lane with no part size, or none of its parts' place; either would bring back
    // the one-run step of 2026-10 the unit could not hold.
    let refused: Vec<Box<dyn FnOnce(&mut serde_json::Value)>> = vec![
        Box::new(|v| {
            v["silver_refresh"]
                .as_object_mut()
                .map(|block| block.remove("export_chunk_rows"));
        }),
        Box::new(|v| {
            v.as_object_mut().map(|doc| doc.remove("handoff_prefix"));
        }),
    ];
    for edit in refused {
        let text = planted(Lane::named("building-register-unit-areas"), edit)?;
        assert!(
            LaneContract::parse(Lane::named("building-register-unit-areas"), &text).is_err(),
            "accepted {text}"
        );
    }
    Ok(())
}

#[test]
fn the_hub_export_gets_the_ledger_size_and_the_contract_prefix() -> anyhow::Result<()> {
    let contract = Lane::named("building-register-apartment-price").contract()?;
    let release = price_release("20990720")?;
    let env = env_map(execute::export_environment(
        &contract,
        &release,
        "id-2",
        Path::new("/w"),
    )?);
    assert_eq!(
        env["FOUNDATION_PLATFORM_APARTMENT_PRICE_INPUT_OBJECT_KEY"],
        format!("bronze/source={PRICE}/OPN20990720SYNTHETIC.zip")
    );
    assert_eq!(
        env["FOUNDATION_PLATFORM_APARTMENT_PRICE_INPUT_OBJECT_BYTES"],
        "1024"
    );
    assert_eq!(
        env["FOUNDATION_PLATFORM_APARTMENT_PRICE_OUTPUT_OBJECT_PREFIX"],
        PRICE_PREFIX
    );
    Ok(())
}

#[test]
fn every_aws_lane_may_read_the_bronze_of_every_source_it_reads() -> anyhow::Result<()> {
    // W121g, 2026-12-04: the units lane reads the titles and the basis outline beside its own source, and its
    // read grant named only its own, so its vended credential was refused the basis outline's ZIP.
    // Read when the test runs, not compiled in: the crate's build does not depend on the platform contract. A Silver
    // refresh lane's prefixes are generated from its source contract (SSOT item 35, collect-lane-prefixes.v1.json).
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config");
    let platform: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        config.join("aws-platform.contract.json"),
    )?)?;
    let prefixes: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        config.join("collect-lane-prefixes.v1.json"),
    )?)?;
    let lanes = platform["collect"]["lanes"]
        .as_object()
        .context("the platform contract lists lanes")?;
    let mut checked = 0;
    for (id, lane) in lanes {
        let Some(name) = lane["environment"]["LANE"]
            .as_str()
            .filter(|_| lane["command"] == "run-silver-refresh")
        else {
            continue;
        };
        if name == FAMILY_INSTANCE {
            continue;
        }
        let contract = Lane::parse(name)?.contract()?;
        let mut sources = contract.roles.values().cloned().collect::<BTreeSet<_>>();
        if let Some(rule) = &contract.land {
            sources.insert(rule.source.clone());
            sources.extend(rule.changes_source.clone());
        }
        let granted = prefixes["lanes"][id]["read_prefixes"]
            .as_array()
            .context("a lane names its read prefixes")?
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<BTreeSet<_>>();
        for source in sources {
            let prefix = format!("bronze/source={source}/");
            assert!(
                granted.contains(prefix.as_str()),
                "{id} reads {source} without the grant {prefix}"
            );
        }
        checked += 1;
    }
    assert!(checked > 10, "the lanes of the platform contract were read");
    Ok(())
}

/// W121g, 2026-12-08: a family run that stopped at its time limit left the rest of the family until its inputs
/// changed. Dagster now asks again for the tables the run did not finish (each member its own asset), and the run
/// takes only the members that write them; with nothing selected it takes the whole family.
#[test]
fn a_family_run_takes_only_the_members_dagster_selected() {
    let family = Lane::all()
        .into_iter()
        .filter(|lane| matches!(lane, Lane::Family(_)))
        .collect::<Vec<_>>();
    assert!(family.len() > 2);
    let (first, last) = (family[0], family[family.len() - 1]);
    let selected = format!("{}, {}", last.table(), first.table());
    let taken = selected_members(family.clone(), Some(&selected));
    assert_eq!(
        taken.iter().map(|lane| lane.table()).collect::<Vec<_>>(),
        [first.table(), last.table()],
        "in the family's own order"
    );
    assert_eq!(selected_members(family.clone(), None).len(), family.len());
    assert_eq!(
        selected_members(family.clone(), Some(" ")).len(),
        family.len()
    );
}

#[test]
fn the_newest_held_month_is_also_an_edition_the_catalog_recorded() {
    // SSOT 2, held edition: a table loaded in one run under no month-named identity still records
    // the edition it loaded, so an older release is not loaded into it.
    let none = BTreeSet::new();
    let editions = BTreeSet::from(["202510".to_owned(), "202511".to_owned(), "77".to_owned()]);
    assert_eq!(
        held_months("lane", None, &none, &editions)
            .last()
            .map(String::as_str),
        Some("202511")
    );
    assert!(held_months("lane", None, &none, &none).is_empty());
    let snapshot_ids = BTreeSet::from(["8812734412".to_owned()]);
    assert!(held_months("lane", None, &none, &snapshot_ids).is_empty());
}

/// An older month is loaded only by the run that names it, and once: no daily run, and no run under new code, spends on it.
#[test]
fn an_older_release_is_set_under_the_ones_held_only_when_a_run_names_it() {
    let months = |months: &[&str]| -> BTreeSet<String> {
        months.iter().map(|month| (*month).to_owned()).collect()
    };
    let held = months(&["209906", "209908"]);
    let decide = |vintage, named: &[&str]| super::decide_older(vintage, &held, &months(named));
    let unchanged = Some(Decision::Unchanged("newer_release_loaded"));
    assert_eq!(decide("209904", &[]), unchanged);
    assert_eq!(decide("209904", &["209905"]), unchanged);
    assert_eq!(decide("209904", &["209904"]), Some(Decision::SetUnder));
    assert_eq!(decide("209907", &["209907"]), Some(Decision::SetUnder));
    assert_eq!(decide("209906", &["209906"]), unchanged, "held already");
    assert_eq!(decide("209908", &["209908"]), None, "the newest one held");
    assert_eq!(decide("209909", &["209909"]), None, "a new one");
    assert_eq!(
        super::decide_older("209904", &months(&[]), &months(&["209904"])),
        None
    );
}
