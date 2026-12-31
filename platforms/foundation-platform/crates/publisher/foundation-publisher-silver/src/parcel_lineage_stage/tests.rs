//! The derivation's rows under rules v3, on one
//! synthetic group, with every link method in force.
//!
//! `fixtures/inputs.json` is a synthetic group (every PNU under sido `99`, 시군구 `999`): both
//! editions' parcels, code change rows, relation lines and `VWorld` 30527 records that reach every
//! rule and every way a source makes no link: a 동 renamed in the window and one a steward paired, both
//! told by their lots; a pair by 지번 sets, not read; an official pair before the window that carries the
//! lots the provider left under the old code; two 동 paired into one, alike to it by the one lot number
//! each holds; a pair a
//! supersession withdraws; a conversion both parcels' lines state, one only the new parcel's line
//! states, and one two new parcels claim; a number change one to one and one two parcels claim; an
//! unparsed line; a conversion dated before the window; a 30527 record that splits a lot; a 30527
//! record and a number change line that take one lot to two parcels; and a 동 merged into one that
//! lives on, both holding the same lot number (the surviving parcel stays its own, the merged lot
//! goes where 30527 renumbered it, and a number change line of the surviving 동 is read under its
//! own code). `fixtures/rows.txt` is the rows
//! reviewed for it, one line per row, sorted; `fixtures/summary.json` its reconciliation and counts.

use anyhow::Context;
use chrono::{DateTime, Utc};
use duckdb::params;
use foundation_publisher_core::lakehouse_data_commit::{TableField, TableShape};
use lakehouse_domain::industrial_complex_lakehouse_contracts;
use serde_json::Value;

use super::{
    derivation_run_id, in_sido, link_methods, parse_link_methods, rules_version, stage_group,
    LineageGroup, LineagePins, LinkMethod, MethodKind, StagedLineage, LINEAGE_TABLE,
};
use crate::duckdb_parquet_stage::DuckDbParquetStage;

const INPUTS: &str = include_str!("fixtures/inputs.json");
const ROWS: &str = include_str!("fixtures/rows.txt");
const SUMMARY: &str = include_str!("fixtures/summary.json");
const LINE: &str = "concat_ws('|', coalesce(predecessor_pnu, 'NULL'), successor_pnu, relation, \
     coalesce(cardinality, 'NULL'), coalesce(effective_date, 'NULL'), grade, evidence_kind, \
     coalesce(evidence_ref, 'NULL'))";
const PINS: LineagePins = LineagePins {
    boundaries: 11,
    code_changes: 12,
    relations: 13,
    number_changes: 14,
};

fn shape() -> anyhow::Result<TableShape> {
    let contract = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == LINEAGE_TABLE)
        .context("the lineage contract")?;
    Ok(TableShape {
        location: String::new(),
        fields: contract
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                Ok(TableField {
                    id: i32::try_from(index + 1)?,
                    name: column.name.to_owned(),
                    required: column.required,
                    element_id: None,
                })
            })
            .collect::<anyhow::Result<_>>()?,
    })
}

/// Every method `derive.sql` implements, in the contract's order: the fixture's rows do not change
/// when the contract turns one off.
fn all_methods() -> anyhow::Result<Vec<LinkMethod>> {
    parse_link_methods(&serde_json::json!({"link_methods": [
        {"method": "code_change_official", "kind": "official", "version": 1},
        {"method": "registration_conversion", "kind": "official", "version": 1},
        {"method": "jibun_change", "kind": "official", "version": 1},
        {"method": "parcel_number_change", "kind": "official", "version": 1},
        {"method": "code_change_by_lots", "kind": "inferred", "version": 1},
    ]}))
}

fn derived_at() -> anyhow::Result<DateTime<Utc>> {
    DateTime::from_timestamp(1_794_441_600, 0).context("2026-11-12T00:00:00Z")
}

fn text(row: &Value, name: &str) -> Option<String> {
    row[name].as_str().map(str::to_owned)
}

/// The fixture's group, and its inputs loaded as `inputs.sql` leaves them.
fn fixture(stage: &DuckDbParquetStage, from_start: bool) -> anyhow::Result<LineageGroup> {
    let inputs: Value = serde_json::from_str(INPUTS)?;
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE TABLE before_raw (pnu VARCHAR); CREATE TABLE after_raw (pnu VARCHAR); \
         CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR); \
         CREATE TABLE relation_lines (pnu VARCHAR, transfer_history_seq BIGINT, relation_kind VARCHAR, \
         related_pnu VARCHAR, parse_status VARCHAR, reason VARCHAR, moved_at VARCHAR); \
         CREATE TABLE number_changes (old_pnu VARCHAR, new_pnu VARCHAR, is_dong_level BOOLEAN, \
         reason_code VARCHAR, changed_on DATE, quarantine_reason VARCHAR)",
    )?;
    for (table, key) in [("before_raw", "before"), ("after_raw", "after")] {
        let mut insert = connection.prepare(&format!("INSERT INTO {table} VALUES (?)"))?;
        for pnu in inputs[key].as_array().context("a list of parcels")? {
            insert.execute(params![pnu.as_str().context("a parcel")?])?;
        }
    }
    let mut insert = connection.prepare("INSERT INTO code_changes VALUES (?, ?, ?, ?, ?, ?)")?;
    for row in inputs["code_changes"].as_array().context("code changes")? {
        insert.execute(params![
            text(row, "kind"),
            text(row, "old_code"),
            text(row, "new_code"),
            text(row, "level"),
            text(row, "effective_date"),
            text(row, "source"),
        ])?;
    }
    let mut insert =
        connection.prepare("INSERT INTO relation_lines VALUES (?, ?, ?, ?, ?, ?, ?)")?;
    for row in inputs["relation_lines"]
        .as_array()
        .context("relation lines")?
    {
        insert.execute(params![
            text(row, "pnu"),
            row["transfer_history_seq"].as_i64(),
            text(row, "relation_kind"),
            text(row, "related_pnu"),
            text(row, "parse_status"),
            text(row, "reason"),
            text(row, "moved_at"),
        ])?;
    }
    let mut insert =
        connection.prepare("INSERT INTO number_changes VALUES (?, ?, ?, ?, CAST(? AS DATE), ?)")?;
    for row in inputs["number_changes"]
        .as_array()
        .context("number changes")?
    {
        insert.execute(params![
            text(row, "old_pnu"),
            text(row, "new_pnu"),
            row["is_dong_level"].as_bool(),
            text(row, "reason_code"),
            text(row, "changed_on"),
            text(row, "quarantine_reason"),
        ])?;
    }
    Ok(LineageGroup {
        from_snapshot_id: "synthetic__parcel-209906".to_owned(),
        to_snapshot_id: "synthetic__parcel-209909".to_owned(),
        from_date: text(&inputs, "from_date").context("from_date")?,
        to_date: text(&inputs, "to_date").context("to_date")?,
        from_sido: vec!["99".to_owned()],
        to_sido: vec!["99".to_owned()],
        from_start,
    })
}

/// The staged file's rows, as `LINE` spells them, sorted.
fn staged_lines(stage: &DuckDbParquetStage, staged: &StagedLineage) -> anyhow::Result<Vec<String>> {
    let file = staged.file.as_ref().context("a staged file")?;
    let path = file
        .local_path
        .to_str()
        .context("UTF-8")?
        .replace('\\', "/");
    Ok(stage
        .connection()
        .prepare(&format!(
            "SELECT {LINE} FROM read_parquet('{path}') ORDER BY 1"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

#[test]
fn the_staged_rows_are_the_reviewed_rows_of_the_fixture() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, false)?;
    let methods = all_methods()?;
    let rules = rules_version(&methods);
    let staged = stage_group(&stage, &shape()?, &group, PINS, &methods, derived_at()?)?;

    let expected = ROWS.lines().collect::<Vec<_>>();
    assert_eq!(staged.rows, u64::try_from(expected.len())?);
    assert_eq!(
        staged.derivation_run_id,
        derivation_run_id(&group, PINS, &rules)?
    );
    let file = staged.file.as_ref().context("a staged file")?;
    assert_eq!(file.name, staged.derivation_run_id);
    assert_eq!(staged_lines(&stage, &staged)?, expected);
    // Every row names its editions, rules and run.
    let path = file
        .local_path
        .to_str()
        .context("UTF-8")?
        .replace('\\', "/");
    let named: i64 = stage.connection().query_row(
        &format!(
            "SELECT count(*) FROM read_parquet('{path}') WHERE from_snapshot_id = 'synthetic__parcel-209906' \
             AND to_snapshot_id = 'synthetic__parcel-209909' AND rules_version = '{rules}' \
             AND derivation_run_id = '{}'",
            staged.derivation_run_id
        ),
        [],
        |row| row.get(0),
    )?;
    assert_eq!(u64::try_from(named)?, staged.rows);

    let summary: Value = serde_json::from_str(SUMMARY)?;
    let found = serde_json::to_value(&staged.summary)?;
    for part in [
        "reconciliation",
        "links_by_relation",
        "links_by_method",
        "not_linked",
        "unpaired",
    ] {
        assert_eq!(found[part], summary[part], "{part}");
    }
    Ok(())
}

/// The earliest pair's window opens at the start of the history: the conversion
/// dated before the window links too, and the run is another one.
#[test]
fn the_earliest_pair_also_reads_the_links_dated_before_its_window() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, true)?;
    let methods = all_methods()?;
    let staged = stage_group(&stage, &shape()?, &group, PINS, &methods, derived_at()?)?;
    let mut expected = ROWS.lines().map(str::to_owned).collect::<Vec<_>>();
    expected.push(
        "9999910100200300000|9999910100100700000|registration_conversion|1:1|2099-01-15|official|\
         registration_conversion|산 30번에서 등록전환"
            .to_owned(),
    );
    expected.sort();
    assert_eq!(staged_lines(&stage, &staged)?, expected);
    let later = LineageGroup {
        from_start: false,
        ..group
    };
    assert_ne!(
        staged.derivation_run_id,
        derivation_run_id(&later, PINS, &rules_version(&methods))?
    );
    Ok(())
}

/// The provider draws a parcel under its old number for months after the record, so a record dated
/// before the window links when the two editions changed exactly its two numbers, and only then.
#[test]
fn a_record_from_before_the_window_links_when_only_now_its_numbers_changed() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, false)?;
    let pnu = |lot: u32, land: u32| format!("9999910100{land}{lot:04}0000");
    // (old lot, new lot, the editions that hold the old one, the ones that hold the new one, date)
    for (old, new, old_in, new_in, day) in [
        (401, 1401, "before", "after", "2099-02-03"),
        (402, 1402, "before after", "after", "2099-02-03"),
        (403, 1403, "before", "before after", "2099-02-03"),
        (404, 1404, "before", "after", "2099-09-01"),
        (405, 1405, "before", "after", "2099-02-03"),
        (405, 1406, "", "after", "2099-02-03"),
        (407, 1407, "before", "after", "2098-01-01"),
        (407, 1407, "", "", "2099-03-04"),
    ] {
        let (old, new) = (pnu(old, 2), pnu(new, 1));
        for (held, parcel) in [(old_in, &old), (new_in, &new)] {
            for edition in held.split_whitespace() {
                stage.connection().execute(
                    &format!("INSERT INTO {edition}_raw VALUES (?)"),
                    params![parcel],
                )?;
            }
        }
        for (parcel, kind, other) in [
            (&new, "registration_conversion_from", &old),
            (&old, "registration_conversion_to", &new),
        ] {
            stage.connection().execute(
                "INSERT INTO relation_lines VALUES (?, 9, ?, ?, 'parsed', ?, ?)",
                params![parcel, kind, other, format!("등록전환 {day}"), day],
            )?;
        }
    }
    let staged = stage_group(
        &stage,
        &shape()?,
        &group,
        PINS,
        &all_methods()?,
        derived_at()?,
    )?;
    let mut expected = ROWS.lines().map(str::to_owned).collect::<Vec<_>>();
    for (old, new, day) in [(401, 1401, "2099-02-03"), (407, 1407, "2099-03-04")] {
        expected.push(format!(
            "{}|{}|registration_conversion|1:1|{day}|official|registration_conversion|등록전환 {day}",
            pnu(old, 2),
            pnu(new, 1)
        ));
    }
    expected.sort();
    assert_eq!(staged_lines(&stage, &staged)?, expected);
    // The new number of 산30's record came while no edition held the old one, 402 still stands and
    // 1403 stood already.
    assert_eq!(
        staged.summary.not_linked["late_registration_conversion_at_one_end"],
        3
    );
    Ok(())
}

#[test]
fn the_run_id_is_the_digest_of_the_pins_and_rules() -> anyhow::Result<()> {
    // A production group's editions, dates, sido and pins. Rules v3 hashes the same text as v2 with
    // the relation lines in place of the land movement history, whether the window opens at the
    // start of the history, and the methods in force in the rules version.
    const RULES: &str = "parcel-lineage.v3+code_change_official.1,registration_conversion.1,\
                         jibun_change.1,parcel_number_change.1,code_change_by_name.1";
    let group = LineageGroup {
        from_snapshot_id: "vworldkr__parcel-202606".to_owned(),
        to_snapshot_id: "vworldkr__parcel-202609".to_owned(),
        from_date: "2026-06-01".to_owned(),
        to_date: "2026-09-01".to_owned(),
        from_sido: vec!["30".to_owned()],
        to_sido: vec!["30".to_owned()],
        from_start: false,
    };
    let pins = LineagePins {
        boundaries: 6_498_754_906_780_223_795,
        code_changes: 4_923_715_983_584_928_762,
        relations: 755_692_870_280_159_514,
        number_changes: 1_129_381_147_395_120_671,
    };
    assert_eq!(
        derivation_run_id(&group, pins, RULES)?,
        "parcel-lineage-69422868395afc152c8df3bf"
    );
    // The prefixes are a set: their order and repeats do not make another run.
    let renumbered = |from: &[&str]| LineageGroup {
        from_sido: from.iter().map(|&prefix| prefix.to_owned()).collect(),
        to_sido: vec!["12".to_owned()],
        ..group.clone()
    };
    assert_eq!(
        derivation_run_id(&renumbered(&["46", "29", "46"]), pins, RULES)?,
        derivation_run_id(&renumbered(&["29", "46"]), pins, RULES)?
    );
    Ok(())
}

#[test]
fn a_sido_predicate_is_a_range_per_prefix_and_refuses_anything_else() -> anyhow::Result<()> {
    assert_eq!(
        in_sido("pnu", &["46".to_owned(), "29".to_owned()])?,
        "((pnu >= '29' AND pnu < '29:' AND substr(pnu, 1, 2) = '29') OR \
         (pnu >= '46' AND pnu < '46:' AND substr(pnu, 1, 2) = '46'))"
    );
    for refused in [vec![], vec!["1".to_owned()], vec!["1' OR '1".to_owned()]] {
        assert!(in_sido("pnu", &refused).is_err(), "{refused:?}");
    }
    Ok(())
}

/// One line per relation line `derive.sql` reads, sorted.
fn relation_lines(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<Vec<String>> {
    let mut lines = stage
        .connection()
        .prepare(&format!(
            "SELECT concat_ws('|', pnu, transfer_history_seq, relation_kind, coalesce(related_pnu, 'NULL')) \
             FROM ({query})"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    lines.sort();
    Ok(lines)
}

// The relation lines are read through their contract's own current-rows query,
// never a copy of it: a key's newest build is current, and a key whose newest row is a removal marker
// has none.
#[test]
fn the_relation_read_is_its_contracts_current_rows_in_the_groups_sido() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let relations = &lakehouse_domain::SILVER_LAND_TRANSFER_RELATION;
    let removal = crate::silver_changes::removal_column(relations).context("a removal column")?;
    // A key two builds read (the later reads another reason), a key the later build removed, and a
    // key one build read. `to_timestamp`: the publisher's DuckDB has no ICU, so a TIMESTAMPTZ takes
    // no interval.
    crate::duckdb_parquet_stage::contract_table(
        stage.connection(),
        relations,
        "relation_versions",
        &format!(
            "SELECT pnu, transfer_history_seq, reason_code, relation_kind, related_pnu, parse_status, \
               'build-' || built AS source_record_id, 'synthetic' AS source_snapshot_id, \
               to_timestamp(4070908800 + built * 86400) AS ingested_at_utc, marker AS {removal} \
             FROM (VALUES \
               ('9999910100100010000', 1, '10', 'registration_conversion_from', '9999910100200010000', 'parsed', 0, NULL), \
               ('9999910100100010000', 1, '43', 'jibun_change_from', '9999910100100020000', 'parsed', 1, NULL), \
               ('9999910100100030000', 1, '43', 'jibun_change_from', '9999910100100040000', 'parsed', 0, NULL), \
               ('9999910100100030000', 1, '43', 'jibun_change_from', '9999910100100040000', 'parsed', 1, '{}'), \
               ('9999910100100050000', 2, '11', 'registration_conversion_to', '9999910100100060000', 'parsed', 0, NULL)) \
             v(pnu, transfer_history_seq, reason_code, relation_kind, related_pnu, parse_status, built, marker)",
            crate::silver_changes::REMOVED
        ),
    )?;
    // Another sido's group reads none of them.
    assert_eq!(
        relation_lines(
            &stage,
            &super::relation_rows(
                stage.connection(),
                "relation_versions",
                &in_sido("pnu", &["98".to_owned()])?
            )?
        )?,
        Vec::<String>::new()
    );
    assert_eq!(
        relation_lines(
            &stage,
            &super::relation_rows(
                stage.connection(),
                "relation_versions",
                &in_sido("pnu", &["99".to_owned()])?
            )?
        )?,
        [
            "9999910100100010000|1|jibun_change_from|9999910100100020000",
            "9999910100100050000|2|registration_conversion_to|9999910100100060000",
        ]
    );
    Ok(())
}

/// The contract puts in force methods `derive.sql` implements, each as the kind it is. A list that
/// names another method, declares an inference official, names one twice, has no version or is
/// empty is refused.
#[test]
fn the_contract_declares_known_methods_each_as_its_own_kind() -> anyhow::Result<()> {
    let methods = link_methods()?;
    assert!(!methods.is_empty());
    // The place lines move neither the lineage's methods nor its rules version.
    assert_eq!(
        rules_version(&methods),
        "parcel-lineage.v3+code_change_official.1,registration_conversion.2,jibun_change.2,\
         parcel_number_change.2,code_change_by_lots.1"
    );
    assert_eq!(
        all_methods()?
            .iter()
            .filter(|method| method.kind == MethodKind::Inferred)
            .map(|method| method.name.as_str())
            .collect::<Vec<_>>(),
        ["code_change_by_lots"]
    );
    for refused in [
        serde_json::json!({"link_methods": [{"method": "boundary_overlap", "kind": "inferred", "version": 1}]}),
        serde_json::json!({"link_methods": [{"method": "code_change_by_lots", "kind": "official", "version": 1}]}),
        serde_json::json!({"link_methods": [
            {"method": "jibun_change", "kind": "official", "version": 1},
            {"method": "jibun_change", "kind": "official", "version": 2},
        ]}),
        serde_json::json!({"link_methods": [{"method": "jibun_change", "kind": "official", "version": 0}]}),
        serde_json::json!({"link_methods": []}),
    ] {
        assert!(parse_link_methods(&refused).is_err(), "{refused}");
    }
    Ok(())
}

/// A method turned off (its line deleted) makes no link, and a line it would have read across a 동
/// pair is read as written. The rules are other ones: the schedule derives the group again and the
/// reader takes the new derivation.
#[test]
fn a_method_turned_off_makes_no_link_and_other_rules() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, false)?;
    let methods = all_methods()?
        .into_iter()
        .filter(|method| method.name != "code_change_by_lots")
        .collect::<Vec<_>>();
    let staged = stage_group(&stage, &shape()?, &group, PINS, &methods, derived_at()?)?;
    assert_eq!(
        staged_lines(&stage, &staged)?,
        [
            "9999910100100060000|9999910100100600000|jibun_change|1:1|2099-08-10|official|jibun_change|6에서 지번변경",
            "9999910100100090000|9999910100100900000|parcel_number_change|1:1|2099-07-20|official|parcel_number_change|12",
            "9999910100200270001|9999910100100500000|registration_conversion|1:1|2099-07-03|official|registration_conversion|산 27-1번에서 등록전환",
            "9999910200100080000|9999910200100800000|jibun_change|1:1|2099-07-15|official|jibun_change|8에서 지번변경",
            "9999920100100010000|9999930100100010000|parcel_number_change|1:1|2099-07-01|official|parcel_number_change|31",
            "9999920300100010000|9999930400100010000|code_change|1:1|2099-05-01|official|code_change_official|official:parcel-history",
            "9999920900100770000|9999910200107770000|parcel_number_change|1:1|2099-07-01|official|parcel_number_change|12",
            "9999930100200310000|9999930100100900000|registration_conversion|1:1|2099-08-05|official|registration_conversion|산 31번에서 등록전환",
        ]
    );
    assert_eq!(
        staged.summary.not_linked.get("dong_pair_without_method"),
        Some(&6)
    );
    let all = rules_version(&all_methods()?);
    assert_ne!(rules_version(&methods), all);
    assert_ne!(
        staged.derivation_run_id,
        derivation_run_id(&group, PINS, &all)?
    );
    Ok(())
}

/// Official first: an official link takes a parcel, at either end, from an
/// inferred one, and the summary counts the inferred links it overruled.
#[test]
fn an_official_link_overrules_an_inferred_one_at_either_end() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, false)?;
    // A 30527 record takes the renamed 동's lot 2 to the parcel the 동 pair gives its lot 3.
    stage.connection().execute_batch(
        "INSERT INTO number_changes VALUES \
         ('9999920100100020000', '9999930100100030000', false, '31', DATE '2099-07-01', NULL)",
    )?;
    let staged = stage_group(
        &stage,
        &shape()?,
        &group,
        PINS,
        &all_methods()?,
        derived_at()?,
    )?;
    let lines = staged_lines(&stage, &staged)?;
    assert!(lines.contains(
        &"9999920100100020000|9999930100100030000|parcel_number_change|1:1|2099-07-01|official|\
          parcel_number_change|31"
            .to_owned()
    ));
    for overruled in [
        "9999920100100020000|9999930100100020000",
        "9999920100100030000|",
    ] {
        assert!(
            !lines.iter().any(|line| line.starts_with(overruled)),
            "{overruled}"
        );
    }
    assert_eq!(
        staged
            .summary
            .not_linked
            .get("official_overruled_code_change_by_lots"),
        Some(&2)
    );
    Ok(())
}

/// A 동 renumbered in the window has the records of its whole past written under its new code. They
/// stand beside a lot's code change and take neither end of it, as does one written after it: lot 3 was
/// woodland once, and lot 2 took the number of lot 4, which the map still draws.
#[test]
fn a_record_of_a_lots_past_leaves_its_code_change_standing() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, true)?;
    stage.connection().execute_batch(
        "INSERT INTO relation_lines VALUES \
         ('9999930100100030000', 901, 'registration_conversion_from', '9999930100200050000', 'parsed', '산 5번에서 등록전환', '2079-01-15'), \
         ('9999930100200050000', 902, 'registration_conversion_to', '9999930100100030000', 'parsed', '3번으로 등록전환', '2079-01-15'), \
         ('9999930100100020000', 903, 'jibun_change_from', '9999930100100040000', 'parsed', '4에서 지번변경', '2099-08-20')",
    )?;
    let staged = stage_group(
        &stage,
        &shape()?,
        &group,
        PINS,
        &all_methods()?,
        derived_at()?,
    )?;
    let lines = staged_lines(&stage, &staged)?;
    for link in [
        "9999920100100020000|9999930100100020000|code_change",
        "9999920100100030000|9999930100100030000|code_change",
        "9999920100100040000|9999930100100040000|code_change",
        "9999930100200050000|9999930100100030000|registration_conversion",
        "9999920100100040000|9999930100100020000|jibun_change",
    ] {
        assert!(
            lines.iter().any(|line| line.starts_with(link)),
            "{link}: {lines:?}"
        );
    }
    Ok(())
}

/// Lots before and after a reform: the edition, the 동, and its first and last lot.
const REFORM: [(&str, u32, u32, u32); 17] = [
    ("before", 10100, 901, 901),
    ("after", 10100, 901, 901),
    // Renamed.
    ("before", 20100, 1, 10),
    ("after", 30100, 1, 10),
    // Split in two; both parts hold a lot 106.
    ("before", 20200, 101, 110),
    ("after", 30200, 101, 106),
    ("after", 30300, 106, 110),
    // Two of a size made one.
    ("before", 20400, 201, 210),
    ("before", 20500, 301, 310),
    ("after", 30400, 201, 210),
    ("after", 30400, 301, 310),
    // One that took in a small one.
    ("before", 20600, 401, 409),
    ("before", 20700, 501, 501),
    ("after", 30600, 401, 409),
    ("after", 30600, 501, 501),
    // Land made, and land nothing tells of.
    ("after", 30800, 601, 604),
    ("after", 30900, 701, 703),
];

/// Where the lots of a 동 new to the later edition came from, and which of them the registry waits for.
///
/// A 동 renamed, the two parts of one split and a 동 that took in another are linked by the lots they hold. One
/// made of two of a size is not, and waits until the records take its lots one by one. A 동 whose lots the
/// movement history says were made waits for nothing; one it says so of only a third of waits.
#[test]
fn a_new_dong_is_linked_by_its_lots_or_waits_for_a_record_of_where_they_came_from(
) -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, false)?;
    let connection = stage.connection();
    connection.execute_batch(
        "DELETE FROM before_raw; DELETE FROM after_raw; DELETE FROM code_changes; DELETE FROM relation_lines; \
         DELETE FROM number_changes; CREATE TABLE moves (pnu VARCHAR, parcel_history_seq VARCHAR, \
         reason_code VARCHAR, moved_at VARCHAR, legal_dong_name VARCHAR)",
    )?;
    let lots = |dong: u32, first: u32, last: u32| {
        format!("(SELECT '99999{dong}1' || lpad(lot::VARCHAR, 4, '0') || '0000' AS pnu FROM range({first}, {last} + 1) t(lot))")
    };
    for (edition, dong, first, last) in REFORM {
        connection.execute_batch(&format!(
            "INSERT INTO {edition}_raw SELECT pnu FROM {}",
            lots(dong, first, last)
        ))?;
    }
    let told = |dong: u32, first: u32, last: u32, code: &str, day: &str| {
        connection.execute_batch(&format!(
            "INSERT INTO moves SELECT pnu, '1', '{code}', '{day}', '가상리' FROM {}",
            lots(dong, first, last)
        ))
    };
    // The 동 pairs of the links, with how many lots each links, and the 동 the registry waits for.
    let answer = |run: i64| -> anyhow::Result<(Vec<String>, Vec<String>)> {
        let pins = LineagePins {
            boundaries: run,
            ..PINS
        };
        stage_group(
            &stage,
            &shape()?,
            &group,
            pins,
            &all_methods()?,
            derived_at()?,
        )?;
        let links = connection
            .prepare(
                "SELECT concat_ws('|', old, new, how, lots) FROM (SELECT substr(predecessor_pnu, 6, 5) AS old, \
                 substr(successor_pnu, 6, 5) AS new, evidence_kind AS how, count(*) AS lots FROM lineage_rows \
                 GROUP BY ALL) ORDER BY 1",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let unknown = crate::parcel_registry_stage::unknown_among(
            connection,
            "after_raw",
            "before_raw",
            "lineage_rows",
            |among| Ok(format!("SELECT * FROM moves WHERE {among}")),
        )?
        .into_iter()
        .map(|dong| {
            format!(
                "{}|{}|{}",
                dong.code,
                dong.name.unwrap_or_default(),
                dong.lots
            )
        })
        .collect();
        Ok((links, unknown))
    };

    told(30800, 601, 604, "01", "2099-07-10")?;
    // Made once, and renumbered since: from what, nothing says.
    told(30900, 701, 703, "01", "2050-01-01")?;
    told(30900, 701, 703, "52", "2099-07-01")?;
    let by_lots = [
        "20100|30100|code_change_by_lots|10",
        "20200|30200|code_change_by_lots|5",
        "20200|30300|code_change_by_lots|4",
        "20600|30600|code_change_by_lots|9",
    ];
    let (links, unknown) = answer(1)?;
    assert_eq!(links, by_lots);
    assert_eq!(unknown, ["9999930400||20", "9999930900|가상리|3"]);

    connection.execute_batch(
        "INSERT INTO number_changes SELECT pnu, '9999930400' || substr(pnu, 11), false, '31', DATE '2099-07-01', NULL \
         FROM before_raw WHERE substr(pnu, 6, 5) IN ('20400', '20500')",
    )?;
    told(30900, 701, 701, "47", "2099-07-20")?;
    let (links, unknown) = answer(2)?;
    assert_eq!(
        links,
        [
            &by_lots[..3],
            &[
                "20400|30400|parcel_number_change|10",
                "20500|30400|parcel_number_change|10"
            ],
            &by_lots[3..]
        ]
        .concat()
    );
    assert_eq!(unknown, ["9999930900|가상리|3"]);

    told(30900, 702, 702, "47", "2099-07-20")?;
    assert_eq!(answer(3)?.1, Vec::<String>::new());
    Ok(())
}
