use super::*;

const A_TABLE: &str = "title: t\nrow: r\nabsent: []\ncovers: {since: s, file: whole, every: e}\nkey: [mgmt_key]\nstamps: \
    hub_release\nreads:\n  file: {bronze: hubgokr__a, member: a.txt}\ncolumns:\n  mgmt_key: {from: 0, meaning: m}\n  \
    sigungu_cd: {from: 1, meaning: m}\n  bjdong_cd: {from: 2, meaning: m}\n  san_gubun: {from: 3, meaning: m}\n  bonbeon: \
    {from: 4, meaning: m}\n  bubeon: {from: 5, meaning: m}\n";
const SEVERAL: &str =
    "run:\n  changes_within_hours: 9\n  tables:\n    silver.a: {}\n    silver.b: {called: b_old, \
    compared_by: 0}\n";

fn folders_of(said: &[(&str, &str)]) -> anyhow::Result<Vec<Folder>> {
    said.iter()
        .map(|(place, text)| {
            Ok(Folder {
                place: (*place).to_owned(),
                text: (*text).to_owned(),
                definition: Definition::read(text)?,
                sql: String::new(),
                files: BTreeSet::new(),
            })
        })
        .collect()
}

fn written(said: &[(&str, &str)]) -> anyhow::Result<(Value, String)> {
    let folders = folders_of(said)?;
    Ok((document(&folders)?, rust(&folders, &BTreeSet::new())?))
}

#[test]
fn one_run_loads_the_tables_it_names() -> anyhow::Result<()> {
    let (said, constants) = written(&[
        ("silver/a", A_TABLE),
        ("silver/b", A_TABLE),
        ("silver/the_run", SEVERAL),
    ])?;
    let lanes = said["lanes"].as_object().context("lanes")?;
    assert_eq!(lanes.keys().collect::<Vec<_>>(), ["silver_refresh_the_run"]);
    let lane = &lanes["silver_refresh_the_run"];
    assert_eq!(lane["environment"]["LANE"], "the-run");
    assert_eq!(lane["selects_tables"], true);
    let folders = &said["folders"];
    assert_eq!(
        folders["silver/the_run"]["lane"],
        json!({"job": "silver_refresh_the_run"})
    );
    assert!(folders["silver/the_run"].get("table").is_none());
    let b = &folders["silver/b"];
    assert!(b.get("lane").is_none());
    assert_eq!(b["run_by"]["job"], "silver_refresh_the_run");
    assert_eq!(b["run_by"]["export"], "export-b-old-silver-handoff");
    let refresh = &b["source"]["document"]["silver_refresh"];
    assert_eq!(refresh["lane"], "b-old");
    assert_eq!(refresh["table"], "silver.b");
    assert_eq!(refresh["compare"], json!({"bucket_prefix_length": 0}));
    let a = &folders["silver/a"]["source"]["document"]["silver_refresh"];
    assert_eq!(a["compare"], json!({"bucket_prefix_length": 2}));
    assert_eq!(constants.matches(r#"run_by: Some("the-run")"#).count(), 2);
    Ok(())
}

#[test]
fn a_table_of_a_source_s_file_is_loaded_by_one_run() {
    let own = format!("{A_TABLE}run: {{changes_within_hours: 9}}\n");
    let by_month = A_TABLE
        .replace("member: a.txt", "member: 'a_{YYYYMM}.txt'")
        .replace("key: [mgmt_key]", "key: [sigungu_cd, mgmt_key]");
    let meaning = "title: t\n";
    let whole = [
        ("silver/a", A_TABLE),
        ("silver/b", A_TABLE),
        ("silver/the_run", SEVERAL),
    ];
    assert!(written(&whole).is_ok());
    for (why, said) in [
        (
            "no run names b",
            vec![("silver/a", A_TABLE), ("silver/b", A_TABLE)],
        ),
        (
            "no folder makes b",
            vec![("silver/a", A_TABLE), ("silver/the_run", SEVERAL)],
        ),
        (
            "b has a run of its own",
            vec![
                ("silver/a", A_TABLE),
                ("silver/b", &own),
                ("silver/the_run", SEVERAL),
            ],
        ),
        (
            "b has a file a month",
            vec![
                ("silver/a", A_TABLE),
                ("silver/b", &by_month),
                ("silver/the_run", SEVERAL),
            ],
        ),
        (
            "another run names them",
            [&whole[..], &[("silver/z_run", SEVERAL)]].concat(),
        ),
        (
            "its place names no run",
            vec![whole[0], whole[1], ("gold/the_run", SEVERAL)],
        ),
    ] {
        assert!(written(&said).is_err(), "{why}");
    }
    for (why, text) in [
        ("it says what a table does", format!("{meaning}{SEVERAL}")),
        (
            "it says how a table is compared",
            SEVERAL.replace("  tables", "  compared_by: 0\n  tables"),
        ),
        (
            "it says no hours",
            SEVERAL.replace("  changes_within_hours: 9\n", ""),
        ),
        (
            "it names a table twice",
            format!("{SEVERAL}    silver.a: {{}}\n"),
        ),
        (
            "it names none",
            "run: {changes_within_hours: 9, tables: {}}\n".to_owned(),
        ),
    ] {
        assert!(Definition::read(&text).is_err(), "{why}");
    }
}

#[test]
fn a_table_born_empty_says_why_in_its_folder() -> anyhow::Result<()> {
    let of = |asset: Value| {
        born_empty_of(&json!({"assets": [asset, {"id": "silver-b", "type": "silver_table"}]}))
    };
    let why = "nothing is in it until somebody asks";
    let said = of(json!({"id": "silver-a-b", "type": "silver_table", "born_empty": why}))?;
    assert_eq!(said, ["silver.a_b"]);
    for refused in [
        json!({"id": "silver-a", "type": "silver_table", "born_empty": " "}),
        json!({"id": "silver-a", "type": "silver_table", "born_empty": true}),
        json!({"id": "gold-a", "type": "silver_table", "born_empty": why}),
        json!({"id": "a-store", "type": "serving_surface", "born_empty": why}),
    ] {
        assert!(of(refused.clone()).is_err(), "{refused}");
    }
    assert!(born_empty_of(&json!({"assets": []}))?.is_empty());
    let written = rust(&[], &BTreeSet::from(["silver.a_b".to_owned()]))?;
    assert!(written.contains(r#"TableName::new("silver.a_b")"#));
    Ok(())
}
