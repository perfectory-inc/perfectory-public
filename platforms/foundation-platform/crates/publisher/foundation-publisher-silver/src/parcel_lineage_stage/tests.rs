//! The derivation's rows are the rows the Spark job's kernels derived (root ADR-0559 §3).
//!
//! `fixtures/inputs.json` is a synthetic group (every PNU under sido `99`): both editions' parcels,
//! code change rows and land movement history that reach each rule the schedule applies — a 동
//! renamed in the window, a pair a supersession withdraws and the official pair that replaces it,
//! a steward's pair, a split 동, a pair effective after the window, merge, split and conversion
//! texts (one with a lot the rule cannot use, one outside the window, one reported twice), and
//! jurisdiction transfers that area and category single out, tie, or cannot place.
//! `fixtures/spark_rows.txt` is what `parcel_lineage_to_silver.derive` and
//! `parcel_lineage.cardinality` returned for it before the job was removed, one line per row,
//! sorted; `fixtures/summary.json` its reconciliation and counts. The engine-equality verdict the
//! move was made on compared `derive.sql` with production's rows of sixteen groups; this keeps
//! the binary on those rules. The fixture predates the `VWorld` 30527 records (rules v2): its
//! number change table is empty, and the renumber test below holds what they add.

use anyhow::Context;
use chrono::{DateTime, Utc};
use duckdb::params;
use foundation_publisher_core::lakehouse_data_commit::{TableField, TableShape};
use lakehouse_domain::industrial_complex_lakehouse_contracts;
use serde_json::Value;

use super::{
    derivation_run_id, in_sido, stage_group, LineageGroup, LineagePins, Quarantine, StagedLineage,
    LINEAGE_TABLE, RULES_VERSION,
};
use crate::duckdb_parquet_stage::DuckDbParquetStage;

const INPUTS: &str = include_str!("fixtures/inputs.json");
const SPARK_ROWS: &str = include_str!("fixtures/spark_rows.txt");
const SUMMARY: &str = include_str!("fixtures/summary.json");
const LINE: &str = "concat_ws('|', coalesce(predecessor_pnu, 'NULL'), successor_pnu, relation, \
     coalesce(cardinality, 'NULL'), coalesce(effective_date, 'NULL'), grade, evidence_kind, \
     coalesce(evidence_ref, 'NULL'))";
const PINS: LineagePins = LineagePins {
    boundaries: 11,
    code_changes: 12,
    history: 13,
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

/// The fixture's group, and its inputs loaded as `inputs.sql` leaves them; `drop_after` leaves one
/// parcel out of the later edition.
fn fixture(stage: &DuckDbParquetStage, drop_after: Option<&str>) -> anyhow::Result<LineageGroup> {
    let inputs: Value = serde_json::from_str(INPUTS)?;
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE TABLE before_raw (pnu VARCHAR); CREATE TABLE after_raw (pnu VARCHAR); \
         CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR); \
         CREATE TABLE history (pnu VARCHAR, reason_code VARCHAR, reason VARCHAR, moved_at VARCHAR, \
         erased_at VARCHAR, land_category_code VARCHAR, area_m2 DOUBLE, transfer_history_seq BIGINT); \
         CREATE TABLE number_changes (old_pnu VARCHAR, new_pnu VARCHAR, is_dong_level BOOLEAN, \
         reason_code VARCHAR, changed_on DATE, quarantine_reason VARCHAR)",
    )?;
    for (table, key) in [("before_raw", "before"), ("after_raw", "after")] {
        let mut insert = connection.prepare(&format!("INSERT INTO {table} VALUES (?)"))?;
        for pnu in inputs[key].as_array().context("a list of parcels")? {
            let pnu = pnu.as_str().context("a parcel")?;
            if table == "after_raw" && drop_after == Some(pnu) {
                continue;
            }
            insert.execute(params![pnu])?;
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
    let mut insert = connection.prepare("INSERT INTO history VALUES (?, ?, ?, ?, ?, ?, ?, ?)")?;
    for row in inputs["history"].as_array().context("history")? {
        insert.execute(params![
            text(row, "pnu"),
            text(row, "reason_code"),
            text(row, "reason"),
            text(row, "moved_at"),
            text(row, "erased_at"),
            text(row, "land_category_code"),
            row["area_m2"].as_f64(),
            row["transfer_history_seq"].as_i64(),
        ])?;
    }
    Ok(LineageGroup {
        from_snapshot_id: "synthetic__parcel-209906".to_owned(),
        to_snapshot_id: "synthetic__parcel-209909".to_owned(),
        from_date: text(&inputs, "from_date").context("from_date")?,
        to_date: text(&inputs, "to_date").context("to_date")?,
        from_sido: vec!["99".to_owned()],
        to_sido: vec!["99".to_owned()],
    })
}

#[test]
fn the_staged_rows_are_the_rows_the_spark_kernels_derived() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = fixture(&stage, None)?;
    let staged = stage_group(&stage, &shape()?, &group, PINS, derived_at()?)?;

    let expected = SPARK_ROWS.lines().collect::<Vec<_>>();
    assert_eq!(staged.rows, u64::try_from(expected.len())?);
    assert_eq!(staged.derivation_run_id, derivation_run_id(&group, PINS)?);
    let file = staged.file.context("a staged file")?;
    assert_eq!(file.name, staged.derivation_run_id);
    let path = file
        .local_path
        .to_str()
        .context("UTF-8")?
        .replace('\\', "/");
    let lines = stage
        .connection()
        .prepare(&format!(
            "SELECT {LINE} FROM read_parquet('{path}') ORDER BY 1"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(lines, expected);
    // Every row names its editions, rules and run.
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
    for part in ["reconciliation", "links_by_relation", "links_by_grade"] {
        assert_eq!(found[part], summary[part], "{part}");
    }
    // The one parcel whose last day holds two sets of facts: the history's sequence orders them.
    assert_eq!(staged.summary.same_day_facts, 1);
    Ok(())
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

/// Root ADR-0145 §2 (2026-12-08 addendum): a 동 code that held parcels before and none after with no
/// pair to carry it no longer refuses its group (one lingering parcel stopped a whole 시도). Each of
/// its lots no other rule links is quarantined: one with a single candidate, the parcel that appeared
/// with the same lot number in the same 시군구, is a `needs_review` link the steward queue shows; the
/// others are named in the summary.
#[test]
fn a_lot_of_a_code_no_pair_carries_is_quarantined_and_its_group_goes_on() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    // The 동 the transferred lots left keeps one lot; without it the code held parcels before and
    // none after, and no pair of the window names it.
    let group = fixture(&stage, Some("9999950100100010000"))?;
    let staged = stage_group(&stage, &shape()?, &group, PINS, derived_at()?)?;
    assert_eq!(
        staged.summary.quarantined,
        Quarantine {
            codes: vec!["9999950100".to_owned()],
            lots: 3,
            without_candidate: vec![
                "9999950100100120000".to_owned(),
                "9999950100100130000".to_owned()
            ],
        }
    );
    assert_eq!(staged.summary.links_by_grade.get("needs_review"), Some(&1));
    let lines = staged_lines(&stage, &staged)?;
    let quarantined = concat!(
        "9999950100100010000|9999930500100010000|code_change|1:1|NULL|",
        "needs_review|same_lot_unrecorded_dong|NULL"
    );
    assert!(lines.iter().any(|line| line == quarantined), "{lines:?}");
    // The lots the attribute rule links keep their links.
    assert!(lines
        .iter()
        .any(|line| line
            .starts_with("9999950100100110000|9999940100100010000|jurisdiction_transfer|")));
    Ok(())
}

/// Root ADR-0145 §2 (2026-12-08 addendum): the provider kept a 동 code's lots under the old number
/// after the official parcel history renumbered it, before the window (2026-11, 4119010100 of
/// 2024-01-01). The one official pair carries them as any pair of the window does; a pair of any other
/// source does not, and the lots are quarantined with their candidates.
#[test]
fn an_official_pair_in_force_before_the_window_carries_the_lots_left_under_the_old_code(
) -> anyhow::Result<()> {
    let lot = |code: &str, main: &str| format!("{code}1{main}0000");
    let (old, new, kept) = ("9999960100", "9999960200", "9999960300");
    let values = |pnus: &[String]| {
        pnus.iter()
            .map(|pnu| format!("('{pnu}')"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let before = values(&[lot(old, "0001"), lot(old, "0002"), lot(kept, "0001")]);
    let after = values(&[lot(new, "0001"), lot(new, "0002"), lot(kept, "0001")]);
    let group = LineageGroup {
        from_snapshot_id: "synthetic__parcel-209906".to_owned(),
        to_snapshot_id: "synthetic__parcel-209909".to_owned(),
        from_date: "2099-06-01".to_owned(),
        to_date: "2099-09-01".to_owned(),
        from_sido: vec!["99".to_owned()],
        to_sido: vec!["99".to_owned()],
    };
    for (source, grade, evidence, reference, codes) in [
        (
            "official:parcel-history",
            "code_derived",
            "same_lot_paired_dong",
            "official:parcel-history",
            vec![],
        ),
        (
            "derived:children",
            "needs_review",
            "same_lot_unrecorded_dong",
            "NULL",
            vec![old.to_owned()],
        ),
    ] {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(root.path())?;
        stage.connection().execute_batch(&format!(
            "CREATE TABLE before_raw (pnu VARCHAR); INSERT INTO before_raw VALUES {before}; \
             CREATE TABLE after_raw (pnu VARCHAR); INSERT INTO after_raw VALUES {after}; \
             CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
             effective_date VARCHAR, source VARCHAR); \
             INSERT INTO code_changes VALUES ('pair', '{old}', '{new}', 'eupmyeondong', '2099-01-01', '{source}'); \
             CREATE TABLE history (pnu VARCHAR, reason_code VARCHAR, reason VARCHAR, moved_at VARCHAR, \
             erased_at VARCHAR, land_category_code VARCHAR, area_m2 DOUBLE, transfer_history_seq BIGINT); \
             CREATE TABLE number_changes (old_pnu VARCHAR, new_pnu VARCHAR, is_dong_level BOOLEAN, \
             reason_code VARCHAR, changed_on DATE, quarantine_reason VARCHAR)"
        ))?;
        let staged = stage_group(&stage, &shape()?, &group, PINS, derived_at()?)?;
        assert_eq!(
            staged_lines(&stage, &staged)?,
            ["0001", "0002"].map(|main| format!(
                "{}|{}|code_change|1:1|NULL|{grade}|{evidence}|{reference}",
                lot(old, main),
                lot(new, main)
            )),
            "{source}"
        );
        assert_eq!(staged.summary.quarantined.codes, codes, "{source}");
        assert!(staged.summary.quarantined.without_candidate.is_empty());
    }
    Ok(())
}

#[test]
fn the_run_id_is_the_digest_of_the_pins_and_rules() -> anyhow::Result<()> {
    // A group production derived on 2026-10-16 with the Spark job: its editions, dates, sido and the
    // Iceberg snapshots its inputs were pinned at; rules v1 gave it parcel-lineage-26a0f1dd6bff3742d25d1e90.
    // Rules v2 writes the same text with the number change history among the inputs. The root switch
    // gave two inputs their final names (root ADR-0635), so the text and its id changed with them; a
    // table rebuilt on the Lakekeeper catalog pins other snapshots anyway.
    let group = LineageGroup {
        from_snapshot_id: "vworldkr__parcel-202606".to_owned(),
        to_snapshot_id: "vworldkr__parcel-202609".to_owned(),
        from_date: "2026-06-01".to_owned(),
        to_date: "2026-09-01".to_owned(),
        from_sido: vec!["30".to_owned()],
        to_sido: vec!["30".to_owned()],
    };
    let pins = LineagePins {
        boundaries: 6_498_754_906_780_223_795,
        code_changes: 4_923_715_983_584_928_762,
        history: 755_692_870_280_159_514,
        number_changes: 1_129_381_147_395_120_671,
    };
    assert_eq!(
        derivation_run_id(&group, pins)?,
        "parcel-lineage-8d76bab93d7eefff4b32aa8d"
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

/// A lot the provider renumbered with no code change (like Incheon's 997): the `VWorld` 30527 record
/// is its only evidence, and it links the two lots `official` (root ADR-0113 §4, ADR-0144 §3.3).
/// The records the rules do not admit link nothing: a quarantined one, one dated on the window's
/// end, a whole-동 move, one whose new lot the later edition does not hold.
#[test]
fn a_renumber_the_provider_records_links_the_lots_without_a_code_change() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let lot = |main: &str| format!("99999601001{main}0000");
    let (kept, old, new) = (lot("0001"), lot("0997"), lot("1500"));
    let (quarantined, late, dong, missing) = (lot("0998"), lot("0999"), lot("1000"), lot("1001"));
    let values = |pnus: &[&String]| {
        pnus.iter()
            .map(|pnu| format!("('{pnu}')"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let before = values(&[&kept, &old, &quarantined, &late, &dong, &missing]);
    let after = values(&[&kept, &new, &lot("1501"), &lot("1502"), &lot("1503")]);
    stage.connection().execute_batch(&format!(
        "CREATE TABLE before_raw (pnu VARCHAR); INSERT INTO before_raw VALUES {before}; \
         CREATE TABLE after_raw (pnu VARCHAR); INSERT INTO after_raw VALUES {after}; \
         CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR); \
         CREATE TABLE history (pnu VARCHAR, reason_code VARCHAR, reason VARCHAR, moved_at VARCHAR, \
         erased_at VARCHAR, land_category_code VARCHAR, area_m2 DOUBLE, transfer_history_seq BIGINT); \
         CREATE TABLE number_changes (old_pnu VARCHAR, new_pnu VARCHAR, is_dong_level BOOLEAN, \
         reason_code VARCHAR, changed_on DATE, quarantine_reason VARCHAR); \
         INSERT INTO number_changes VALUES \
         ('{old}', '{new}', false, '60', DATE '2099-08-01', NULL), \
         ('{old}', '{new}', false, '60', DATE '2099-08-01', NULL), \
         ('{quarantined}', '{}', false, '60', DATE '2099-08-01', 'implausible_land_mov_ymd'), \
         ('{late}', '{}', false, '60', DATE '2099-09-01', NULL), \
         ('{dong}', '{}', true, '60', DATE '2099-08-01', NULL), \
         ('{missing}', '{}', false, '60', DATE '2099-08-01', NULL)",
        lot("1501"),
        lot("1502"),
        lot("1503"),
        lot("1599"),
    ))?;
    let group = LineageGroup {
        from_snapshot_id: "synthetic__parcel-209906".to_owned(),
        to_snapshot_id: "synthetic__parcel-209909".to_owned(),
        from_date: "2099-06-01".to_owned(),
        to_date: "2099-09-01".to_owned(),
        from_sido: vec!["99".to_owned()],
        to_sido: vec!["99".to_owned()],
    };
    let staged = stage_group(&stage, &shape()?, &group, PINS, derived_at()?)?;
    let file = staged.file.context("a staged file")?;
    let path = file
        .local_path
        .to_str()
        .context("UTF-8")?
        .replace('\\', "/");
    let lines = stage
        .connection()
        .prepare(&format!(
            "SELECT {LINE} FROM read_parquet('{path}') ORDER BY 1"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        lines,
        [format!(
            "{old}|{new}|other|1:1|2099-08-01|official|number_change_history|60"
        )]
    );
    assert_eq!(staged.summary.links_by_grade.get("official"), Some(&1));
    assert_eq!(staged.summary.reconciliation.vanished_explained, 1);
    assert_eq!(staged.summary.reconciliation.appeared_explained, 1);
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

/// One line per history row `derive.sql` reads, sorted.
fn history_lines(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<Vec<String>> {
    let mut lines = stage
        .connection()
        .prepare(&format!(
            "SELECT concat_ws('|', pnu, transfer_history_seq, coalesce(reason_code, 'NULL')) FROM ({query})"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    lines.sort();
    Ok(lines)
}

// The history is read through its contract's own current-rows query (root ADR-0564 §4), which an
// `inputs.sql` of its own copied by hand until 2026-11-28, with the removal column named in it.
#[test]
fn the_history_read_is_its_contracts_current_rows_in_the_groups_sido() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let history = &lakehouse_domain::SILVER_LAND_TRANSFER_HISTORY;
    let removal = crate::silver_changes::removal_column(history).context("a removal column")?;
    // A key read in two releases, one whose newest row is a removal marker, one with two rows in
    // its newest release, and one loaded twice (the later load current). `to_timestamp`: the
    // publisher's DuckDB has no ICU, so a TIMESTAMPTZ takes no interval.
    crate::duckdb_parquet_stage::contract_table(
        stage.connection(),
        history,
        "history_versions",
        &format!(
            "SELECT pnu, transfer_history_seq, reason_code, source_snapshot_id, \
               to_timestamp(4070908800 + loaded * 86400) AS ingested_at_utc, \
               marker AS {removal}, 'r' AS source_record_id \
             FROM (VALUES \
               ('9999910100100010000', 1, '10', 'v1', 0, NULL), \
               ('9999910100100010000', 1, '20', 'v2', 0, NULL), \
               ('9999910100100020000', 1, '10', 'v1', 0, NULL), \
               ('9999910100100020000', 1, NULL, 'v2', 0, '{}'), \
               ('9999910100100030000', 1, '30', 'v2', 0, NULL), \
               ('9999910100100030000', 1, '31', 'v2', 0, NULL), \
               ('9999910100100040000', 2, '40', 'v2', 0, NULL), \
               ('9999910100100040000', 2, '41', 'v2', 1, NULL)) \
             v(pnu, transfer_history_seq, reason_code, source_snapshot_id, loaded, marker)",
            crate::silver_changes::REMOVED
        ),
    )?;
    // Another sido's group reads none of them.
    assert_eq!(
        history_lines(
            &stage,
            &super::history_rows(
                stage.connection(),
                "history_versions",
                &in_sido("pnu", &["98".to_owned()])?
            )?
        )?,
        Vec::<String>::new()
    );
    let sido = in_sido("pnu", &["99".to_owned()])?;
    let expected = [
        "9999910100100010000|1|20",
        "9999910100100030000|1|30",
        "9999910100100030000|1|31",
        "9999910100100040000|2|41",
    ];
    assert_eq!(
        history_lines(
            &stage,
            &super::history_rows(stage.connection(), "history_versions", &sido)?
        )?,
        expected
    );
    // A snapshot from before the removal column reads it as NULL: the same rows but the removed
    // key's, whose marker it does not hold.
    stage.connection().execute_batch(&format!(
        "CREATE TABLE history_before AS SELECT * EXCLUDE ({removal}) FROM history_versions \
         WHERE {removal} IS NULL"
    ))?;
    let mut before = expected.to_vec();
    before.insert(1, "9999910100100020000|1|10");
    assert_eq!(
        history_lines(
            &stage,
            &super::history_rows(stage.connection(), "history_before", &sido)?
        )?,
        before
    );
    Ok(())
}
