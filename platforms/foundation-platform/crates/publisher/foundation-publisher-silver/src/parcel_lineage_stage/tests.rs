//! The derivation's rows under rules v3 (root ADR-0645 §3), on one synthetic group.
//!
//! `fixtures/inputs.json` is a synthetic group (every PNU under sido `99`, 시군구 `999`): both
//! editions' parcels, code change rows, relation lines and `VWorld` 30527 records that reach every
//! rule and every way a source makes no link: a 동 renamed in the window; a pair by 지번 sets and a
//! steward's pair, not read; an official pair before the window that carries the lots the provider
//! left under the old code; two 동 paired into one, each holding the same lot number; a pair a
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
    derivation_run_id, in_sido, stage_group, LineageGroup, LineagePins, StagedLineage,
    LINEAGE_TABLE, RULES_VERSION,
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
    let staged = stage_group(&stage, &shape()?, &group, PINS, derived_at()?)?;

    let expected = ROWS.lines().collect::<Vec<_>>();
    assert_eq!(staged.rows, u64::try_from(expected.len())?);
    assert_eq!(staged.derivation_run_id, derivation_run_id(&group, PINS)?);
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
             AND to_snapshot_id = 'synthetic__parcel-209909' AND rules_version = '{RULES_VERSION}' \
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
        "not_linked",
        "unpaired",
    ] {
        assert_eq!(found[part], summary[part], "{part}");
    }
    Ok(())
}

/// The earliest pair's window opens at the start of the history (root ADR-0645 §3): the conversion
/// dated before the window links too, and the run is another one.
#[test]
fn the_earliest_pair_also_reads_the_links_dated_before_its_window() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, true)?;
    let staged = stage_group(&stage, &shape()?, &group, PINS, derived_at()?)?;
    let mut expected = ROWS.lines().map(str::to_owned).collect::<Vec<_>>();
    expected.push(
        "9999910100200300000|9999910100100700000|registration_conversion|1:1|2099-01-15|official|\
         history_text|산 30번에서 등록전환"
            .to_owned(),
    );
    expected.sort();
    assert_eq!(staged_lines(&stage, &staged)?, expected);
    let later = LineageGroup {
        from_start: false,
        ..group
    };
    assert_ne!(staged.derivation_run_id, derivation_run_id(&later, PINS)?);
    Ok(())
}

#[test]
fn the_run_id_is_the_digest_of_the_pins_and_rules() -> anyhow::Result<()> {
    // A production group's editions, dates, sido and pins. Rules v3 hashes the same text as v2 with
    // the relation lines in place of the land movement history and whether the window opens at the
    // start of the history.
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
        derivation_run_id(&group, pins)?,
        "parcel-lineage-688f366e072ebc3034da0678"
    );
    // The prefixes are a set: their order and repeats do not make another run.
    let renumbered = |from: &[&str]| LineageGroup {
        from_sido: from.iter().map(|&prefix| prefix.to_owned()).collect(),
        to_sido: vec!["12".to_owned()],
        ..group.clone()
    };
    assert_eq!(
        derivation_run_id(&renumbered(&["46", "29", "46"]), pins)?,
        derivation_run_id(&renumbered(&["29", "46"]), pins)?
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

// The relation lines are read through their contract's own current-rows query (root ADR-0564 §4),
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
