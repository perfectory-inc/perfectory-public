//! The VWorld land lanes (root ADR-0169 step 3): release selection from the ledger's ZIP members,
//! the table's own record, the contracts and what a changed run starts. Fixtures are synthetic:
//! region codes 97–99, object keys and dates that name no real file.
use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Context;
use chrono::NaiveDate;

use super::land::{
    self, Candidate, Completeness, LandRelease, LandRule, MeasuredObject, Reading, SidoCalendar,
    MEASURE_COMMAND,
};
use super::lane::{ExportKind, Lane, LaneContract};
use super::release::LedgerObject;
use super::*;

const PRICE: &str = "vworldkr__land_individual_price";
const ZONE: &str = "vworldkr__land_use_zone_code";

const LAND_LANES: [Lane; 11] = [
    Lane::LandCharacteristic,
    Lane::LandForestLedger,
    Lane::LandIndividualPrice,
    Lane::LandOwnership,
    Lane::LandRightRegistration,
    Lane::LandTransferHistory,
    Lane::LandUsePlan,
    Lane::LandUseZoneArea,
    Lane::LandUseZoneCode,
    Lane::RealEstateBrokerOffice,
    Lane::RealEstateBrokerMember,
];

fn rule() -> LandRule {
    LandRule {
        source: PRICE.to_owned(),
        member_name: r"^AL_D151_(?P<region>[0-9]{2})_(?P<vintage>[0-9]{8})\.csv$".to_owned(),
        completeness: Completeness::Sido,
        listed_regions: Vec::new(),
        snapshot_label: "vworldkr-land-individual-price".to_owned(),
        handoff_prefix: format!("work/{PRICE}"),
        handoff_suffix: ".jsonl.gz".to_owned(),
    }
}

fn zone_rule() -> LandRule {
    LandRule {
        source: ZONE.to_owned(),
        member_name: r"^LART_LMISZONE\.csv$".to_owned(),
        completeness: Completeness::National,
        listed_regions: Vec::new(),
        snapshot_label: "vworldkr-land-use-zone-code".to_owned(),
        handoff_prefix: format!("work/{ZONE}"),
        handoff_suffix: ".jsonl.gz".to_owned(),
    }
}

fn ledger(slug: &str, name: &str, day: u32, updated: Option<u32>) -> anyhow::Result<LedgerObject> {
    Ok(LedgerObject {
        slug: slug.to_owned(),
        object_key: format!("bronze/source={slug}/{name}.zip"),
        snapshot_date: NaiveDate::from_ymd_opt(2099, 12, day).context("valid day")?,
        provider_updated_at: updated.and_then(|d| NaiveDate::from_ymd_opt(2099, 12, d)),
        size_bytes: 2048,
        checksum_sha256: "c".repeat(64),
    })
}

/// A measured price ZIP holding one CSV for `region` of `vintage`, beside a DBF sibling member.
fn price(
    name: &str,
    region: &str,
    vintage: &str,
    updated: Option<u32>,
) -> anyhow::Result<MeasuredObject> {
    Ok(MeasuredObject {
        object: ledger(PRICE, name, 1, updated)?,
        reading: Reading::Zip(vec![
            format!("AL_D151_{region}_{vintage}.csv"),
            "README.txt".to_owned(),
        ]),
    })
}

fn converts_price(name: &str) -> bool {
    name.starts_with("AL_D151_") && name.ends_with(".csv")
}

/// One row of `silver.legal_dong_code`, as the scan decodes it.
fn code_row(
    snapshot: &str,
    sido: &str,
    status: &str,
    created: &str,
    abolished: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let row = serde_json::json!({
        "region_cd": format!("{sido}00000000"),
        "status": status,
        "snapshot_date": snapshot,
        "created_date": created,
        "abolished_date": abolished,
    });
    row.as_object().cloned().unwrap_or_default()
}

/// A code list whose 시도 are `codes`, all in force since always.
fn sido(codes: &[&str]) -> anyhow::Result<SidoCalendar> {
    let rows: Vec<_> = codes
        .iter()
        .map(|code| code_row("2099-12-01", code, "존재", "", ""))
        .collect();
    SidoCalendar::from_snapshot_rows(&rows)
}

/// Selects with a code list of the 시도 `codes`.
fn select(codes: &[&str], measured: &[MeasuredObject]) -> anyhow::Result<LandRelease> {
    let candidates = land::candidates(&rule(), measured, converts_price)?;
    land::select(&rule(), &candidates.found, Some(&sido(codes)?))
}

fn regions(release: &LandRelease) -> Vec<&str> {
    release
        .objects
        .iter()
        .map(|(region, _)| region.as_str())
        .collect()
}

// ---- release selection ---------------------------------------------------------------------

#[test]
fn the_newest_vintage_covering_every_region_is_the_release() -> anyhow::Result<()> {
    let measured = [
        price("SYNTHETIC-01", "97", "20990101", None)?,
        price("SYNTHETIC-02", "98", "20990101", None)?,
        price("SYNTHETIC-03", "97", "20990201", None)?,
        price("SYNTHETIC-04", "98", "20990201", None)?,
        // another dataset in the same prefix: no member the rule names
        MeasuredObject {
            object: ledger(PRICE, "SYNTHETIC-05", 1, None)?,
            reading: Reading::Zip(vec!["AL_D150_97_20990201.dbf".to_owned()]),
        },
        // settled readings that are not ZIPs hold nothing to load
        MeasuredObject {
            object: ledger(PRICE, "SYNTHETIC-06", 1, None)?,
            reading: Reading::NotLoadable,
        },
    ];
    let release = select(&["97", "98"], &measured)?;
    assert_eq!(release.vintage, "20990201");
    assert_eq!(regions(&release), ["97", "98"]);
    assert!(release.skipped_incomplete.is_empty());
    assert_eq!(
        release.object_keys(),
        [
            format!("bronze/source={PRICE}/SYNTHETIC-03.zip"),
            format!("bronze/source={PRICE}/SYNTHETIC-04.zip")
        ]
    );
    assert_eq!(
        release.source_snapshot_id(&rule())?,
        "vworldkr-land-individual-price:20990201"
    );
    Ok(())
}

#[test]
fn a_newer_vintage_missing_a_region_is_skipped_not_loaded() -> anyhow::Result<()> {
    let measured = [
        price("SYNTHETIC-01", "97", "20990101", None)?,
        price("SYNTHETIC-02", "98", "20990101", None)?,
        // the newest harvest has only one of the two regions so far
        price("SYNTHETIC-03", "97", "20990301", None)?,
    ];
    let release = select(&["97", "98"], &measured)?;
    assert_eq!(release.vintage, "20990101");
    assert_eq!(release.skipped_incomplete, ["20990301 regions=97"]);
    // A vintage with more regions than the contract's is not a release either.
    let error = select(&["97"], &measured[..2])
        .err()
        .context("two regions are not the one the rule requires")?;
    assert!(
        error.to_string().contains("20990101 regions=97,98"),
        "{error:#}"
    );
    Ok(())
}

/// A code list in which 시도 98 and 99 merge into 96 on 2099-06-01 (synthetic codes).
fn merger() -> anyhow::Result<SidoCalendar> {
    SidoCalendar::from_snapshot_rows(&[
        code_row("2099-12-01", "97", "존재", "", ""),
        code_row("2099-12-01", "98", "폐지", "", "20990601"),
        code_row("2099-12-01", "99", "폐지", "19880101", "20990601"),
        code_row("2099-12-01", "96", "존재", "20990601", ""),
        // a 폐지 row without its day cannot be placed and is left out
        code_row("2099-12-01", "95", "폐지", "", ""),
        // not a 시도 row
        {
            let mut row = code_row("2099-12-01", "97", "존재", "", "");
            row.insert("region_cd".to_owned(), "9711000000".into());
            row
        },
        // an older snapshot is not read: the newest one says what each code's days are
        code_row("2099-11-01", "94", "존재", "", ""),
    ])
}

#[test]
fn the_code_list_says_which_sido_a_day_has() -> anyhow::Result<()> {
    let calendar = merger()?;
    let on = |day: &str| calendar.on(day).into_iter().collect::<Vec<_>>();
    assert_eq!(on("20990531"), ["97", "98", "99"]);
    assert_eq!(on("20990601"), ["96", "97"]);
    // A list that names no current 시도 is no list.
    let empty =
        SidoCalendar::from_snapshot_rows(&[code_row("2099-12-01", "98", "폐지", "", "20990601")]);
    assert!(empty.is_err());
    let undated =
        SidoCalendar::from_snapshot_rows(&[code_row("2099-12-01", "97", "존재", "2099", "")]);
    assert!(undated.is_err());
    Ok(())
}

/// A row of the code list at any level (`region_cd` in full).
fn region_row(
    region: &str,
    status: &str,
    created: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let mut row = code_row("2099-12-01", "00", status, created, "");
    row.insert("region_cd".to_owned(), region.into());
    row
}

#[test]
fn a_single_tier_city_is_a_sido_by_its_one_district_row() -> anyhow::Result<()> {
    // 세종특별자치시 has no 3600000000 row, only 3611000000; leaving it out made every vintage of
    // every land lane incomplete on 2026-10-15 (synthetic prefix 93 here).
    let calendar = SidoCalendar::from_snapshot_rows(&[
        code_row("2099-12-01", "97", "존재", "", ""),
        region_row("9711000000", "존재", ""),
        region_row("9311000000", "존재", "20990301"),
    ])?;
    assert_eq!(
        calendar.on("20990228").into_iter().collect::<Vec<_>>(),
        ["97"]
    );
    assert_eq!(
        calendar.on("20990301").into_iter().collect::<Vec<_>>(),
        ["93", "97"]
    );
    // Two district-level rows under a prefix with no 시도 row: which one is the 시도 is unknown.
    let ambiguous = SidoCalendar::from_snapshot_rows(&[
        code_row("2099-12-01", "97", "존재", "", ""),
        region_row("9311000000", "존재", ""),
        region_row("9312000000", "존재", ""),
    ]);
    assert!(ambiguous.is_err());
    Ok(())
}

#[test]
fn after_a_merger_the_fewer_sido_are_a_release_and_the_old_ones_are_not() -> anyhow::Result<()> {
    let measured = [
        price("SYNTHETIC-01", "97", "20990501", None)?,
        price("SYNTHETIC-02", "98", "20990501", None)?,
        price("SYNTHETIC-03", "99", "20990501", None)?,
        // after the merger: two 시도 cover the country
        price("SYNTHETIC-04", "96", "20990701", None)?,
        price("SYNTHETIC-05", "97", "20990701", None)?,
        // a newer harvest still under the old codes is not loaded under a date they had ended
        price("SYNTHETIC-06", "97", "20990801", None)?,
        price("SYNTHETIC-07", "98", "20990801", None)?,
        price("SYNTHETIC-08", "99", "20990801", None)?,
    ];
    let candidates = land::candidates(&rule(), &measured, converts_price)?;
    let release = land::select(&rule(), &candidates.found, Some(&merger()?))?;
    assert_eq!(release.vintage, "20990701");
    assert_eq!(regions(&release), ["96", "97"]);
    assert_eq!(release.skipped_incomplete, ["20990801 regions=97,98,99"]);
    // Before the merger's harvest, the three old 시도 are the release.
    let older = land::candidates(&rule(), &measured[..3], converts_price)?;
    let release = land::select(&rule(), &older.found, Some(&merger()?))?;
    assert_eq!(regions(&release), ["97", "98", "99"]);
    // A 시도 lane without the code list is refused, never guessed.
    assert!(land::select(&rule(), &candidates.found, None).is_err());
    Ok(())
}

/// A 시도-level row of `silver.legal_dong_code_change`, as the scan decodes it.
fn pair_row(
    kind: &str,
    old: &str,
    new: &str,
    effective: &str,
    source: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let row = serde_json::json!({
        "kind": kind,
        "old_code": format!("{old}00000000"),
        "new_code": format!("{new}00000000"),
        "level": "sido",
        "effective_date": effective,
        "source": source,
    });
    row.as_object().cloned().unwrap_or_default()
}

#[test]
fn a_harvest_under_merged_codes_is_a_release_when_the_recorded_pairs_carry_it() -> anyhow::Result<()>
{
    // Root ADR-0372. 2026-11-03: VWorld's 토지소유정보 harvest of 2026-10-25 still filed 광주 and
    // 전남 under 29 and 46, ended by the 2026-07-01 merger into 12, so the lane skipped it every
    // day and served the 2025-08-31 harvest. The code change table records 29 -> 12 and 46 -> 12.
    let measured = [
        price("SYNTHETIC-01", "96", "20990701", None)?,
        price("SYNTHETIC-02", "97", "20990701", None)?,
        price("SYNTHETIC-03", "97", "20990801", None)?,
        price("SYNTHETIC-04", "98", "20990801", None)?,
        price("SYNTHETIC-05", "99", "20990801", None)?,
    ];
    let candidates = land::candidates(&rule(), &measured, converts_price)?;
    let pairs = [
        pair_row("pair", "98", "96", "20990601", "derived"),
        pair_row("pair", "99", "96", "20990601", "derived"),
    ];
    let calendar = merger()?.with_pairs(&pairs);
    let release = land::select(&rule(), &candidates.found, Some(&calendar))?;
    assert_eq!(release.vintage, "20990801");
    assert_eq!(regions(&release), ["97", "98", "99"]);
    assert!(release.skipped_incomplete.is_empty());
    let held = |codes: &[&'static str]| codes.iter().copied().collect::<BTreeSet<&str>>();
    // A pair a supersession withdrew carries nothing (root ADR-0329); a steward's pair stays.
    let withdrawn = merger()?.with_pairs(&[
        pair_row("pair", "98", "96", "20990601", "derived"),
        pair_row("supersession", "98", "96", "20990601", "derived"),
        pair_row("pair", "99", "96", "20990601", "steward:someone"),
        pair_row("supersession", "99", "96", "20990601", "derived"),
    ]);
    assert_eq!(
        withdrawn.carried(&held(&["97", "98", "99"]), "20990801"),
        None
    );
    assert!(withdrawn
        .carried(&held(&["97", "99"]), "20990801")
        .is_some());
    // A pair not yet in effect on the harvest's day carries nothing.
    let late = merger()?.with_pairs(&[pair_row("pair", "98", "96", "20991001", "derived")]);
    assert_eq!(late.carried(&held(&["97", "98"]), "20990801"), None);
    // A 시도 held under its new code and carried onto too would load its parcels twice.
    assert_eq!(
        calendar.carried(&held(&["96", "97", "98"]), "20990801"),
        None
    );
    // Carried onto the day's 시도 but one short: still incomplete.
    assert_eq!(
        calendar.carried(&held(&["98", "99"]), "20990801"),
        Some(["96".to_owned()].into_iter().collect())
    );
    Ok(())
}

#[test]
fn a_sido_filed_again_under_its_new_code_is_read_from_the_later_filing() -> anyhow::Result<()> {
    // Root ADR-0372, 2026-12-10 addendum. VWorld filed its 토지소유정보 harvest of 2026-10-25 under
    // the ended 29 and 46 (updated 10-27), and on 11-18 again under 12. The vintage held 12 under its
    // own code and carried onto, so every run from 12-04 skipped it and served the 2025-08-31 one.
    let pairs = [
        pair_row("pair", "98", "96", "20990601", "derived"),
        pair_row("pair", "99", "96", "20990601", "derived"),
    ];
    let calendar = merger()?.with_pairs(&pairs);
    let harvest = |new: Option<u32>, old: Option<u32>| -> anyhow::Result<LandRelease> {
        let measured = [
            price("SYNTHETIC-01", "97", "20990701", Some(1))?,
            price("SYNTHETIC-02", "96", "20990701", Some(1))?,
            price("SYNTHETIC-03", "97", "20990801", Some(2))?,
            price("SYNTHETIC-04", "98", "20990801", old)?,
            price("SYNTHETIC-05", "99", "20990801", old)?,
            price("SYNTHETIC-06", "96", "20990801", new)?,
        ];
        let candidates = land::candidates(&rule(), &measured, converts_price)?;
        land::select(&rule(), &candidates.found, Some(&calendar))
    };
    // Filed again later under the new code: the new filing is the 시도, the old ones are left out.
    let release = harvest(Some(18), Some(10))?;
    assert_eq!(
        (release.vintage.as_str(), regions(&release)),
        ("20990801", vec!["96", "97"])
    );
    assert_eq!(
        release.superseded,
        ["20990801 region=98", "20990801 region=99"]
    );
    assert!(release.skipped_incomplete.is_empty());
    // The old codes updated later: they are the 시도, carried by the pairs as before.
    let release = harvest(Some(10), Some(18))?;
    assert_eq!(regions(&release), ["97", "98", "99"]);
    assert_eq!(release.superseded, ["20990801 region=96"]);
    // The same day, or a side with none: the dates do not say which, so the vintage is no release.
    for (new, old) in [(Some(10), Some(10)), (None, Some(10)), (Some(18), None)] {
        let release = harvest(new, old)?;
        assert_eq!(release.vintage, "20990701", "{new:?} {old:?}");
        assert!(
            release.skipped_incomplete[0]
                .contains("시도 96 is filed under 96 and again under 98,99"),
            "{:?}",
            release.skipped_incomplete
        );
    }
    Ok(())
}

#[test]
fn an_object_not_yet_measured_refuses_the_run_and_names_the_command() -> anyhow::Result<()> {
    let measured = [
        price("SYNTHETIC-01", "97", "20990101", None)?,
        MeasuredObject {
            object: ledger(PRICE, "SYNTHETIC-NEW", 1, None)?,
            reading: Reading::Unmeasured,
        },
    ];
    let error = land::candidates(&rule(), &measured, converts_price)
        .err()
        .context("an unmeasured object may hold the newest vintage")?;
    let message = error.to_string();
    assert!(message.contains(MEASURE_COMMAND), "{message}");
    assert!(message.contains("SYNTHETIC-NEW"), "{message}");
    assert!(message.contains(PRICE), "{message}");
    Ok(())
}

#[test]
fn two_objects_of_a_region_resolve_to_the_later_provider_update() -> anyhow::Result<()> {
    let earlier = price("SYNTHETIC-01", "97", "20990101", Some(3))?;
    let later = price("SYNTHETIC-02", "97", "20990101", Some(9))?;
    for measured in [
        [earlier.clone(), later.clone()],
        [later.clone(), earlier.clone()],
    ] {
        let release = select(&["97"], &measured)?;
        assert_eq!(release.objects[0].1, later.object);
    }
    Ok(())
}

#[test]
fn two_objects_of_a_region_with_the_same_update_date_and_the_same_bytes_are_one(
) -> anyhow::Result<()> {
    // 2026-12-10: region 50 of a land_use_plan vintage was listed twice, byte for byte.
    let first = price("SYNTHETIC-1406", "97", "20990101", Some(9))?;
    let second = price("SYNTHETIC-1407", "97", "20990101", Some(9))?;
    for measured in [
        [first.clone(), second.clone()],
        [second.clone(), first.clone()],
    ] {
        let release = select(&["97"], &measured)?;
        assert_eq!(
            release.objects[0].1, first.object,
            "the first key, in any order"
        );
    }
    Ok(())
}

#[test]
fn two_objects_of_a_region_with_the_same_or_no_update_date_are_refused() -> anyhow::Result<()> {
    for updated in [Some(9), None] {
        let mut other = price("SYNTHETIC-02", "97", "20990101", updated)?;
        other.object.checksum_sha256 = "d".repeat(64);
        let measured = [price("SYNTHETIC-01", "97", "20990101", updated)?, other];
        let error = select(&["97"], &measured)
            .err()
            .context("a tie must not be broken by key order")?;
        assert!(
            format!("{error:#}").contains("refusing to choose"),
            "{error:#}"
        );
    }
    // A tie in an incomplete newer vintage does not matter: that vintage is not chosen.
    let measured = [
        price("SYNTHETIC-01", "97", "20990101", None)?,
        price("SYNTHETIC-02", "98", "20990101", None)?,
        price("SYNTHETIC-03", "97", "20990201", None)?,
        price("SYNTHETIC-04", "97", "20990201", None)?,
    ];
    assert_eq!(select(&["97", "98"], &measured)?.vintage, "20990101");
    Ok(())
}

#[test]
fn an_object_the_export_would_refuse_is_left_out_and_named() -> anyhow::Result<()> {
    let mut double = price("SYNTHETIC-02", "98", "20990101", None)?;
    double.reading = Reading::Zip(vec![
        "AL_D151_98_20990101.csv".to_owned(),
        "AL_D151_98_20990101_copy.csv".to_owned(),
    ]);
    let undated = price("SYNTHETIC-03", "97", "20991399", None)?;
    let measured = [
        price("SYNTHETIC-01", "97", "20990101", None)?,
        double,
        undated,
    ];
    let candidates = land::candidates(&rule(), &measured, converts_price)?;
    assert_eq!(candidates.found.len(), 1);
    assert_eq!(candidates.refused.len(), 2, "{:?}", candidates.refused);
    assert!(candidates.refused[0].contains("SYNTHETIC-02"));
    assert!(candidates.refused[1].contains("no date"));
    // Without it 98 is uncovered, so there is no release rather than a guessed one.
    assert!(land::select(&rule(), &candidates.found, Some(&sido(&["97", "98"])?)).is_err());
    Ok(())
}

#[test]
fn a_national_lane_loads_its_one_newest_object() -> anyhow::Result<()> {
    let code_table = |name: &str, day: u32| -> anyhow::Result<MeasuredObject> {
        Ok(MeasuredObject {
            object: ledger(ZONE, name, day, None)?,
            reading: Reading::Zip(vec!["LART_LMISZONE.csv".to_owned()]),
        })
    };
    let measured = [
        code_table("SYNTHETIC-1", 1)?,
        code_table("SYNTHETIC-3", 3)?,
        // the spreadsheet sibling is a ZIP too, of other members
        MeasuredObject {
            object: ledger(ZONE, "SYNTHETIC-2", 5, None)?,
            reading: Reading::Zip(vec!["[Content_Types].xml".to_owned()]),
        },
    ];
    let candidates = land::candidates(&zone_rule(), &measured, |n| n == "LART_LMISZONE.csv")?;
    let release = land::select(&zone_rule(), &candidates.found, None)?;
    assert_eq!(release.vintage, "20991203");
    assert_eq!(regions(&release), ["national"]);
    assert_eq!(
        release.source_snapshot_id(&zone_rule())?,
        "vworldkr-land-use-zone-code:SYNTHETIC-3"
    );
    // Two objects of one ledger day are a tie unless the provider dates them apart, or they hold the
    // same bytes.
    let mut other = code_table("SYNTHETIC-3", 3)?;
    other.object.checksum_sha256 = "d".repeat(64);
    let tied = [code_table("SYNTHETIC-1", 3)?, other];
    let candidates = land::candidates(&zone_rule(), &tied, |n| n == "LART_LMISZONE.csv")?;
    assert!(land::select(&zone_rule(), &candidates.found, None).is_err());
    Ok(())
}

// ---- unchanged or changed ------------------------------------------------------------------

fn candidates_of(measured: &[MeasuredObject]) -> anyhow::Result<Vec<Candidate>> {
    Ok(land::candidates(&rule(), measured, converts_price)?.found)
}

#[test]
fn a_release_the_table_records_or_a_newer_one_is_unchanged() -> anyhow::Result<()> {
    let measured = [
        price("SYNTHETIC-01", "97", "20990101", None)?,
        price("SYNTHETIC-02", "98", "20990101", None)?,
        price("SYNTHETIC-03", "97", "20990201", None)?,
        price("SYNTHETIC-04", "98", "20990201", None)?,
    ];
    let all = candidates_of(&measured)?;
    let newest = land::select(&rule(), &all, Some(&sido(&["97", "98"])?))?;
    let key = |name: &str| format!("bronze/source={PRICE}/{name}.zip");
    let ingested: BTreeSet<String> = [
        key("SYNTHETIC-03"),
        key("SYNTHETIC-04"),
        key("SYNTHETIC-01"),
    ]
    .into();
    assert_eq!(
        land::decide(&newest, &all, &ingested),
        Decision::Unchanged("already_loaded")
    );
    // Half of the release recorded is a run that stopped: it is loaded again (and resumes).
    let half: BTreeSet<String> = [key("SYNTHETIC-03")].into();
    assert_eq!(land::decide(&newest, &all, &half), Decision::ExportAndLoad);
    // An older release in the table is replaced.
    let older: BTreeSet<String> = [key("SYNTHETIC-01"), key("SYNTHETIC-02")].into();
    assert_eq!(land::decide(&newest, &all, &older), Decision::ExportAndLoad);
    // A newer release in the table is never replaced by an older one.
    let previous = land::select(
        &rule(),
        &candidates_of(&measured[..2])?,
        Some(&sido(&["97", "98"])?),
    )?;
    assert_eq!(
        land::decide(&previous, &all, &half),
        Decision::Unchanged("newer_release_loaded")
    );
    let line = outcome_line(
        Lane::LandIndividualPrice,
        &newest.vintage,
        &Decision::Unchanged("already_loaded"),
        &newest.source_snapshot_id(&rule())?,
        None,
    );
    assert_eq!(
        line,
        "silver-refresh-outcome lane=land-individual-price outcome=unchanged reason=already_loaded release=20990201 identity=vworldkr-land-individual-price:20990201 rows=0"
    );
    Ok(())
}

#[test]
fn a_lane_takes_every_complete_release_oldest_first() -> anyhow::Result<()> {
    // Lakekeeper's land tables lacked the older releases Basin held: a lane loaded only the newest (2026-12-10).
    let measured = [
        price("SYNTHETIC-01", "97", "20990101", None)?,
        price("SYNTHETIC-02", "98", "20990101", None)?,
        price("SYNTHETIC-03", "97", "20990201", None)?,
        price("SYNTHETIC-04", "97", "20990301", None)?,
        price("SYNTHETIC-05", "98", "20990301", None)?,
        price("SYNTHETIC-06", "97", "20990401", None)?,
    ];
    let releases = land::select_all(
        &rule(),
        &candidates_of(&measured)?,
        Some(&sido(&["97", "98"])?),
    )?;
    let vintages: Vec<&str> = releases
        .iter()
        .map(|release| release.vintage.as_str())
        .collect();
    assert_eq!(vintages, ["20990101", "20990301"]);
    // An incomplete vintage between two complete ones is not named; one newer than the last is, on the last.
    assert!(releases[0].skipped_incomplete.is_empty());
    assert_eq!(releases[1].skipped_incomplete, ["20990401 regions=97"]);
    // A table holding the newer release does not take the older one after it.
    let key = |name: &str| format!("bronze/source={PRICE}/{name}.zip");
    let newer: BTreeSet<String> = [key("SYNTHETIC-04"), key("SYNTHETIC-05")].into();
    let all = candidates_of(&measured)?;
    assert_eq!(
        land::decide(&releases[0], &all, &newer),
        Decision::Unchanged("newer_release_loaded")
    );
    // An empty (rebuilt) table takes the oldest first.
    assert_eq!(
        land::decide(&releases[0], &all, &BTreeSet::new()),
        Decision::ExportAndLoad
    );
    Ok(())
}

// ---- the contracts -------------------------------------------------------------------------

#[test]
fn every_land_contract_is_a_land_lane_of_its_export() -> anyhow::Result<()> {
    for lane in LAND_LANES {
        let contract = lane.contract()?;
        let rule = contract
            .land
            .as_ref()
            .context("a land lane has a land rule")?;
        let export = crate::land_use_silver_export::export_command(&contract.export)
            .context("a land export")?;
        assert_eq!(export.table, contract.table);
        assert!(
            matches!(contract.kind, ExportKind::Land { env_prefix } if env_prefix == export.env_prefix)
        );
        assert!(contract.roles.is_empty());
        assert_eq!(
            rule.handoff_prefix,
            format!("work/{}", rule.source),
            "{}",
            lane.id()
        );
        assert_eq!(
            rule.snapshot_label,
            rule.source.replace("__", "-").replace('_', "-")
        );
    }
    Ok(())
}

/// For each lane, a synthetic member it loads and siblings in its prefix it must not.
fn members(lane: Lane) -> (&'static str, &'static [&'static str]) {
    match lane {
        Lane::LandCharacteristic => ("AL_D195_97_20991231.csv", &["AL_D194_97110_20991231.shp"]),
        Lane::LandForestLedger => ("AL_D003_97_20991231.csv", &["CH_D003_97_20991231.csv"]),
        Lane::LandIndividualPrice => ("AL_D151_97_20991231.csv", &["AL_D150_97_20991231.dbf"]),
        Lane::LandOwnership => ("AL_D161_97_20991231.csv", &["AL_D160_97_20991231.dbf"]),
        Lane::LandRightRegistration => ("AL_D006_97_20991231.csv", &["CH_D006_97_20991231.csv"]),
        Lane::LandTransferHistory => ("AL_D157_97_20991231.csv", &["CH_D157_97_20991231.csv"]),
        Lane::LandUsePlan => ("AL_D155_97_20991231.csv", &["AL_D154_97_20991231.shp"]),
        Lane::LandUseZoneArea => ("AL_D032_00_20991231.shp", &["AL_D032_00_20991231.dbf"]),
        Lane::RealEstateBrokerOffice => (
            "AL_D171_00_20991231.csv",
            &["AL_D172_00_20991231.csv", "AL_D170_00_20991231.shp"],
        ),
        Lane::RealEstateBrokerMember => (
            "AL_D172_00_20991231.csv",
            &["AL_D171_00_20991231.csv", "AL_D170_00_20991231.shp"],
        ),
        _ => ("LART_LMISZONE.csv", &["[Content_Types].xml"]),
    }
}

#[test]
fn every_land_rule_reads_what_its_export_converts_and_nothing_beside_it() -> anyhow::Result<()> {
    for lane in LAND_LANES {
        let contract = lane.contract()?;
        let rule = contract.land.as_ref().context("a land rule")?;
        let regex = rule.member_regex()?;
        let export = crate::land_use_silver_export::export_command(&contract.export)
            .context("a land export")?;
        let (loaded, siblings) = members(lane);
        assert!(
            regex.is_match(loaded) && export.converts_member(loaded),
            "{}",
            lane.id()
        );
        for sibling in siblings {
            assert!(
                !regex.is_match(sibling) && !export.converts_member(sibling),
                "{sibling}"
            );
        }
        if rule.completeness == Completeness::Sido {
            // The 시도 are the code list's on the vintage's day, never a number in the contract.
            let (_, text) = lane.contract_source();
            let value: serde_json::Value = serde_json::from_str(text)?;
            let completeness = &value["silver_refresh"]["completeness"];
            assert!(completeness.get("count").is_none(), "{}", lane.id());
            assert_eq!(
                completeness["regions_from"],
                "silver.legal_dong_code",
                "{}",
                lane.id()
            );
            let captures = regex.captures(loaded).context("captures")?;
            assert_eq!(&captures["region"], "97");
            assert_eq!(&captures["vintage"], "20991231");
        } else if rule.completeness == Completeness::Listed {
            let captures = regex.captures(loaded).context("captures")?;
            assert!(rule
                .listed_regions
                .iter()
                .any(|region| region == &captures["region"]));
            assert_eq!(&captures["vintage"], "20991231");
        } else {
            assert_eq!(lane, Lane::LandUseZoneCode);
        }
    }
    Ok(())
}

fn planted(lane: Lane, edit: impl FnOnce(&mut serde_json::Value)) -> anyhow::Result<String> {
    let (_, text) = lane.contract_source();
    let mut value: serde_json::Value = serde_json::from_str(text)?;
    edit(&mut value);
    Ok(value.to_string())
}

#[test]
fn a_land_contract_that_names_a_release_or_would_misload_is_refused() -> anyhow::Result<()> {
    type Edit = Box<dyn FnOnce(&mut serde_json::Value)>;
    let refused: Vec<(Lane, Edit)> = vec![
        // hand-picked releases back in the contract
        (
            Lane::LandUsePlan,
            Box::new(|v| v["selected_vintage"] = "20991231".into()),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| v["objects"] = serde_json::json!([])),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| v["granularity_counts"] = serde_json::json!({"sido": 17})),
        ),
        (
            Lane::LandUseZoneCode,
            Box::new(|v| v["objects"] = serde_json::json!([])),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| v["silver_refresh"]["selected_vintage"] = "20991231".into()),
        ),
        // another table than the export writes
        (
            Lane::LandUsePlan,
            Box::new(|v| {
                v["silver_refresh"]["export"] = "export-land-individual-price-silver-handoff".into()
            }),
        ),
        // a rule that cannot say the region or the vintage, or is not anchored
        (
            Lane::LandUsePlan,
            Box::new(|v| {
                v["silver_refresh"]["member_name"] = r"^AL_D155_[0-9]{2}_[0-9]{8}\.csv$".into()
            }),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| {
                v["silver_refresh"]["member_name"] =
                    r"AL_D155_(?P<region>[0-9]{2})_(?P<vintage>[0-9]{8})".into()
            }),
        ),
        (
            Lane::LandUseZoneCode,
            Box::new(|v| {
                v["silver_refresh"]["member_name"] = r"^(?P<region>LART)_LMISZONE\.csv$".into()
            }),
        ),
        // completeness that is not 시도 from the code list or national 1: a hand-written 시도
        // count (17 stopped being true on 2026-07-01) or another list of regions
        (
            Lane::LandUsePlan,
            Box::new(|v| v["silver_refresh"]["completeness"]["count"] = 17.into()),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| v["silver_refresh"]["completeness"]["count"] = 16.into()),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| {
                v["silver_refresh"]["completeness"]["regions_from"] =
                    "silver.administrative_boundary".into()
            }),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| {
                if let Some(block) = v["silver_refresh"]["completeness"].as_object_mut() {
                    block.remove("regions_from");
                }
            }),
        ),
        (
            Lane::LandUseZoneCode,
            Box::new(|v| v["silver_refresh"]["completeness"]["count"] = 2.into()),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| {
                v["silver_refresh"]["completeness"]["load_granularity"] = "sigungu".into()
            }),
        ),
        // hub fields, or another provider's source
        (
            Lane::LandUsePlan,
            Box::new(|v| v["silver_refresh"]["roles"] = serde_json::json!({"source": PRICE})),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| v["silver_refresh"]["source"] = "hubgokr__building_register_main".into()),
        ),
        // a handoff the export would not compress or the loader not find
        (
            Lane::LandUsePlan,
            Box::new(|v| v["handoff_suffix"] = ".jsonl".into()),
        ),
        (
            Lane::LandUsePlan,
            Box::new(|v| v["handoff_prefix"] = "bronze/elsewhere".into()),
        ),
    ];
    for (lane, edit) in refused {
        let text = planted(lane, edit)?;
        assert!(LaneContract::parse(lane, &text).is_err(), "accepted {text}");
    }
    // The unedited contracts parse, so each refusal above is its planted break.
    for lane in [Lane::LandUsePlan, Lane::LandUseZoneCode] {
        LaneContract::parse(lane, &planted(lane, |_| {})?)?;
    }
    // A hub lane may not carry land fields.
    let text = planted(Lane::Titles, |v| {
        v["silver_refresh"]["source"] = PRICE.into()
    })?;
    assert!(LaneContract::parse(Lane::Titles, &text).is_err());
    Ok(())
}

// ---- what a changed run starts -------------------------------------------------------------

#[test]
fn each_object_is_exported_to_its_own_handoff_under_the_release_id() -> anyhow::Result<()> {
    let contract = Lane::LandIndividualPrice.contract()?;
    let rule = contract.land.clone().context("a land rule")?;
    let object = ledger(PRICE, "SYNTHETIC-01", 1, None)?;
    let handoff = rule.handoff_key(&object)?;
    assert_eq!(handoff, format!("work/{PRICE}/SYNTHETIC-01.jsonl.gz"));
    let ExportKind::Land { env_prefix } = contract.kind else {
        anyhow::bail!("a land kind");
    };
    let env: std::collections::BTreeMap<String, String> = land::export_environment(
        env_prefix,
        &object,
        &handoff,
        "vworldkr-land-individual-price:20991231",
        Path::new("/w/export-summary-97.json"),
    )
    .into_iter()
    .collect();
    assert_eq!(
        env["FOUNDATION_PLATFORM_LAND_INDIVIDUAL_PRICE_INPUT_OBJECT_KEY"],
        object.object_key
    );
    assert_eq!(
        env["FOUNDATION_PLATFORM_LAND_INDIVIDUAL_PRICE_OUTPUT_OBJECT_KEY"],
        handoff
    );
    assert_eq!(
        env["FOUNDATION_PLATFORM_LAND_INDIVIDUAL_PRICE_SOURCE_SNAPSHOT_ID"],
        "vworldkr-land-individual-price:20991231"
    );
    assert_eq!(env.len(), 4);
    Ok(())
}

#[test]
fn an_export_summary_says_its_rows_or_that_the_handoff_was_there() -> anyhow::Result<()> {
    let id = "vworldkr-land-individual-price:20991231";
    let converted = serde_json::json!({
        "outcome": "converted", "source": {"source_snapshot_id": id}, "output": {"row_count": 42}
    });
    assert_eq!(land::export_rows(&converted.to_string(), id)?, Some(42));
    let present =
        serde_json::json!({"outcome": "already_present", "source": {"source_snapshot_id": id}});
    assert_eq!(land::export_rows(&present.to_string(), id)?, None);
    assert!(land::export_rows(
        &converted.to_string(),
        "vworldkr-land-individual-price:20990101"
    )
    .is_err());
    let odd = serde_json::json!({"outcome": "skipped", "source": {"source_snapshot_id": id}});
    assert!(land::export_rows(&odd.to_string(), id).is_err());
    Ok(())
}

#[test]
fn regions_exported_side_by_side_come_back_in_region_order() -> anyhow::Result<()> {
    // 2026-10-11: the transfer history's 17 regions ran one after another for 60 minutes.
    let regions: Vec<u64> = (0..12).collect();
    let exported = land::export_side_by_side(
        &regions,
        "synthetic",
        |region| region + 1,
        |region, _| {
            // Later regions finish first, as a slower large region would let them.
            std::thread::sleep(std::time::Duration::from_millis(12 - region));
            Ok((region * 10, Some(1024)))
        },
    )?;
    assert_eq!(
        exported,
        (0..12).map(|region| region * 10).collect::<Vec<_>>()
    );
    assert!(land::export_side_by_side(
        &Vec::<u64>::new(),
        "synthetic",
        |_| 1,
        |_, _| Ok((0, None))
    )?
    .is_empty());
    Ok(())
}

#[test]
fn regions_without_a_measured_peak_still_all_export() -> anyhow::Result<()> {
    // A handoff already in the bucket measures no peak: the regions then run one at a time.
    let regions: Vec<u64> = (0..5).collect();
    let exported = land::export_side_by_side(
        &regions,
        "synthetic",
        |region| region + 1,
        |region, _| Ok((*region, None)),
    )?;
    assert_eq!(exported, regions);
    Ok(())
}

#[test]
fn a_failed_region_export_fails_the_release() {
    let regions: Vec<u64> = (0..8).collect();
    let failed = land::export_side_by_side(
        &regions,
        "synthetic",
        |region| region + 1,
        |region, _| {
            anyhow::ensure!(*region != 5, "region {region} export failed");
            Ok((*region, Some(1024)))
        },
    );
    assert!(
        failed.is_err(),
        "a failed region was dropped from the release"
    );
    // The smallest runs first, alone: its failure is the release's.
    let first = land::export_side_by_side(
        &regions,
        "synthetic",
        |region| region + 1,
        |region, _| {
            anyhow::ensure!(*region != 0, "the first region failed");
            Ok((*region, Some(1024)))
        },
    );
    assert!(first
        .err()
        .is_some_and(|error| error.to_string().contains("the first region failed")));
}

#[test]
fn a_region_failing_beside_others_runs_again_alone() -> anyhow::Result<()> {
    // Region 4 fails whenever another export runs at the same time, as a child the kernel stopped
    // for memory beside others would; alone it succeeds.
    let regions: Vec<u64> = (0..6).collect();
    let in_flight = std::sync::atomic::AtomicUsize::new(0);
    let exported = land::export_side_by_side(
        &regions,
        "synthetic",
        |region| region + 1,
        |region, _| {
            use std::sync::atomic::Ordering;
            let others = in_flight.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
            in_flight.fetch_sub(1, Ordering::SeqCst);
            anyhow::ensure!(
                *region != 4 || others == 0,
                "region 4 ran out of memory beside others"
            );
            Ok((*region, Some(1024)))
        },
    )?;
    assert_eq!(exported, regions);
    Ok(())
}

#[test]
fn a_regions_need_is_its_bytes_at_the_largest_measured_ratio() {
    const MIB: u64 = 1024 * 1024;
    // 2026-12-11, land-use plan 20250904: 세종's export peaked at 375 MB for its handoff's 31 MB.
    let small = land::Measured {
        peak: 375 * MIB,
        bytes: 31 * MIB,
    };
    assert_eq!(small.need(62 * MIB, u64::MAX), 750 * MIB);
    assert_eq!(
        small.need(62 * MIB, 500 * MIB),
        500 * MIB,
        "never past the budget"
    );
    let lean = land::Measured {
        peak: 8_400 * MIB,
        bytes: 933 * MIB,
    };
    assert_eq!(small.larger(lean), small);
    assert_eq!(lean.larger(small), small);
}

// ---- a lane that appends a release's changes (root ADR-0275) --------------------------------

#[test]
fn the_land_lanes_never_compare_their_key_or_load_columns() -> anyhow::Result<()> {
    for lane in LAND_LANES {
        let contract = lane.contract()?;
        let latest =
            lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(&contract.table)
                .and_then(|table| table.current_row_latest())
                .with_context(|| format!("{lane:?} declares its current rows"))?;
        for column in latest.key.iter().copied().chain([
            "data_reference_date",
            "source_record_id",
            "source_snapshot_id",
            "ingested_at_utc",
            "row_state",
        ]) {
            assert!(
                !contract.compare_content.iter().any(|c| c == column),
                "{lane:?} compares {column}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_compare_the_table_cannot_answer_is_refused() -> anyhow::Result<()> {
    let compare = |columns: serde_json::Value| {
        move |v: &mut serde_json::Value| {
            v["silver_refresh"]["compare"] = serde_json::json!({ "content_columns": columns });
        }
    };
    let refused = [
        // the key, a column the table lacks, nothing
        (
            Lane::LandTransferHistory,
            compare(serde_json::json!(["pnu"])),
        ),
        (
            Lane::LandTransferHistory,
            compare(serde_json::json!(["no_such_column"])),
        ),
        (Lane::LandTransferHistory, compare(serde_json::json!([]))),
        // the key, on another lane, and a compare with no bucket width
        (Lane::LandUsePlan, compare(serde_json::json!(["pnu"]))),
        (Lane::Titles, compare(serde_json::json!(["pnu"]))),
    ];
    for (lane, edit) in refused {
        let text = planted(lane, edit)?;
        assert!(LaneContract::parse(lane, &text).is_err(), "accepted {text}");
    }
    Ok(())
}

#[test]
fn a_geometry_tolerance_is_measured_bounded_and_over_the_tables_geometry() -> anyhow::Result<()> {
    // The zone lane tolerates a provider's few-centimetre re-projection; no other lane does.
    for lane in Lane::all() {
        let expected = (lane == Lane::LandUseZoneArea)
            .then(|| "geometry_wkb,geometry_checksum_sha256,0.1".to_owned());
        assert_eq!(
            lane.contract()?.compare_geometry_tolerance,
            expected,
            "{}",
            lane.id()
        );
    }
    let tolerance = |edit: fn(&mut serde_json::Value)| {
        move |v: &mut serde_json::Value| {
            edit(&mut v["silver_refresh"]["compare"]["geometry_tolerance"])
        }
    };
    let refused: [fn(&mut serde_json::Value); 8] = [
        |t| t["metres"] = 0.0.into(),
        |t| t["metres"] = (-0.1).into(),
        |t| t["metres"] = 1.5.into(),
        |t| t["reason"] = " ".into(),
        // a checksum outside the content, a geometry the table lacks, the content as the geometry
        |t| t["checksum_column"] = "zone_name_checksum".into(),
        |t| t["geometry_column"] = "no_such_geometry".into(),
        |t| t["geometry_column"] = "zone_name".into(),
        |t| t["unknown"] = true.into(),
    ];
    for edit in refused {
        let text = planted(Lane::LandUseZoneArea, tolerance(edit))?;
        assert!(
            LaneContract::parse(Lane::LandUseZoneArea, &text).is_err(),
            "accepted {text}"
        );
    }
    let at_most_one = planted(
        Lane::LandUseZoneArea,
        tolerance(|t| t["metres"] = 1.0.into()),
    )?;
    assert_eq!(
        LaneContract::parse(Lane::LandUseZoneArea, &at_most_one)?.compare_geometry_tolerance,
        Some("geometry_wkb,geometry_checksum_sha256,1".to_owned())
    );
    Ok(())
}

#[test]
fn a_sido_lane_compares_by_the_pnus_sido_and_a_national_lane_in_one_piece() -> anyhow::Result<()> {
    // ADR-0318: a 시도 lane's buckets are the PNU's 시도, its first two digits.
    for lane in Lane::all() {
        let contract = lane.contract()?;
        let Some(rule) = &contract.land else {
            continue;
        };
        let latest =
            lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(&contract.table)
                .and_then(|table| table.current_row_latest())
                .context("a comparing lane's table keeps versions")?;
        let expected = match rule.completeness {
            Completeness::Sido => {
                assert_eq!(latest.key.first(), Some(&"pnu"), "{}", lane.id());
                2
            }
            Completeness::National => 0,
            // The layer code, `D032`: each layer is compared and committed alone (root ADR-0362).
            // A one-file national lane keyed by the 시군구 that registered the row compares its 시도,
            // the code's first two digits (the 부동산중개업 lanes, root ADR-0511 §4).
            Completeness::Listed => match latest.key.first() {
                Some(&"layer_code") => 4,
                Some(&"sigungu_code") => 2,
                other => anyhow::bail!("{}: a listed lane keyed by {other:?}", lane.id()),
            },
        };
        assert_eq!(
            contract.compare_bucket_prefix_length,
            expected,
            "{}",
            lane.id()
        );
    }
    Ok(())
}

#[test]
fn no_compare_bucket_starts_too_late_for_the_unit_to_finish() {
    // ADR-0318: the deadline is counted against the unit's own limit, read from the unit file.
    let unit = include_str!("../../../../../../infra/systemd/foundation-silver-refresh@.service");
    assert!(
        unit.lines()
            .any(|line| line.trim()
                == format!("TimeoutStartSec={}m", super::UNIT_TIME_LIMIT_MINUTES)),
        "UNIT_TIME_LIMIT_MINUTES is not the unit's TimeoutStartSec"
    );
    const _: () = assert!(super::LAST_BUCKET_START_MINUTES + 30 <= super::UNIT_TIME_LIMIT_MINUTES);
}

// Root ADR-0624 A1 (W109g): the 시도 list's two heads, pinned through the run's list, are the code
// list and the code change table, both edges of every land lane.
#[tokio::test]
async fn the_sido_list_s_tables_are_on_every_land_lane_s_list() -> anyhow::Result<()> {
    let asked = crate::shared_read_parts::each_job_reads_inside_its_list(
        "remote_lakehouse_job/silver_refresh/land.rs",
        |catalog| async move { land::sido_heads(&catalog).await.map(drop) },
    )
    .await?;
    assert_eq!(
        asked,
        ["silver.legal_dong_code", "silver.legal_dong_code_change"]
    );
    Ok(())
}
