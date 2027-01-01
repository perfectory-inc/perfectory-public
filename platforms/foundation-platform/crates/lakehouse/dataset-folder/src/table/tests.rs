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
