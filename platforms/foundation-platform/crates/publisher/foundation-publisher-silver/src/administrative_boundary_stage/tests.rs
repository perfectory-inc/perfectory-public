use std::collections::{BTreeMap, BTreeSet};

use super::*;

fn change(old: &str, new: &str, level: &str) -> PairInForce {
    PairInForce {
        old_code: old.to_owned(),
        new_code: new.to_owned(),
        level: level.to_owned(),
        effective_date: String::new(),
        source: "derived:children".to_owned(),
    }
}

fn lots(counts: &[(&str, u64)]) -> BTreeMap<String, u64> {
    counts
        .iter()
        .map(|(code, n)| ((*code).to_owned(), *n))
        .collect()
}

fn codes(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|code| (*code).to_owned()).collect()
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

#[test]
fn the_id_is_the_v5_of_the_stable_key_the_registry_already_used() -> anyhow::Result<()> {
    let id = uuid::Uuid::parse_str(&administrative_unit_id("9999910100"))?;
    assert_eq!(
        id,
        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, b"scope:legal-dong:9999910100")
    );
    assert_eq!(id.get_version_num(), 5);
    Ok(())
}

#[test]
fn a_renumbered_dong_keeps_the_id_of_the_dong_it_came_from() -> anyhow::Result<()> {
    let previous = map(&[
        ("9999910100", &administrative_unit_id("9999910100")),
        ("9999910200", &administrative_unit_id("9999910200")),
    ]);
    let (ids, counts) = resolve_unit_ids(
        &codes(&["9999920100", "9999910200", "9999930100"]),
        &map(&[("9999920100", "9999910100")]),
        &previous,
        &[],
    )?;
    assert_eq!(ids["9999920100"], previous["9999910100"]);
    assert_eq!(ids["9999910200"], previous["9999910200"]);
    assert_eq!(ids["9999930100"], administrative_unit_id("9999930100"));
    assert_eq!(
        counts,
        IdCounts {
            kept: 1,
            inherited: 1,
            new: 1,
            collisions: 0,
            corrected: 0
        }
    );
    // A first round with a known predecessor takes the predecessor code's v5.
    let (first, _) = resolve_unit_ids(
        &codes(&["9999920100"]),
        &map(&[("9999920100", "9999910100")]),
        &BTreeMap::new(),
        &[],
    )?;
    assert_eq!(first["9999920100"], administrative_unit_id("9999910100"));
    Ok(())
}

#[test]
fn an_id_is_never_given_to_two_dongs() -> anyhow::Result<()> {
    let previous = map(&[("9999910100", &administrative_unit_id("9999910100"))]);
    let (ids, counts) = resolve_unit_ids(
        &codes(&["9999910100", "9999920100"]),
        &map(&[("9999920100", "9999910100")]),
        &previous,
        &[],
    )?;
    assert_ne!(ids["9999910100"], ids["9999920100"]);
    assert_eq!(
        ids["9999910100"], previous["9999910100"],
        "the continuing code keeps it"
    );
    assert_eq!(counts.collisions, 1);
    Ok(())
}

#[test]
fn an_id_a_superseded_pair_gave_to_the_wrong_dong_moves_to_the_dong_in_force() -> anyhow::Result<()>
{
    // Root ADR-0329 §3: the place's id went to 10300 through a pair official evidence later withdrew.
    let place = administrative_unit_id("9999910100");
    let previous = map(&[
        ("9999910300", &place),
        ("9999910500", &administrative_unit_id("9999910500")),
        ("9999910200", &administrative_unit_id("9999910200")),
    ]);
    let round = codes(&["9999910200", "9999910300", "9999910500"]);
    let predecessors = map(&[("9999910500", "9999910100")]);
    let corrected = [("9999910300".to_owned(), "9999910500".to_owned())];
    let (ids, counts) = resolve_unit_ids(&round, &predecessors, &previous, &corrected)?;
    assert_eq!(ids["9999910500"], place);
    assert_eq!(ids["9999910300"], administrative_unit_id("9999910300"));
    assert_eq!(ids["9999910200"], previous["9999910200"]);
    assert_eq!(
        counts,
        IdCounts {
            kept: 1,
            inherited: 0,
            new: 1,
            collisions: 0,
            corrected: 1
        }
    );
    let (unchanged, _) = resolve_unit_ids(&round, &predecessors, &previous, &[])?;
    assert_eq!(
        unchanged["9999910300"], place,
        "without the correction the wrong dong keeps it"
    );
    Ok(())
}

#[test]
fn merged_dongs_go_to_the_one_that_held_the_most_lots() {
    let rows = [
        change("9999910100", "9999930100", "eupmyeondong"),
        change("9999910200", "9999930100", "eupmyeondong"),
    ];
    let more = lots(&[("9999910100", 1), ("9999910200", 3)]);
    assert_eq!(
        dong_predecessors(&rows, &more),
        map(&[("9999930100", "9999910200")])
    );
    let even = lots(&[("9999910100", 1), ("9999910200", 1)]);
    assert_eq!(
        dong_predecessors(&rows, &even),
        map(&[("9999930100", "9999910100")]),
        "a tie to the smaller code"
    );
}

#[test]
fn merged_ri_roll_up_to_the_myeon_that_brought_the_most_lots() {
    let rows = [
        change("9999910121", "9999930121", "ri"),
        change("9999910221", "9999930122", "ri"),
    ];
    let before = lots(&[("9999910121", 1), ("9999910221", 2)]);
    assert_eq!(
        dong_predecessors(&rows, &before)
            .get("9999930100")
            .map(String::as_str),
        Some("9999910200")
    );
}

#[test]
fn a_split_dong_is_no_ones_predecessor_and_other_levels_are_not_listed() {
    let rows = [
        change("9999910100", "9999930100", "eupmyeondong"),
        change("9999910100", "9999940100", "eupmyeondong"),
        change("9999910200", "9999950100", "eupmyeondong"),
    ];
    let before = lots(&[("9999910100", 4), ("9999910200", 1)]);
    assert_eq!(
        dong_predecessors(&rows, &before),
        map(&[("9999950100", "9999910200")])
    );
    let others = [
        change("9999910121", "9999910121", "ri"),
        change("9999900000", "9999800000", "sigungu"),
    ];
    assert!(dong_predecessors(&others, &BTreeMap::new()).is_empty());
}

#[test]
fn a_superseded_pair_is_no_predecessor_and_its_id_correction_is_named() -> anyhow::Result<()> {
    // Read as the lane reads them: the pairs in force by the shared rule, the withdrawn pairs beside.
    let connection = duckdb::Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE changes AS SELECT * FROM (VALUES \
           ('pair', '9999910100', '9999910300', 'eupmyeondong', '', 'derived:code-go-kr:date+name:20990701'), \
           ('pair', '9999910100', '9999910500', 'eupmyeondong', '', 'official:parcel-history'), \
           ('supersession', '9999910100', '9999910300', 'eupmyeondong', '', 'official:parcel-history') \
         ) t(kind, old_code, new_code, level, effective_date, source);",
    )?;
    let pairs =
        crate::legal_dong_code_change_stage::read_pairs_in_force(&connection, "changes", "TRUE")?;
    let withdrawn = BTreeSet::from([("9999910100".to_owned(), "9999910300".to_owned())]);
    assert_eq!(
        dong_predecessors(&pairs, &lots(&[("9999910100", 1)])),
        map(&[("9999910500", "9999910100")])
    );
    assert_eq!(
        corrected_successors(&pairs, &withdrawn),
        [("9999910300".to_owned(), "9999910500".to_owned())]
    );
    assert_eq!(paired_old_codes(&pairs), codes(&["9999910100"]));
    Ok(())
}

#[test]
fn the_newest_round_is_read_from_the_members_one_zip_per_sido() -> anyhow::Result<()> {
    let zips = [
        (
            "b/30603-2.zip".to_owned(),
            vec![
                "LSMD_ADM_SECT_UMD_11_202609.shp".to_owned(),
                "x.dbf".to_owned(),
            ],
        ),
        (
            "b/30603-2--a.zip".to_owned(),
            vec!["dir/lsmd_adm_sect_umd_11_202611.SHP".to_owned()],
        ),
        (
            "b/30603-3--b.zip".to_owned(),
            vec!["LSMD_ADM_SECT_UMD_26_202611.shp".to_owned()],
        ),
        (
            "b/30603-1.xlsx".to_owned(),
            vec!["xl/workbook.xml".to_owned()],
        ),
    ];
    let round = newest_round(&zips)?.ok_or_else(|| anyhow::anyhow!("no round"))?;
    assert_eq!(round.round, "202611");
    assert_eq!(round.snapshot_id(), "vworldkr__boundary_emd-30603-202611");
    assert_eq!(
        round.files,
        map(&[("11", "b/30603-2--a.zip"), ("26", "b/30603-3--b.zip")])
    );
    let twice = [
        zips[1].clone(),
        (
            "b/other.zip".to_owned(),
            vec!["LSMD_ADM_SECT_UMD_11_202611.shp".to_owned()],
        ),
    ];
    assert!(
        newest_round(&twice).is_err(),
        "two ZIPs of one 시도 are not guessed between"
    );
    assert_eq!(newest_round(&zips[3..])?, None);
    Ok(())
}

fn feature(emd_cd: &str, emd_nm: &str, parent: &str) -> BoundaryFeature {
    BoundaryFeature {
        emd_cd: emd_cd.to_owned(),
        emd_nm: emd_nm.to_owned(),
        parent: parent.to_owned(),
        geometry: "{}".to_owned(),
    }
}

fn code_list() -> CodeList {
    [
        ("9900000000", "갑도", "존재"),
        ("9911000000", "갑도 을시", "존재"),
        ("9911010100", "갑도 을시 병동", "존재"),
        ("9911010200", "갑도 을시 정동", "폐지"),
        ("9800000000", "무도", "폐지"),
    ]
    .into_iter()
    .map(|(code, name, status)| (code.to_owned(), (name.to_owned(), status.to_owned())))
    .collect()
}

#[test]
fn a_round_merges_against_the_code_list_and_waits_for_a_missing_sido() -> anyhow::Result<()> {
    let features = BTreeMap::from([(
        "99".to_owned(),
        vec![
            feature("99110101", "병동", "99110"),
            feature("99110102", "정동", "99110"),
            feature("9911", "", "99110"),
        ],
    )]);
    let Merged::Complete { rows, excluded } = merge_round(&features, &code_list())? else {
        anyhow::bail!("the round covers every 시도 in force");
    };
    assert_eq!(rows.keys().collect::<Vec<_>>(), ["9911010100"]);
    assert_eq!(
        (
            rows["9911010100"].parent_code.as_str(),
            rows["9911010100"].parent_name.as_str()
        ),
        ("99110", "을시")
    );
    assert_eq!(
        excluded,
        BTreeMap::from([
            ("code not existing in the official list", 1),
            ("not a legal dong row (malformed code or name)", 1)
        ])
    );
    let mut list = code_list();
    list.insert(
        "9700000000".to_owned(),
        ("병도".to_owned(), "존재".to_owned()),
    );
    assert_eq!(
        merge_round(&features, &list)?,
        Merged::MissingSido(vec!["97".to_owned()])
    );
    let foreign = BTreeMap::from([("99".to_owned(), vec![feature("99110101", "병동", "99120")])]);
    let mut with_gu = code_list();
    with_gu.insert(
        "9912000000".to_owned(),
        ("갑도 무시".to_owned(), "존재".to_owned()),
    );
    assert!(
        merge_round(&foreign, &with_gu).is_err(),
        "a dong under another 시군구 is refused"
    );
    Ok(())
}
