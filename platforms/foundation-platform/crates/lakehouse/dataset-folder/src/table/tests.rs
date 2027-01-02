use super::*;

/// A table of a file a 시도 whose daily changes are laid on it, and one of a national file of one name.
const CHANGED: &str = "title: t\nrow: r\nabsent: []\ncovers: {since: s, file: day, every: e}\nkey: [pnu, seq]\nsort: [pnu, \
    seq]\nrules: [pnu_not_null, seq_not_null]\nstamps: vworld_release\nreads:\n  full: {bronze: vworldkr__a, delimited: \
    \"|\", member: \"AL_D1_{region}_{vintage}.csv\"}\n  changes: {bronze: vworldkr__a, member: \
    \"CH_D1_{region}_{vintage}.csv\"}\ngone_when: closed = '1'\nnamed_by: [seq]\ncolumns:\n  pnu: {from: 고유번호, meaning: \
    m}\n  seq: {from: 순번, type: long, meaning: m, required: true}\n  closed: {from: [폐쇄, 폐쇄여부], meaning: m}\n  \
    source_row_count: {type: int}\nunused:\n  1: 지번\nrun: {called: a_lane, changes_within_hours: 9}\n";
const CODES: &str = "title: t\nrow: r\nabsent: []\ncovers: {since: s, file: day, every: e}\nkey: [code]\nsort: [code]\nrules: \
    [code_not_null]\nversions:\n  latest: {newest_first: [ingested_at_utc]}\nstamps: vworld_release\nreads:\n  file: \
    {bronze: vworldkr__c, member: CODES.csv}\ncolumns:\n  code: {from: CODE, meaning: m, required: true}\nrun: \
    {compared_by: 0}\n";
/// A table of a building file.
const BUILDING: &str = "title: t\nrow: r\nabsent: []\ncovers: {since: s, file: whole, every: e}\nkey: [mgmt_key]\nstamps: \
    hub_release\nreads:\n  file: {bronze: hubgokr__a, member: a.txt}\ncolumns:\n  mgmt_key: {from: 0, meaning: m}\n  \
    sigungu_cd: {from: 1, meaning: m}\n  bjdong_cd: {from: 2, meaning: m}\n  san_gubun: {from: 3, meaning: m}\n  bonbeon: \
    {from: 4, meaning: m}\n  bubeon: {from: 5, meaning: m}\nrun: {changes_within_hours: 9}\n";

/// [`BUILDING`], whose lines name another lot.
fn another_lot() -> String {
    let parts = [
        "b_sigungu_cd",
        "b_bjdong_cd",
        "b_san_gubun",
        "b_bonbeon",
        "b_bubeon",
    ];
    let at = |(at, name)| format!("  {name}: {{from: {}, meaning: m}}\n", at + 6);
    let columns = parts.iter().enumerate().map(at).collect::<String>();
    let lot = format!("  b_pnu: {{lot: [{}], meaning: m}}\n", parts.join(", "));
    BUILDING.replace("run: {", &format!("{columns}{lot}run: {{"))
}

/// [`BUILDING`], whose lines do not say whether their lot is a mountain's.
fn without_a_lot() -> String {
    let unsaid = BUILDING.replace("  san_gubun: {from: 3, meaning: m}\n", "");
    let unsaid = unsaid.replace("run: {", "unused: {3: m}\nrun: {");
    unsaid.replace(
        "{from: 0, meaning: m}",
        "{from: 0, meaning: m, parcel_of: silver.a_register.its_key}",
    )
}

/// [`BUILDING`], of files of a month each.
fn by_month() -> String {
    let said = BUILDING.replace("member: a.txt", "member: 'a_{YYYYMM}.txt'");
    let said = said.replace("key: [mgmt_key]", "key: [use_ym, mgmt_key]");
    said.replace(
        "run: {",
        "  use_ym: {from: 6, meaning: m}\nrun: {compared_within: use_ym, ",
    )
}

/// What a folder makes: what the refresh reads of its lane, what a code version counts, and its two constants.
fn made(definition: &str) -> anyhow::Result<(Value, Value, String, String)> {
    let definition = Definition::read(definition)?;
    let table = Table::of("silver/a_table", &definition)?;
    Ok((
        table.source_document(),
        table.source().context("a lane")?,
        table.constant(),
        table.lane_constant(),
    ))
}

#[test]
fn the_daily_changes_of_a_source_are_said_beside_its_full_files() -> anyhow::Result<()> {
    let (document, source, constant, lane) = made(CHANGED)?;
    let refresh = &document["silver_refresh"];
    assert_eq!(refresh["lane"], "a-lane");
    assert_eq!(refresh["export"], "export-a-lane-silver-handoff");
    assert_eq!(refresh["changes_source"], "vworldkr__a");
    assert_eq!(document["csv_delimiter"], "|");
    assert_eq!(document["handoff_prefix"], "work/vworldkr__a_lane");
    assert_eq!(
        source["header"],
        json!({"고유번호": "pnu", "지번": null, "순번": "seq", "폐쇄": "closed"})
    );
    assert_eq!(
        source["changes"],
        json!({"member_prefix": "CH_D1_", "renamed": {"폐쇄": "폐쇄여부"}, "ended_when": "closed = '1'", "named_by": ["seq"]})
    );
    for said in [
        r#"("pnu", "string", true)"#,
        r#"("seq", "long", true)"#,
        r#"("closed", "string", false)"#,
        "::<3, 8>",
        r##"Some("#")"##,
        r#"&["pnu_not_null", "seq_not_null"]"#,
    ] {
        assert!(constant.contains(said), "{said}\n{constant}");
    }
    assert!(
        lane.contains(r#"renamed: Some(("폐쇄", "폐쇄여부"))"#),
        "{lane}"
    );
    Ok(())
}

#[test]
fn a_national_file_of_one_name_is_newest_by_its_load() -> anyhow::Result<()> {
    let (document, source, constant, lane) = made(CODES)?;
    let refresh = &document["silver_refresh"];
    assert_eq!(refresh["member_name"], "^CODES\\.csv$");
    assert_eq!(
        refresh["completeness"],
        json!({"load_granularity": "national", "count": 1})
    );
    assert_eq!(refresh["compare"], json!({"bucket_prefix_length": 0}));
    assert!(document.get("csv_delimiter").is_none() && source.get("changes").is_none());
    assert!(
        constant.contains(r#"&["ingested_at_utc"]"#) && constant.contains("None,"),
        "{constant}"
    );
    assert!(lane.contains("changes: None"), "{lane}");
    Ok(())
}

#[test]
fn a_building_file_says_its_order_its_name_and_its_parts_as_a_land_file_does() -> anyhow::Result<()>
{
    let (document, _, constant, _) = made(BUILDING)?;
    assert!(constant.contains(r#"&["pnu", "mgmt_key"]"#), "{constant}");
    let refresh = &document["silver_refresh"];
    assert_eq!(refresh["lane"], "a-table");
    assert_eq!(refresh["compare"], json!({"bucket_prefix_length": 2}));

    let said = BUILDING
        .replace("stamps:", "sort: [pnu, bonbeon, mgmt_key]\nstamps:")
        .replace("run: {", "run: {called: a_lane, compared_by: 3, ");
    let (document, _, constant, _) = made(&said)?;
    assert!(
        constant.contains(r#"&["pnu", "bonbeon", "mgmt_key"]"#),
        "{constant}"
    );
    let refresh = &document["silver_refresh"];
    assert_eq!(refresh["lane"], "a-lane");
    assert_eq!(refresh["export"], "export-a-lane-silver-handoff");
    assert_eq!(refresh["compare"], json!({"bucket_prefix_length": 3}));
    Ok(())
}

#[test]
fn a_building_file_says_that_its_values_hold_line_breaks() -> anyhow::Result<()> {
    let (document, _, _, _) = made(BUILDING)?;
    assert!(document.get("joins_broken_lines").is_none());
    let (document, source, _, _) =
        made(&BUILDING.replace("member: a.txt", "member: a.txt, joins_broken_lines: true"))?;
    assert_eq!(document["joins_broken_lines"], true);
    assert_eq!(source["document"], document);
    Ok(())
}

#[test]
fn a_building_file_says_the_other_lot_of_a_line() -> anyhow::Result<()> {
    let (document, _, constant, _) = made(&another_lot())?;
    assert_eq!(
        document["extra_pnus"],
        json!({"b_pnu": {"sigungu_cd": "b_sigungu_cd", "bjdong_cd": "b_bjdong_cd", "san_gubun": "b_san_gubun",
                         "bonbeon": "b_bonbeon", "bubeon": "b_bubeon"}})
    );
    assert!(document["columns"].get("b_pnu").is_none());
    assert!(constant.contains(r#"["pnu", "b_pnu"]"#), "{constant}");
    assert!(constant.contains("::<11, 2, 20>"), "{constant}");
    Ok(())
}

#[test]
fn a_building_file_without_a_whole_lot_says_whose_row_has_its_parcel() -> anyhow::Result<()> {
    let (document, _, constant, _) = made(&without_a_lot())?;
    assert_eq!(
        document["parcel_link"],
        json!({"column": "mgmt_key", "register": "silver.a_register", "register_column": "its_key"})
    );
    assert!(!constant.contains("pnu"), "{constant}");
    assert!(constant.contains(r#"&["mgmt_key"]"#), "{constant}");
    Ok(())
}

#[test]
fn a_file_of_a_month_is_a_release_compared_within_its_month() -> anyhow::Result<()> {
    let (document, _, _, _) = made(&by_month())?;
    let refresh = &document["silver_refresh"];
    assert_eq!(refresh["release_unit"], "object");
    assert_eq!(
        refresh["compare"],
        json!({"bucket_prefix_length": 6, "bucket_scope": "release"})
    );
    Ok(())
}

#[test]
fn a_building_file_that_says_its_lots_or_its_month_wrong_is_refused() {
    let (lot, link, month) = (another_lot(), without_a_lot(), by_month());
    for (of, said, instead) in [
        (&lot, "b_bonbeon, b_bubeon]", "b_bonbeon, b_other]"),
        (&lot, "b_bonbeon, b_bubeon]", "b_bonbeon, b_bonbeon]"),
        (&lot, "], meaning: m}", "]}"),
        (&lot, "  b_pnu: {lot", "  pnu: {lot"),
        (&lot, "b_bubeon], meaning", "b_bubeon], from: 11, meaning"),
        (&lot, "key: [mgmt_key]", "key: [mgmt_key, b_pnu]"),
        // A file that names a whole lot needs no register to find its parcel by, and one that names none has no other way.
        (
            &lot,
            "{from: 0, meaning: m}",
            "{from: 0, meaning: m, parcel_of: silver.a_register.its_key}",
        ),
        (&link, ", parcel_of: silver.a_register.its_key", ""),
        (&link, "silver.a_register.its_key", "a_register.its_key"),
        (
            &link,
            "sigungu_cd: {from: 1, meaning: m}",
            "sigungu_cd: {from: 1, meaning: m, parcel_of: silver.a_register.b}",
        ),
        (&month, "compared_within: use_ym, ", ""),
        (
            &month,
            "compared_within: use_ym, ",
            "compared_within: mgmt_key, ",
        ),
        (
            &month,
            "compared_within: use_ym, ",
            "compared_within: use_ym, compared_by: 2, ",
        ),
    ] {
        assert!(of.contains(said), "{said}");
        assert!(made(of).is_ok(), "{of}");
        assert!(made(&of.replace(said, instead)).is_err(), "{instead}");
    }
    // None of them is of a file of V-World's.
    for said in [
        "lot: [a, b, c, d, e]",
        "parcel_of: silver.a_register.its_key",
    ] {
        let codes = CODES.replacen("{from: ", &format!("{{{said}, from: "), 1);
        assert_ne!(codes, CODES);
        assert!(made(&codes).is_err(), "{said}");
    }
}

/// A table two releases in a row close a key of says what its last row says when one is enough; one whose releases are
/// no whole table, have no order of their own or leave a row without its key cannot.
#[test]
fn a_release_closes_a_key_by_two_where_the_folder_says_when_one_is_enough() -> anyhow::Result<()> {
    let of = CODES.replace(
        "versions:\n  latest: {newest_first: [ingested_at_utc]}\n",
        "",
    );
    let of = of.replace(
        "member: CODES.csv}",
        "member: 'C_{region}_{vintage}.csv', regions: ['00']}",
    );
    let of = of.replace("{compared_by: 0}", "{changes_within_hours: 9}");
    let twice = of.replace("run:", "closed_at_once_when: code = 'x'\nrun:");
    let compare = |of: &str| -> anyhow::Result<serde_json::Value> {
        Ok(made(of)?.0["silver_refresh"]["compare"].clone())
    };
    assert!(compare(&of)?["closed_at_once_when"].is_null());
    assert_eq!(compare(&twice)?["closed_at_once_when"], "code = 'x'");
    for (said, instead) in [
        ("code = 'x'", "' '"),
        (", required: true", ""),
        (
            "run:",
            "versions:\n  latest: {newest_first: [ingested_at_utc]}\nrun:",
        ),
        (
            "changes_within_hours: 9",
            "changes_within_hours: 9, compared_within: code",
        ),
    ] {
        assert!(
            made(&of.replace(said, instead)).is_ok() || said == "code = 'x'",
            "{instead}"
        );
        assert!(twice.contains(said), "{said}");
        assert!(made(&twice.replace(said, instead)).is_err(), "{instead}");
    }
    assert!(made(&CHANGED.replace("run:", "closed_at_once_when: closed = '1'\nrun:")).is_err());
    assert!(made(&BUILDING.replace("run:", "closed_at_once_when: mgmt_key = '1'\nrun:")).is_err());
    Ok(())
}

#[test]
fn a_folder_that_says_what_no_such_file_has_is_refused() {
    for (of, said, instead) in [
        (CHANGED, "named_by: [seq]", "named_by: [other]"),
        (
            CHANGED,
            "bronze: vworldkr__a, member",
            "bronze: vworldkr__b, member",
        ),
        (
            CHANGED,
            "source_row_count: {type: int}",
            "source_row_count: {type: int, from: 수}",
        ),
        (CHANGED, "sort: [pnu, seq]", "sort: [pnu, other]"),
        (
            CHANGED,
            "changes_within_hours: 9",
            "changes_within_hours: 9, compared_within: closed",
        ),
        (
            CHANGED,
            "called: a_lane, changes_within_hours: 9",
            "called: a_lane",
        ),
        (CODES, "rules: [code_not_null]\n", ""),
        (BUILDING, "stamps:", "sort: [pnu, other]\nstamps:"),
        (BUILDING, "run: {", "run: {compared_within: mgmt_key, "),
        (
            CODES,
            "member: CODES.csv",
            "member: CODES.csv, regions: ['00']",
        ),
        (
            CODES,
            "member: CODES.csv",
            "member: CODES.csv, joins_broken_lines: true",
        ),
        (
            CODES,
            "member: CODES.csv",
            "member: 'CODES_{region}_{vintage}.csv'",
        ),
        (
            CODES,
            "run: {compared_by: 0}",
            "named_by: [code]\nrun: {compared_by: 0}",
        ),
        (
            CODES,
            "{newest_first: [ingested_at_utc]}",
            "{newest_first: [code]}",
        ),
    ] {
        assert!(of.contains(said), "{said}");
        assert!(made(of).is_ok(), "{of}");
        assert!(made(&of.replace(said, instead)).is_err(), "{instead}");
    }
}
