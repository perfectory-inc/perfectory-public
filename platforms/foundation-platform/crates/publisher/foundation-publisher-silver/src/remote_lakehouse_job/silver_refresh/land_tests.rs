//! The VWorld land lanes: release selection from the ledger's ZIP members,
//! the table's own record, the contracts and what a changed run starts. Fixtures are synthetic:
//! region codes 97–99, object keys and dates that name no real file.
use crate::legal_dong_code_change_stage::PairInForce;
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

const LAND_LANES: [&str; 13] = [
    "land-characteristic",
    "land-forest-ledger",
    "land-individual-price",
    "land-ownership",
    "land-right-registration",
    "land-transfer-history",
    "land-use-plan",
    "land-use-zone-area",
    "land-use-zone-code",
    "real-estate-broker-office",
    "real-estate-broker-member",
    "juso-road-address",
    "juso-related-lot",
];

fn rule() -> LandRule {
    LandRule {
        source: PRICE.to_owned(),
        changes_source: None,
        member_name: r"^AL_D151_(?P<region>[0-9]{2})_(?P<vintage>[0-9]{8})\.csv$".to_owned(),
        completeness: Completeness::Sido,
        reads_every_member: false,
        listed_regions: Vec::new(),
        snapshot_label: "vworldkr-land-individual-price".to_owned(),
        handoff_prefix: format!("work/{PRICE}"),
        handoff_suffix: ".parquet".to_owned(),
    }
}

fn zone_rule() -> LandRule {
    LandRule {
        source: ZONE.to_owned(),
        changes_source: None,
        member_name: r"^LART_LMISZONE\.csv$".to_owned(),
        completeness: Completeness::National,
        reads_every_member: false,
        listed_regions: Vec::new(),
        snapshot_label: "vworldkr-land-use-zone-code".to_owned(),
        handoff_prefix: format!("work/{ZONE}"),
        handoff_suffix: ".parquet".to_owned(),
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
fn a_national_zip_of_a_file_a_sido_is_one_object_of_the_month_it_is_titled_by() -> anyhow::Result<()>
{
    const JUSO: &str = "jusogokr__road_address_korean_full";
    let day = |month, day| NaiveDate::from_ymd_opt(2099, month, day);
    assert_eq!(land::month_of("209911_가상 전체분.zip"), day(11, 30));
    assert_eq!(land::month_of("209912"), day(12, 31));
    for title in [
        "20991130_가상.zip",
        "209913_가상.zip",
        "가상_209911.zip",
        "",
    ] {
        assert_eq!(land::month_of(title), None, "{title}");
    }
    let both = vec![
        "rnaddrkor_ga.txt".to_owned(),
        "rnaddrkor_na.txt".to_owned(),
        "jibun_rnaddrkor_ga.txt".to_owned(),
        "jibun_rnaddrkor_na.txt".to_owned(),
    ];
    for (lane, handoff) in [
        ("juso-road-address", "address"),
        ("juso-related-lot", "related_lot"),
    ] {
        let contract = Lane::named(lane).contract()?;
        let rule = contract.land.as_ref().context("a land rule")?;
        let export = crate::land_use_silver_export::export_command(&contract.export)
            .context("a land export")?;
        let measured = [MeasuredObject {
            object: LedgerObject {
                slug: JUSO.to_owned(),
                object_key: format!("bronze/source={JUSO}/full.zip"),
                snapshot_date: day(11, 30).context("valid day")?,
                provider_updated_at: None,
                size_bytes: 2048,
                checksum_sha256: "c".repeat(64),
            },
            reading: Reading::Zip(both.clone()),
        }];
        let candidates = land::candidates(rule, &measured, |name| export.converts_member(name))?;
        assert!(candidates.refused.is_empty(), "{:?}", candidates.refused);
        let release = land::select(rule, &candidates.found, None)?;
        assert_eq!(release.vintage, "20991130");
        assert_eq!(
            rule.handoff_key(&release.vintage, &release.objects[0].1)?,
            format!("work/{JUSO}_{handoff}/20991130/full.parquet")
        );
        // An export that reads the one member there may be refuses two still.
        let one = LandRule {
            reads_every_member: false,
            ..rule.clone()
        };
        let candidates = land::candidates(&one, &measured, |name| export.converts_member(name))?;
        assert_eq!((candidates.found.len(), candidates.refused.len()), (0, 1));
    }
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
    // What the run leaves out: that vintage, and of the files its export refuses the ones filed after the release's own.
    let filed = |day| anyhow::Ok(ledger(PRICE, "SYNTHETIC-04", day, None)?.snapshot_date);
    let refused = [
        (filed(1)?, "filed with them".to_owned()),
        (filed(2)?, "filed after them".to_owned()),
    ];
    assert_eq!(
        land::left_out(&release, &refused),
        ["20990301 regions=97", "filed after them"]
    );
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

/// A 시도-level row of `silver.legal_dong_code_change`: kind, old, new, effective day, source.
fn pair_row(kind: &str, old: &str, new: &str, effective: &str, source: &str) -> [String; 5] {
    [
        kind.to_owned(),
        format!("{old}00000000"),
        format!("{new}00000000"),
        effective.to_owned(),
        source.to_owned(),
    ]
}

/// The pairs in force of `rows`, read as the lane reads them (the shared rule over a table).
fn pairs_in_force(rows: &[[String; 5]]) -> anyhow::Result<Vec<PairInForce>> {
    let connection = duckdb::Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR);",
    )?;
    for [kind, old, new, effective, source] in rows {
        connection.execute(
            "INSERT INTO changes VALUES (?, ?, ?, 'sido', ?, ?)",
            duckdb::params![kind, old, new, effective, source],
        )?;
    }
    crate::legal_dong_code_change_stage::read_pairs_in_force(&connection, "changes", "TRUE")
}

#[test]
fn a_harvest_under_merged_codes_is_a_release_when_the_recorded_pairs_carry_it() -> anyhow::Result<()>
{
    // 2026-11-03: VWorld's 토지소유정보 harvest of 2026-10-25 still filed 광주 and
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
    let calendar = merger()?.with_pairs(&pairs_in_force(&pairs)?);
    let release = land::select(&rule(), &candidates.found, Some(&calendar))?;
    assert_eq!(release.vintage, "20990801");
    assert_eq!(regions(&release), ["97", "98", "99"]);
    assert!(release.skipped_incomplete.is_empty());
    let held = |codes: &[&'static str]| codes.iter().copied().collect::<BTreeSet<&str>>();
    // A pair a supersession withdrew carries nothing; a steward's pair stays.
    let withdrawn = merger()?.with_pairs(&pairs_in_force(&[
        pair_row("pair", "98", "96", "20990601", "derived"),
        pair_row("supersession", "98", "96", "20990601", "derived"),
        pair_row("pair", "99", "96", "20990601", "steward:someone"),
        pair_row("supersession", "99", "96", "20990601", "derived"),
    ])?);
    assert_eq!(
        withdrawn.carried(&held(&["97", "98", "99"]), "20990801"),
        None
    );
    assert!(withdrawn
        .carried(&held(&["97", "99"]), "20990801")
        .is_some());
    // A pair not yet in effect on the harvest's day carries nothing.
    let late = merger()?.with_pairs(&pairs_in_force(&[pair_row(
        "pair", "98", "96", "20991001", "derived",
    )])?);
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
    // VWorld filed its 토지소유정보 harvest of 2026-10-25 under
    // the ended 29 and 46 (updated 10-27), and on 11-18 again under 12. The vintage held 12 under its
    // own code and carried onto, so every run from 12-04 skipped it and served the 2025-08-31 one.
    let pairs = [
        pair_row("pair", "98", "96", "20990601", "derived"),
        pair_row("pair", "99", "96", "20990601", "derived"),
    ];
    let calendar = merger()?.with_pairs(&pairs_in_force(&pairs)?);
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
    assert!(candidates.refused[0].1.contains("SYNTHETIC-02"));
    assert!(candidates.refused[1].1.contains("no date"));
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
        land::decide(&newest, &all, &ingested, None, false),
        Decision::Unchanged("already_loaded")
    );
    // Half of the release recorded is a run that stopped: it is loaded again (and resumes).
    let half: BTreeSet<String> = [key("SYNTHETIC-03")].into();
    assert_eq!(
        land::decide(&newest, &all, &half, None, false),
        Decision::ExportAndLoad
    );
    // An older release in the table is replaced.
    let older: BTreeSet<String> = [key("SYNTHETIC-01"), key("SYNTHETIC-02")].into();
    assert_eq!(
        land::decide(&newest, &all, &older, None, false),
        Decision::ExportAndLoad
    );
    // A newer release in the table is never replaced by an older one.
    let previous = land::select(
        &rule(),
        &candidates_of(&measured[..2])?,
        Some(&sido(&["97", "98"])?),
    )?;
    assert_eq!(
        land::decide(&previous, &all, &half, None, false),
        Decision::Unchanged("newer_release_loaded")
    );
    let line = outcome_line(
        Lane::named("land-individual-price"),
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
        land::decide(&releases[0], &all, &newer, None, false),
        Decision::Unchanged("newer_release_loaded")
    );
    // A table whose releases speak for a year each does: the load orders those of one year.
    assert_eq!(
        land::decide(&releases[0], &all, &newer, None, true),
        Decision::ExportAndLoad
    );
    // The run that names it sets it under the newer one, unless some code version loaded it before.
    let named: BTreeSet<String> = ["20990101".to_owned()].into();
    let decide = |ingested: &BTreeSet<String>, rebuild: Option<&str>, named: &BTreeSet<String>| {
        land::decide_named(&releases[0], &all, ingested, rebuild, false, named)
    };
    let older = Decision::Unchanged("newer_release_loaded");
    assert_eq!(decide(&newer, None, &named), Decision::SetUnder);
    assert_eq!(decide(&newer, None, &BTreeSet::new()), older);
    let mut both = newer.clone();
    both.extend(releases[0].object_keys());
    let code = "1".repeat(64);
    assert_eq!(decide(&both, Some(&code), &named), older);
    assert!(land::is_changes("synthetic:20990101n20990105n00005"));
    assert!(!land::is_changes("synthetic-land:20990101"));
    assert!(!land::is_changes(
        "silver-refresh-building-209904-0123456789abcdef"
    ));
    // An empty (rebuilt) table takes the oldest first.
    assert_eq!(
        land::decide(&releases[0], &all, &BTreeSet::new(), None, false),
        Decision::ExportAndLoad
    );
    Ok(())
}

/// An old year is filed under the 시도 of the day it was put up: it is whole when it holds exactly those.
#[test]
fn an_old_vintage_covers_the_sido_of_the_day_the_provider_put_it_up() -> anyhow::Result<()> {
    let calendar = SidoCalendar::from_snapshot_rows(&[
        code_row("2099-12-01", "97", "존재", "19800101", ""),
        code_row("2099-12-01", "98", "존재", "20120701", ""),
    ])?;
    let chosen = |measured: &[MeasuredObject]| -> anyhow::Result<Vec<String>> {
        let releases = land::select_all(&rule(), &candidates_of(measured)?, Some(&calendar))?;
        Ok(releases
            .into_iter()
            .map(|release| release.vintage)
            .collect())
    };
    let both = [
        price("SYNTHETIC-01", "97", "19901231", Some(3))?,
        price("SYNTHETIC-02", "98", "19901231", Some(4))?,
    ];
    assert_eq!(chosen(&both)?, ["19901231"]);
    // Without a day for each, or with a 시도 of that day missing beside one of the vintage's own, it is not told.
    assert!(chosen(&[
        price("SYNTHETIC-01", "97", "19901231", Some(3))?,
        price("SYNTHETIC-02", "98", "19901231", None)?,
    ])
    .is_err());
    assert!(chosen(&[price("SYNTHETIC-02", "98", "19901231", Some(4))?]).is_err());
    Ok(())
}

// ---- the contracts -------------------------------------------------------------------------

#[test]
fn every_land_contract_is_a_land_lane_of_its_export() -> anyhow::Result<()> {
    let mut prefixes = std::collections::BTreeSet::new();
    for lane in LAND_LANES.map(Lane::named) {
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
        // Its own prefix under its source: the two broker lanes share one source, and one prefix
        // has one writer.
        assert!(
            rule.handoff_prefix == format!("work/{}", rule.source)
                || rule
                    .handoff_prefix
                    .starts_with(&format!("work/{}_", rule.source)),
            "{}",
            lane.id()
        );
        assert!(
            prefixes.insert(rule.handoff_prefix.clone()),
            "{}",
            lane.id()
        );
        assert_eq!(
            rule.snapshot_label,
            rule.source.replace("__", "-").replace('_', "-")
        );
        // The source the contract says took another's place is the one the lane reads.
        let changed = lakehouse_domain::ChangedSource::of(contract.table);
        assert!(
            changed.is_none_or(|changed| changed.to == rule.snapshot_label),
            "{}",
            lane.id()
        );
    }
    Ok(())
}

/// For each lane, a synthetic member it loads and siblings in its prefix it must not.
fn members(lane: Lane) -> (&'static str, &'static [&'static str]) {
    match lane.id() {
        "land-characteristic" => ("AL_D195_97_20991231.csv", &["AL_D194_97110_20991231.shp"]),
        "land-forest-ledger" => ("AL_D003_97_20991231.csv", &["CH_D003_97_20991231.csv"]),
        "land-individual-price" => ("AL_D151_97_20991231.csv", &["AL_D150_97_20991231.dbf"]),
        "land-ownership" => (
            "AL_D401_97_20991231.csv",
            &["AL_D161_97_20991231.csv", "AL_D400_97_20991231.dbf"],
        ),
        "land-right-registration" => ("AL_D006_97_20991231.csv", &["CH_D006_97_20991231.csv"]),
        "land-transfer-history" => ("AL_D157_97_20991231.csv", &["CH_D157_97_20991231.csv"]),
        "land-use-plan" => ("AL_D155_97_20991231.csv", &["AL_D154_97_20991231.shp"]),
        "land-use-zone-area" => (
            "AL_D054_00_20991231.shp",
            &["AL_D054_00_20991231.dbf", "AL_D054_00_20991231(2).shp"],
        ),
        "juso-road-address" => (
            "rnaddrkor_ga.txt",
            &["jibun_rnaddrkor_ga.txt", "rnaddrkor_.txt"],
        ),
        "juso-related-lot" => ("jibun_rnaddrkor_ga.txt", &["rnaddrkor_ga.txt"]),
        "real-estate-broker-office" => (
            "AL_D171_00_20991231.csv",
            &["AL_D172_00_20991231.csv", "AL_D170_00_20991231.shp"],
        ),
        "real-estate-broker-member" => (
            "AL_D172_00_20991231.csv",
            &["AL_D171_00_20991231.csv", "AL_D170_00_20991231.shp"],
        ),
        _ => ("LART_LMISZONE.csv", &["[Content_Types].xml"]),
    }
}

#[test]
fn every_land_rule_reads_what_its_export_converts_and_nothing_beside_it() -> anyhow::Result<()> {
    for lane in LAND_LANES.map(Lane::named) {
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
            assert!(rule.reads_every_member || lane == Lane::named("land-use-zone-code"));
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
            Lane::named("land-use-plan"),
            Box::new(|v| v["selected_vintage"] = "20991231".into()),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["objects"] = serde_json::json!([])),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["granularity_counts"] = serde_json::json!({"sido": 17})),
        ),
        (
            Lane::named("land-use-zone-code"),
            Box::new(|v| v["objects"] = serde_json::json!([])),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["silver_refresh"]["selected_vintage"] = "20991231".into()),
        ),
        // another table than the export writes
        (
            Lane::named("land-use-plan"),
            Box::new(|v| {
                v["silver_refresh"]["export"] = "export-land-individual-price-silver-handoff".into()
            }),
        ),
        // a rule that cannot say the region or the vintage, or is not anchored
        (
            Lane::named("land-use-plan"),
            Box::new(|v| {
                v["silver_refresh"]["member_name"] = r"^AL_D155_[0-9]{2}_[0-9]{8}\.csv$".into()
            }),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| {
                v["silver_refresh"]["member_name"] =
                    r"AL_D155_(?P<region>[0-9]{2})_(?P<vintage>[0-9]{8})".into()
            }),
        ),
        (
            Lane::named("land-use-zone-code"),
            Box::new(|v| {
                v["silver_refresh"]["member_name"] = r"^(?P<region>LART)_LMISZONE\.csv$".into()
            }),
        ),
        // completeness that is not 시도 from the code list or national 1: a hand-written 시도
        // count (17 stopped being true on 2026-07-01) or another list of regions
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["silver_refresh"]["completeness"]["count"] = 17.into()),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["silver_refresh"]["completeness"]["count"] = 16.into()),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| {
                v["silver_refresh"]["completeness"]["regions_from"] =
                    "silver.administrative_boundary".into()
            }),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| {
                if let Some(block) = v["silver_refresh"]["completeness"].as_object_mut() {
                    block.remove("regions_from");
                }
            }),
        ),
        (
            Lane::named("land-use-zone-code"),
            Box::new(|v| v["silver_refresh"]["completeness"]["count"] = 2.into()),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| {
                v["silver_refresh"]["completeness"]["load_granularity"] = "sigungu".into()
            }),
        ),
        // a national file of a member a 시도 whose 시도 nothing would hold it to
        (
            Lane::named("juso-road-address"),
            Box::new(|v| {
                if let Some(block) = v["silver_refresh"]["completeness"].as_object_mut() {
                    block.remove("regions_from");
                }
            }),
        ),
        // hub fields, or another provider's source
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["silver_refresh"]["roles"] = serde_json::json!({"source": PRICE})),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["silver_refresh"]["source"] = "hubgokr__building_register_main".into()),
        ),
        // a handoff in a format its export does not write (gzip JSON Lines until W138)
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["handoff_suffix"] = ".jsonl.gz".into()),
        ),
        (
            Lane::named("land-use-plan"),
            Box::new(|v| v["handoff_prefix"] = "bronze/elsewhere".into()),
        ),
    ];
    for (lane, edit) in refused {
        let text = planted(lane, edit)?;
        assert!(LaneContract::parse(lane, &text).is_err(), "accepted {text}");
    }
    // The unedited contracts parse, so each refusal above is its planted break.
    for lane in [
        Lane::named("land-use-plan"),
        Lane::named("land-use-zone-code"),
    ] {
        LaneContract::parse(lane, &planted(lane, |_| {})?)?;
    }
    // A hub lane may not carry land fields.
    let text = planted(Lane::named("building-register-titles"), |v| {
        v["silver_refresh"]["source"] = PRICE.into()
    })?;
    assert!(LaneContract::parse(Lane::named("building-register-titles"), &text).is_err());
    Ok(())
}

// ---- what a changed run starts -------------------------------------------------------------

#[test]
fn each_object_is_exported_to_its_own_handoff_under_the_release_id() -> anyhow::Result<()> {
    let contract = Lane::named("land-individual-price").contract()?;
    let rule = contract.land.clone().context("a land rule")?;
    let object = ledger(PRICE, "SYNTHETIC-01", 1, None)?;
    let handoff = rule.handoff_key("20991231", &object)?;
    assert_eq!(
        handoff,
        format!("work/{PRICE}/20991231/SYNTHETIC-01.parquet")
    );
    // V-World names a region's ZIP the same in every vintage: another edition's handoff is elsewhere.
    assert_ne!(rule.handoff_key("20991130", &object)?, handoff);
    assert!(rule.handoff_key("../x", &object).is_err());
    // Nor does one code version's export find, or its commit load, what another's left.
    let under = |version: &str| -> anyhow::Result<String> {
        let rule = contract
            .clone()
            .under(version)
            .land
            .context("a land rule")?;
        rule.handoff_key("20991231", &object)
    };
    assert_eq!(
        under("1")?,
        format!("work/{PRICE}/code_version=1/20991231/SYNTHETIC-01.parquet")
    );
    assert_ne!(under("1")?, under("2")?);
    let ExportKind::Land { env_prefix } = contract.kind else {
        anyhow::bail!("a land kind");
    };
    let env: std::collections::BTreeMap<String, String> = land::export_environment(
        env_prefix,
        ("INPUT_OBJECT_KEY", object.object_key.clone()),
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
fn an_export_of_years_of_daily_changes_is_told_them_in_a_file_it_reads_back() -> anyhow::Result<()>
{
    let files: Vec<LedgerObject> = (0..3000)
        .map(|day| LedgerObject {
            slug: "jusogokr__road_address_korean".to_owned(),
            object_key: format!(
                "bronze/source=jusogokr__road_address_korean/{day:05}--sha256-{}.zip",
                "c".repeat(64)
            ),
            snapshot_date: NaiveDate::default(),
            provider_updated_at: None,
            size_bytes: 1,
            checksum_sha256: "c".repeat(64),
        })
        .collect();
    let work = std::env::temp_dir().join(format!("change-list-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&work)?;
    let (name, list) = land::change_list(&work, &files)?;
    let read = crate::silver_handoff_io::listed_objects(Path::new(&list));
    std::fs::remove_dir_all(&work)?;
    assert_eq!(name, "CHANGE_LIST_PATH");
    // Linux starts no program with an environment variable of 128 KiB.
    assert!(list.len() < 4096);
    let keys = files
        .iter()
        .map(|file| crate::silver_handoff_io::InputSource::R2Object(file.object_key.clone()));
    assert_eq!(read?, keys.collect::<Vec<_>>());
    Ok(())
}

#[test]
fn the_daily_changes_a_table_lacks_are_read_in_order_through_any_day_not_before_one_it_holds(
) -> anyhow::Result<()> {
    let file = |day: u32| -> anyhow::Result<LedgerObject> {
        Ok(LedgerObject {
            slug: "jusogokr__road_address_korean".to_owned(),
            object_key: format!("bronze/source=jusogokr__road_address_korean/{day:02}.zip"),
            snapshot_date: NaiveDate::from_ymd_opt(2099, 12, day).context("valid day")?,
            provider_updated_at: None,
            size_bytes: 1,
            checksum_sha256: "c".repeat(64),
        })
    };
    // Landed in any order; the first is more than two weeks before the vintage, which holds it.
    let mut files = [5, 1, 3, 2]
        .into_iter()
        .map(file)
        .collect::<anyhow::Result<Vec<_>>>()?;
    files[0].snapshot_date = NaiveDate::from_ymd_opt(2099, 11, 16).context("valid day")?;
    let on = |vintage: &str, held: &[usize]| -> anyhow::Result<Vec<_>> {
        let ingested = held
            .iter()
            .map(|index| format!("{}#20991201", files[*index].object_key))
            .collect();
        Ok(
            land::change_releases(vintage, &files, &ingested, None, false)?
                .iter()
                .map(|release| {
                    let day = |file: &LedgerObject| file.snapshot_date.format("%d").to_string();
                    (
                        release.vintage.clone(),
                        release.objects.iter().map(|(_, file)| day(file)).collect(),
                        release.changes.iter().map(day).collect(),
                    )
                })
                .collect::<Vec<(String, Vec<String>, Vec<String>)>>(),
        )
    };
    let read = |held: &[usize]| on("20991201", held);
    let days = |days: &[&str]| days.iter().map(|day| (*day).to_owned()).collect::<Vec<_>>();
    let release = |vintage: &str, lacks: &[&str], reads: &[&str]| {
        (vintage.to_owned(), days(lacks), days(reads))
    };
    assert_eq!(
        read(&[])?,
        [
            release("20991201n20991201n00001", &["01"], &["01"]),
            release("20991201n20991202n00002", &["01", "02"], &["01", "02"]),
            release(
                "20991201n20991203n00003",
                &["01", "02", "03"],
                &["01", "02", "03"]
            ),
        ]
    );
    // Day 2 landed after day 3 was loaded: day 3 is read again after it, and only day 2 is newly recorded.
    assert_eq!(
        read(&[1, 2])?,
        [release("20991201n20991203n00003", &["02"], &["02", "03"])]
    );
    assert!(read(&[1, 2, 3])?.is_empty());
    // The next vintage, loaded over them, is after every one of their names, and their days are laid on it again.
    assert_eq!(
        on("20991202", &[1, 2, 3])?.last(),
        Some(&release(
            "20991202n20991203n00003",
            &["01", "02", "03"],
            &["01", "02", "03"]
        ))
    );
    assert!(read(&[])?
        .iter()
        .all(|(name, ..)| name.as_str() < "20991202"));
    Ok(())
}

/// The days from before the month are read once, whichever month they were read under, and in one release with the first
/// of the month's own.
#[test]
fn the_days_before_the_month_are_read_once() -> anyhow::Result<()> {
    let mut days = (1..=4)
        .map(|day| ledger("jusogokr__road_address_korean", &day.to_string(), day, None))
        .collect::<anyhow::Result<Vec<_>>>()?;
    days[0].snapshot_date = NaiveDate::from_ymd_opt(2098, 1, 1).context("valid day")?;
    days[1].snapshot_date = NaiveDate::from_ymd_opt(2098, 1, 2).context("valid day")?;
    let read = |ingested: &[String],
                rebuild: Option<&str>|
     -> anyhow::Result<Vec<(String, usize, usize)>> {
        let ingested = ingested.iter().cloned().collect();
        Ok(
            land::change_releases("20991201", &days, &ingested, rebuild, true)?
                .into_iter()
                .map(|release| {
                    (
                        release.vintage,
                        release.objects.len(),
                        release.changes.len(),
                    )
                })
                .collect(),
        )
    };
    let named = |name: &str, lacks: usize, reads: usize| (name.to_owned(), lacks, reads);
    assert_eq!(
        read(&[], None)?,
        [
            named("20991201n20980102n00002", 2, 2),
            named("20991201n20991203n00003", 3, 3),
            named("20991201n20991204n00004", 4, 4),
        ]
    );
    let earlier: Vec<String> = days[..2]
        .iter()
        .map(|day| format!("{}#20991101", day.object_key))
        .collect();
    assert_eq!(
        read(&earlier, None)?[0],
        named("20991201n20991203n00003", 1, 1)
    );
    // Under new code they are read again.
    assert_eq!(
        read(&earlier, Some("v2"))?[0],
        named("20991201n20980102n00002", 2, 2)
    );
    Ok(())
}

/// A national file of every 시도 is named by its month, and its days of changes after it, however many files they are.
#[test]
fn the_months_national_file_and_its_days_are_named_in_order() -> anyhow::Result<()> {
    let contract = Lane::named("juso-road-address").contract()?;
    let rule = contract.land.as_ref().context("a land rule")?;
    let slug = rule.changes_source.as_deref().context("daily changes")?;
    let days = [
        ledger(slug, "ffff", 1, None)?,
        ledger(slug, "0000", 2, None)?,
    ];
    let releases = land::change_releases("20991130", &days, &BTreeSet::new(), None, false)?;
    let newest = releases.last().context("a release of both days")?;
    assert_eq!(newest.objects.len(), 2);
    let named = newest.source_snapshot_id(rule)?;
    let label = &rule.snapshot_label;
    assert_eq!(named, format!("{label}:20991130n20991202n00002"));
    let month = land::LandRelease {
        vintage: "20991130".to_owned(),
        objects: vec![(
            "national".to_owned(),
            ledger(&rule.source, "ffff", 9, None)?,
        )],
        skipped_incomplete: Vec::new(),
        superseded: Vec::new(),
        changes: Vec::new(),
    };
    assert!(month.source_snapshot_id(rule)? < named);
    assert!(named < format!("{label}:20991231"));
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
fn a_land_run_takes_the_step_dagster_names() -> anyhow::Result<()> {
    // W144: the editions are Dagster's partitions; no run picks a step or an edition by itself.
    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl FnMut(&str) -> Option<String> {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }
    assert_eq!(
        super::land_step(&mut env(&[(
            "FOUNDATION_PLATFORM_SILVER_REFRESH_STEP",
            "editions"
        )]))?,
        super::LandStep::Editions
    );
    assert_eq!(
        super::land_step(&mut env(&[
            ("FOUNDATION_PLATFORM_SILVER_REFRESH_STEP", "export"),
            ("FOUNDATION_PLATFORM_SILVER_REFRESH_EDITION", "20990101"),
        ]))?,
        super::LandStep::Export("20990101".to_owned())
    );
    assert_eq!(
        super::land_step(&mut env(&[
            ("FOUNDATION_PLATFORM_SILVER_REFRESH_STEP", "commit"),
            (
                "FOUNDATION_PLATFORM_SILVER_REFRESH_EXPORTED",
                r#"{"20990101": {"rows": 7, "rejected_row_reasons": {"pnu_length_17": 2},
                    "unread_values": {"area_m2": {"written": 9, "unread": 1}}}, "20990201": {"rows": null}}"#
            ),
        ]))?,
        super::LandStep::Commit(
            [
                (
                    "20990101".to_owned(),
                    super::Exported {
                        rows: Some(7),
                        rejected_row_reasons: [("pnu_length_17".to_owned(), 2)].into(),
                        unread_values: [(
                            "area_m2".to_owned(),
                            Cells {
                                written: 9,
                                unread: 1
                            }
                        )]
                        .into()
                    }
                ),
                ("20990201".to_owned(), super::Exported::default())
            ]
            .into()
        )
    );
    // No step, an export without its edition, or a commit without its exports: refused, never guessed.
    assert!(super::land_step(&mut env(&[])).is_err());
    assert!(super::land_step(&mut env(&[(
        "FOUNDATION_PLATFORM_SILVER_REFRESH_STEP",
        "export"
    )]))
    .is_err());
    assert!(super::land_step(&mut env(&[(
        "FOUNDATION_PLATFORM_SILVER_REFRESH_STEP",
        "commit"
    )]))
    .is_err());
    Ok(())
}

#[test]
fn the_editions_line_changes_only_while_the_table_lacks_an_edition() {
    let lane = Lane::named(LAND_LANES[0]);
    let owed = super::editions_line(lane, &["20990101", "20990201"]);
    assert!(owed.contains(" outcome=changed ") && owed.ends_with(" editions=20990101,20990201"));
    let none = super::editions_line(lane, &[]);
    assert!(none.contains(" outcome=unchanged ") && none.ends_with(" editions=-"));
}

#[test]
fn every_land_lane_on_aws_runs_by_edition() -> anyhow::Result<()> {
    // W144: a land lane runs the step Dagster names (land_step refuses none), so an AWS lane of a land contract
    // without `editions` would run no step, and one of another contract with it would be asked for steps it lacks.
    // Read at run time, not compiled in: the AWS contract changes often and is no input of this crate's build.
    let platform: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/aws-platform.contract.json"),
    )?)?;
    let lanes = platform["collect"]["lanes"]
        .as_object()
        .context("the contract lists its lanes")?;
    let mut land = 0;
    for (id, lane) in lanes {
        let Some(name) = lane["environment"]["LANE"].as_str() else {
            continue;
        };
        if lane["command"] != "run-silver-refresh" || name == super::FAMILY_INSTANCE {
            continue;
        }
        let by_land = Lane::parse(name)?.contract()?.land.is_some();
        assert_eq!(
            lane["editions"].as_bool().unwrap_or(false),
            by_land,
            "{id}: editions must be true exactly for a land lane"
        );
        land += usize::from(by_land);
    }
    assert!(land > 0, "the contract runs no land lane");
    Ok(())
}

// ---- a lane that appends a release's changes --------------------------------

#[test]
fn the_land_lanes_never_compare_their_key_or_load_columns() -> anyhow::Result<()> {
    for lane in LAND_LANES.map(Lane::named) {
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
            Lane::named("land-transfer-history"),
            compare(serde_json::json!(["pnu"])),
        ),
        (
            Lane::named("land-transfer-history"),
            compare(serde_json::json!(["no_such_column"])),
        ),
        (
            Lane::named("land-transfer-history"),
            compare(serde_json::json!([])),
        ),
        // the key, on another lane, and a compare with no bucket width
        (
            Lane::named("land-use-plan"),
            compare(serde_json::json!(["pnu"])),
        ),
        (
            Lane::named("building-register-titles"),
            compare(serde_json::json!(["pnu"])),
        ),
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
        let expected = (lane == Lane::named("land-use-zone-area"))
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
        let text = planted(Lane::named("land-use-zone-area"), tolerance(edit))?;
        assert!(
            LaneContract::parse(Lane::named("land-use-zone-area"), &text).is_err(),
            "accepted {text}"
        );
    }
    let at_most_one = planted(
        Lane::named("land-use-zone-area"),
        tolerance(|t| t["metres"] = 1.0.into()),
    )?;
    assert_eq!(
        LaneContract::parse(Lane::named("land-use-zone-area"), &at_most_one)?
            .compare_geometry_tolerance,
        Some("geometry_wkb,geometry_checksum_sha256,1".to_owned())
    );
    Ok(())
}

#[test]
fn a_sido_lane_compares_by_the_pnus_sido_and_a_national_lane_in_one_piece() -> anyhow::Result<()> {
    // A 시도 lane's buckets are the 시도, the first two digits of its PNU or its 도로명관리번호.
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
                assert!(
                    matches!(
                        latest.key.first(),
                        Some(&("pnu" | "road_address_management_no"))
                    ),
                    "{}",
                    lane.id()
                );
                2
            }
            // The country in one file, whose key still opens with its 시도 (the 도로명주소 lanes).
            Completeness::National => match latest.key.first() {
                Some(&"road_address_management_no") => 2,
                _ => 0,
            },
            // The layer code, `D032`: each layer is compared and committed alone.
            // A one-file national lane keyed by the 시군구 that registered the row compares its 시도,
            // the code's first two digits (the 부동산중개업 lanes).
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
    // The deadline is counted against the run's own limit.
    const _: () = assert!(super::LAST_BUCKET_START_MINUTES + 30 <= super::UNIT_TIME_LIMIT_MINUTES);
}

// The 시도 list's two heads, pinned through the run's list, are the code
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
