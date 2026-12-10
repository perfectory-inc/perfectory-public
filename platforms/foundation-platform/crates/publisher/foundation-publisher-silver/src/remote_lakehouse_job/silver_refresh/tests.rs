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

// ---- release selection (root ADR-0169 §2) --------------------------------------------------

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
    let titles = Lane::Titles.contract()?;
    let loads = |ingested: &BTreeSet<String>| {
        releases
            .iter()
            .filter(|release| decide(&titles, release, ingested) == Decision::ExportAndLoad)
            .map(Release::vintage)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        loads(&BTreeSet::new()),
        vintages,
        "an empty table replays all, in order"
    );
    let held = BTreeSet::from([releases[0].run_identity(Lane::Titles.id())]);
    assert_eq!(
        loads(&held),
        ["209907", "209908"],
        "a table holding 209906 takes the later ones"
    );
    let newest = BTreeSet::from([releases[2].run_identity(Lane::Titles.id())]);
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
fn two_objects_with_the_same_or_no_update_date_are_refused() -> anyhow::Result<()> {
    let title = roles(&[("title", TITLE)]);
    for updated in [Some(9), None] {
        let mut first = object(TITLE, "20990720", updated)?;
        first.object_key = format!("bronze/source={TITLE}/OPN20990720FIRST.zip");
        let second = object(TITLE, "20990720", updated)?;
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
    // 월별 에너지 (root ADR-0396): each object is one usage month; a later ledger month may carry an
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
    let contract = Lane::EnergyElectricity.contract()?;
    assert!(contract.releases_each_object && contract.compare_release_buckets_only);
    assert_eq!(contract.compare_bucket_prefix_length, 6);
    // Without the release scope every month the object lacks would read as removed.
    let unscoped = crate::building_energy_monthly_silver_export::ELECTRICITY_CONTRACT_JSON
        .replace(",\n      \"bucket_scope\": \"release\"", "");
    assert_ne!(
        unscoped,
        crate::building_energy_monthly_silver_export::ELECTRICITY_CONTRACT_JSON
    );
    assert!(LaneContract::parse(Lane::EnergyElectricity, &unscoped).is_err());
    assert!(!Lane::RegisterMaster.contract()?.releases_each_object);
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
    let identity = release.run_identity(Lane::Titles.id());
    assert!(identity.starts_with("silver-refresh-building-register-titles-209907-"));
    assert!(
        !identity.contains([',', '@']),
        "the ingest registry cannot hold {identity}"
    );
    assert_eq!(
        identity,
        release.run_identity(Lane::Titles.id()),
        "a re-run is the same load"
    );
    assert_eq!(
        release::run_identity_month(Lane::Titles.id(), &identity).as_deref(),
        Some("209907")
    );
    let mut recollected = object(TITLE, "20990720", None)?;
    recollected.checksum_sha256 = "b".repeat(64);
    let other = release::select(&title, &[recollected])?;
    assert_ne!(
        other.run_identity(Lane::Titles.id()),
        identity,
        "other bytes are another release"
    );
    assert_eq!(
        release::run_identity_month(Lane::Units.id(), &identity),
        None
    );
    Ok(())
}

// ---- lanes and their contracts ------------------------------------------------------------

/// Root ADR-0599: every lane loads through `DuckDB` inside the publisher, so a lane the path
/// cannot take (a partition it does not split by, a gate a whole append is not judged by) is a
/// contract error here, not a failed run.
#[test]
fn every_lane_is_one_the_duckdb_release_path_takes() -> anyhow::Result<()> {
    for lane in Lane::all() {
        let contract = lane.contract()?;
        duckdb_release::fits(&contract).with_context(|| lane.id().to_owned())?;
    }
    Ok(())
}

#[test]
fn every_lane_parses_by_its_instance_name_and_its_contract_is_valid() -> anyhow::Result<()> {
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

/// The job list starts `foundation-silver-refresh@<lane>.service`; this enum runs `<lane>`. A lane
/// only one of them knows is a job the publisher refuses, or a lane nothing ever starts.
#[test]
fn the_lanes_are_the_silver_refresh_jobs_of_the_job_list() -> anyhow::Result<()> {
    let jobs: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../../orchestration/jobs.v1.json"))?;
    let scheduled: BTreeSet<&str> = jobs["jobs"]
        .as_array()
        .context("jobs.v1.json lists jobs")?
        .iter()
        .filter_map(|job| job["systemd_service"].as_str())
        .filter_map(|service| service.strip_prefix("foundation-silver-refresh@"))
        .map(|instance| instance.strip_suffix(".service").unwrap_or(instance))
        .collect();
    // A hand lane is its own instance; the HUB family lanes run in one (root ADR-0551).
    let known: BTreeSet<&str> = Lane::all()
        .into_iter()
        .filter(|lane| !matches!(lane, Lane::Family(_)))
        .map(Lane::id)
        .chain([FAMILY_INSTANCE])
        .collect();
    assert_eq!(
        scheduled, known,
        "jobs.v1.json's silver refresh instances and the hand lanes with the family differ"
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
    let units = Lane::Units.contract()?;
    assert_eq!(units.kind, ExportKind::Unit);
    assert_eq!(units.roles, unit_roles());
    let price = Lane::ApartmentPrice.contract()?;
    assert!(matches!(price.kind, ExportKind::HubParts { .. }));
    // Root ADR-0317 §5.3: the prices compare by unit and reference date into their table, which has
    // the versions shape under the entity's name (root ADR-0626 rule 7).
    assert_eq!(price.table, "silver.building_register_apartment_price");
    assert!(price
        .compare_content
        .iter()
        .any(|column| column == "price_won"));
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
            Lane::Titles,
            Box::new(|v| v["silver_refresh"]["table"] = "silver.building_register_unit".into()),
        ),
        // a role the export does not read
        (
            Lane::Titles,
            Box::new(|v| v["silver_refresh"]["roles"] = serde_json::json!({"unit": TITLE})),
        ),
        // the write mode and input batches the lanes named until every lane compared (2026-12)
        (
            Lane::Titles,
            Box::new(|v| {
                v["silver_refresh"]["load"] =
                    serde_json::json!({"write_mode": "overwrite", "input_file_batch_size": 0});
            }),
        ),
        // the Spark block the lanes carried before their load left Spark (root ADR-0599)
        (
            Lane::Titles,
            Box::new(|v| {
                v["silver_refresh"]["spark"] =
                    serde_json::json!({"master": "local[8,8]", "driver_memory": "16g"});
            }),
        ),
        // a measured Spark step no run reads any more
        (
            Lane::ApartmentPrice,
            Box::new(|v| {
                v["silver_refresh"]["run_budget"] =
                    serde_json::json!({"step_seconds_max": 2774, "measured": "2026-10-20"});
            }),
        ),
        // an export the refresh cannot run
        (
            Lane::Titles,
            Box::new(|v| {
                v["silver_refresh"]["export"] =
                    "export-building-register-floor-silver-handoff".into()
            }),
        ),
        // a hand-picked release back in the contract, in the block or beside it
        (
            Lane::Titles,
            Box::new(|v| v["silver_refresh"]["selected_vintage"] = "209907".into()),
        ),
        (
            Lane::Titles,
            Box::new(|v| v["selected_vintage"] = "209907".into()),
        ),
        (
            Lane::ApartmentPrice,
            Box::new(|v| v["objects"] = serde_json::json!([])),
        ),
        // an R2 handoff a load would read from: the handoff stays on the task's disk (W121g)
        (
            Lane::ApartmentPrice,
            Box::new(|v| {
                v["handoff_prefix"] = "work/hubgokr__building_register_apartment_price".into()
            }),
        ),
        (
            Lane::UnitAreas,
            Box::new(|v| v["handoff_prefix"] = "work/elsewhere".into()),
        ),
    ];
    for (lane, edit) in refused {
        let text = planted(lane, edit)?;
        assert!(LaneContract::parse(lane, &text).is_err(), "accepted {text}");
    }
    // The unedited contracts parse, so each refusal above is its planted break.
    for lane in [Lane::Titles, Lane::ApartmentPrice] {
        LaneContract::parse(lane, &planted(lane, |_| {})?)?;
    }
    Ok(())
}

/// Every lane compares its release with the table and appends only what changed: no lane appends or
/// overwrites a release whole, and no reason excuses one. `silver.land_forest_ledger` rewrote 39.9M
/// rows a week for about 5K changes (root ADR-0311), and the prices appended a whole national file
/// of about 202M rows each month until 2026-12 (root ADR-0317, W121g).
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

// ---- unchanged or changed (root ADR-0169 §3–4) --------------------------------------------

fn title_release(day: &str) -> anyhow::Result<Release> {
    release::select(&roles(&[("title", TITLE)]), &[object(TITLE, day, None)?])
}

#[test]
fn a_release_the_table_already_records_is_unchanged() -> anyhow::Result<()> {
    let release = title_release("20990720")?;
    let identity = release.run_identity(Lane::Titles.id());
    let ingested: BTreeSet<String> =
        [identity.clone(), "remote-manual-load-20990101".to_owned()].into();
    assert_eq!(
        decide(&Lane::Titles.contract()?, &release, &ingested),
        Decision::Unchanged("already_loaded")
    );
    assert_eq!(
        outcome_line(Lane::Titles, &release.vintage(), &Decision::Unchanged("already_loaded"), &identity, None),
        format!("silver-refresh-outcome lane=building-register-titles outcome=unchanged reason=already_loaded release=209907 identity={identity} rows=0")
    );
    Ok(())
}

#[test]
fn a_newer_release_in_the_table_is_never_replaced_by_an_older_one() -> anyhow::Result<()> {
    let newer = title_release("20990820")?;
    let older = title_release("20990720")?;
    let ingested: BTreeSet<String> = [newer.run_identity(Lane::Titles.id())].into();
    assert_eq!(
        decide(&Lane::Titles.contract()?, &older, &ingested),
        Decision::Unchanged("newer_release_loaded")
    );
    // Another lane's identity is not this lane's release.
    let other: BTreeSet<String> = [newer.run_identity(Lane::Units.id())].into();
    assert_eq!(
        decide(&Lane::Titles.contract()?, &older, &other),
        Decision::ExportAndLoad
    );
    Ok(())
}

#[test]
fn a_release_the_table_lacks_is_exported_and_loaded() -> anyhow::Result<()> {
    let older = title_release("20990620")?;
    let release = title_release("20990720")?;
    let ingested: BTreeSet<String> = [older.run_identity(Lane::Titles.id())].into();
    let decision = decide(&Lane::Titles.contract()?, &release, &ingested);
    assert_eq!(decision, Decision::ExportAndLoad);
    let line = outcome_line(Lane::Titles, &release.vintage(), &decision, "x", Some(7));
    assert!(line.starts_with("silver-refresh-outcome "));
    assert!(line
        .contains(" outcome=changed reason=exported_and_loaded release=209907 identity=x rows=7"));
    // A plan's line is never read as a run's: another prefix, and no `changed`.
    let plan = as_plan(&outcome_line(
        Lane::Titles,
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

fn price_release(day: &str) -> anyhow::Result<Release> {
    release::select(&roles(&[("source", PRICE)]), &[object(PRICE, day, None)?])
}

/// A part key a load recorded while the HUB exports wrote their handoff to R2 (until W121g).
fn legacy_part(release: &Release, part: usize) -> anyhow::Result<String> {
    let stem = release
        .object("source")?
        .file_name()
        .trim_end_matches(".zip")
        .to_owned();
    Ok(format!(
        "work/{PRICE}/{stem}/run=synthetic/part-{part:04}.jsonl.gz"
    ))
}

#[test]
fn a_part_lane_records_its_run_and_still_finds_the_parts_its_r2_handoff_recorded(
) -> anyhow::Result<()> {
    let price = Lane::ApartmentPrice.contract()?;
    let release = price_release("20990720")?;
    let identity: BTreeSet<String> = [release.run_identity(price.lane.id())].into();
    assert_eq!(
        decide(&price, &release, &identity),
        Decision::Unchanged("already_loaded")
    );
    // A table loaded from the R2 parts holds this release and every older one...
    let parts: BTreeSet<String> = [legacy_part(&release, 1)?, legacy_part(&release, 2)?].into();
    assert_eq!(
        release::legacy_part_month(&legacy_part(&release, 1)?).as_deref(),
        Some("209907")
    );
    assert_eq!(
        decide(&price, &release, &parts),
        Decision::Unchanged("already_loaded")
    );
    assert_eq!(
        decide(&price, &price_release("20990620")?, &parts),
        Decision::Unchanged("newer_release_loaded")
    );
    // ...and loads a newer one, recorded by its run from then on.
    assert_eq!(
        decide(&price, &price_release("20990820")?, &parts),
        Decision::ExportAndLoad
    );
    assert_eq!(
        decide(&price, &release, &BTreeSet::new()),
        Decision::ExportAndLoad
    );
    // Neither a run identity nor a key of another layout reads as a part.
    for other in [
        release.run_identity(price.lane.id()),
        "bronze/source=x/OPN20990720SYNTHETIC.zip".to_owned(),
        "work/x/OPN20990720SYNTHETIC/manifest.json".to_owned(),
    ] {
        assert_eq!(release::legacy_part_stem(&other), None, "{other}");
    }
    Ok(())
}

fn hub_export(
    release: &Release,
    identity: &str,
    parts: &[u64],
) -> anyhow::Result<execute::HubExport> {
    let emitted = parts.iter().sum();
    Ok(execute::HubExport {
        schema_version: 1,
        status: "complete".to_owned(),
        input_object_key: release.object("source")?.object_key.clone(),
        source_snapshot_id: identity.to_owned(),
        vintage: release.vintage(),
        rows_per_part: 10,
        rows_read: emitted + 1,
        rows_emitted: emitted,
        rejected_rows: 1,
        pnu_ok: emitted - 1,
        pnu_bad: 1,
        parts: parts
            .iter()
            .enumerate()
            .map(|(index, rows)| execute::HubExportPart {
                file: format!("part-{:04}.jsonl.gz", index + 1),
                rows: *rows,
                bytes: 123,
            })
            .collect(),
    })
}

#[test]
fn a_hub_export_of_another_release_or_with_broken_parts_is_refused() -> anyhow::Result<()> {
    let release = price_release("20990720")?;
    let identity = release.run_identity(Lane::ApartmentPrice.id());
    let good = hub_export(&release, &identity, &[10, 3])?;
    execute::validate_hub_export(&good, &release, &identity)?;
    let breaks: Vec<Box<dyn Fn(&mut execute::HubExport)>> = vec![
        Box::new(|m| m.status = "partial".to_owned()),
        Box::new(|m| m.vintage = "209906".to_owned()),
        Box::new(|m| m.source_snapshot_id = "another-run".to_owned()),
        Box::new(|m| m.input_object_key = "bronze/source=x/other.zip".to_owned()),
        Box::new(|m| m.rows_emitted += 1),
        Box::new(|m| m.parts.swap(0, 1)),
        Box::new(|m| m.parts[1].file = "../part-0002.jsonl.gz".to_owned()),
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
        assert!(execute::validate_hub_export(&broken, &release, &identity).is_err());
    }
    Ok(())
}

#[test]
fn a_hub_export_is_loaded_from_the_parts_its_summary_lists_on_the_tasks_disk() -> anyhow::Result<()>
{
    let price = Lane::ApartmentPrice.contract()?;
    let release = price_release("20990720")?;
    let identity = release.run_identity(price.lane.id());
    let work = std::env::temp_dir().join(format!("silver-refresh-hub-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&work)?;
    let summary = serde_json::to_string(&serde_json::json!({
        "schema_version": 1, "status": "complete",
        "input_object_key": release.object("source")?.object_key,
        "source_snapshot_id": identity, "vintage": "209907", "rows_per_part": 10,
        "rows_read": 14, "rows_emitted": 13, "rejected_rows": 1, "pnu_ok": 12, "pnu_bad": 1,
        "parts": [{"file": "part-0001.jsonl.gz", "rows": 10, "bytes": 5},
                  {"file": "part-0002.jsonl.gz", "rows": 3, "bytes": 5}],
    }))?;
    std::fs::write(work.join("export-summary.json"), summary)?;
    let loaded = execute::handoffs(&price, &release, &identity, &work);
    std::fs::remove_dir_all(&work)?;
    let (files, rows) = loaded?;
    assert_eq!(rows, Some(13));
    assert_eq!(
        files,
        ["part-0001.jsonl.gz", "part-0002.jsonl.gz"].map(|file| work
            .join(execute::HANDOFF)
            .join(file)
            .to_string_lossy()
            .into_owned())
    );
    Ok(())
}

// ---- what a changed run starts -------------------------------------------------------------

fn env_map(env: Vec<(String, String)>) -> BTreeMap<String, String> {
    env.into_iter().collect()
}

#[test]
fn the_unit_export_reads_exactly_the_release_the_ledger_picked() -> anyhow::Result<()> {
    let contract = Lane::Units.contract()?;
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
    assert_eq!(env[&key("APPLY_APPROVED_OVERRIDES")], "1");
    assert_eq!(Path::new(&env[&key("BRONZE_ROOT")]), work);
    Ok(())
}

/// Root ADR-0391 addendum: the unit areas load part by part, the way ADR-0357's part lanes do, so
/// no step of theirs is the 7,246s one-run load of 2026-10-20.
#[test]
fn the_unit_areas_export_parquet_parts_on_the_tasks_disk() -> anyhow::Result<()> {
    let contract = Lane::UnitAreas.contract()?;
    assert_eq!(contract.kind, ExportKind::UnitArea);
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
    assert_eq!(env[&key("OUTPUT_FORMAT")], "parquet");
    assert_eq!(env[&key("CHUNK_ROWS")], "1000000");
    assert_eq!(
        Path::new(&env[&key("OUTPUT_PATH")]),
        Path::new("/w").join(execute::HANDOFF)
    );
    // 2026-11-07 07:00: the export named its object by the role `source`, which this lane calls
    // `unit_area`, and every run stopped at "the release has no source object".
    assert_eq!(env[&key("SOURCE_OBJECT")], "OPN20990720SYNTHETIC.zip");
    // Nothing of the export goes anywhere but the work directory.
    assert!(env.values().all(|value| !value.starts_with("work/")));
    Ok(())
}

#[test]
fn a_register_contract_without_its_part_size_is_refused() -> anyhow::Result<()> {
    // Synthetic: a register export with no part size would write the release as one file, the
    // one-run step of 2026-10 the unit could not hold.
    for lane in [Lane::UnitAreas, Lane::Units] {
        let text = planted(lane, |v| {
            v["silver_refresh"]
                .as_object_mut()
                .map(|block| block.remove("export_chunk_rows"));
        })?;
        assert!(LaneContract::parse(lane, &text).is_err(), "accepted {text}");
    }
    Ok(())
}

#[test]
fn the_hub_export_gets_the_ledger_size_and_writes_to_the_work_directory() -> anyhow::Result<()> {
    let contract = Lane::ApartmentPrice.contract()?;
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
        Path::new(&env["FOUNDATION_PLATFORM_APARTMENT_PRICE_OUTPUT_PATH"]),
        Path::new("/w").join(execute::HANDOFF)
    );
    assert!(!env.keys().any(|name| name.contains("OBJECT_PREFIX")));
    Ok(())
}

#[test]
fn every_aws_lane_may_read_the_bronze_of_every_source_it_reads() -> anyhow::Result<()> {
    // W121g, 2026-12-04: the units lane reads the titles and the basis outline beside its own source, and its
    // read grant named only its own, so its vended credential was refused the basis outline's ZIP.
    // Read when the test runs, not compiled in: the crate's build does not depend on the platform contract.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../config/aws-platform.contract.json");
    let platform: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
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
        }
        let granted = lane["read_prefixes"]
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
