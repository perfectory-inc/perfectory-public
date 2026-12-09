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
//! the binary on those rules. The fixture predates the `VWorld` 30527 records (rules v2) and the
//! geometry step (rules v3): its number change table and shapes are empty, and the tests below hold
//! what they add. Since v3 the SQL is the one source of the rules (root ADR-0113 2026-12-09
//! addendum): the Spark kernels are no longer held to it, and the files are this test's alone.

use anyhow::Context;
use chrono::{DateTime, Utc};
use duckdb::params;
use foundation_publisher_core::lakehouse_data_commit::{TableField, TableShape};
use lakehouse_domain::industrial_complex_lakehouse_contracts;
use serde_json::Value;

use super::{
    add_calibration_group, begin_calibration, derivation_run_id, finish_calibration, in_sido,
    stage_group, GeometryCut, LineageGroup, LineagePins, Quarantine, StagedLineage, LINEAGE_TABLE,
    RULES_VERSION,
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
    ledger: 15,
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

/// The shape views `inputs.sql` makes, empty: the Spark rules read no shape.
const NO_SHAPES: &str =
    "CREATE TABLE IF NOT EXISTS ledger_rows (pnu VARCHAR); \
     CREATE TABLE IF NOT EXISTS before_shapes (pnu VARCHAR, geometry_wkb BLOB, \
     bbox_min_x DOUBLE, bbox_min_y DOUBLE, bbox_max_x DOUBLE, bbox_max_y DOUBLE); \
     CREATE TABLE IF NOT EXISTS after_shapes (pnu VARCHAR, geometry_wkb BLOB, \
     bbox_min_x DOUBLE, bbox_min_y DOUBLE, bbox_max_x DOUBLE, bbox_max_y DOUBLE);";

/// Derives `group` with no geometry cut, as a pair too small to calibrate does.
fn derive(stage: &DuckDbParquetStage, group: &LineageGroup) -> anyhow::Result<StagedLineage> {
    stage.connection().execute_batch(NO_SHAPES)?;
    stage_group(
        stage,
        &shape()?,
        group,
        PINS,
        &GeometryCut::default(),
        derived_at()?,
    )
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
    let staged = derive(&stage, &group)?;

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
    let staged = derive(&stage, &group)?;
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
        let staged = derive(&stage, &group)?;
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
    // table rebuilt on the Lakekeeper catalog pins other snapshots anyway. Rules v2 gave it
    // parcel-lineage-8d76bab93d7eefff4b32aa8d; v3 (the geometry step) re-derives every group.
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
        ledger: 2_718_281_828_459_045_235,
    };
    assert_eq!(
        derivation_run_id(&group, pins)?,
        "parcel-lineage-673975f1986c9e049e5ddf65"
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
    let staged = derive(&stage, &group)?;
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

/// A little-endian WKB polygon of the rectangle [x0, x1] × [y0, y1].
fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<u8> {
    let mut bytes = vec![1_u8];
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(5_u32.to_le_bytes());
    for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)] {
        bytes.extend(x.to_le_bytes());
        bytes.extend(y.to_le_bytes());
    }
    bytes
}

/// A synthetic lot of 동 `9999910100`.
fn lot(main: u32) -> String {
    format!("99999101001{main:04}0000")
}

/// The geometry group: 300 lots the provider renumbered (their 30527 records label the calibration;
/// each later lot lies shifted by 0 to 4 hundredths of its width, so it covers 96 to 100% of the
/// earlier one), and five vanished lots no record names: renumbered in place (1001 -> 2001), split
/// in two (1002 -> 2002, 2003), merged into a lot twice its size (1003 -> 2004), replotted with its
/// neighbour across the other axis (1004, 1005 -> 2005, 2006), and one no later lot overlaps (1006).
fn geometry_group(stage: &DuckDbParquetStage) -> anyhow::Result<LineageGroup> {
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE TABLE before_raw (pnu VARCHAR); CREATE TABLE after_raw (pnu VARCHAR); \
         CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR); \
         CREATE TABLE history (pnu VARCHAR, reason_code VARCHAR, reason VARCHAR, moved_at VARCHAR, \
         erased_at VARCHAR, land_category_code VARCHAR, area_m2 DOUBLE, transfer_history_seq BIGINT); \
         CREATE TABLE number_changes (old_pnu VARCHAR, new_pnu VARCHAR, is_dong_level BOOLEAN, \
         reason_code VARCHAR, changed_on DATE, quarantine_reason VARCHAR); \
         CREATE TABLE ledger_rows (pnu VARCHAR); \
         CREATE TABLE before_shapes (pnu VARCHAR, geometry_wkb BLOB, bbox_min_x DOUBLE, bbox_min_y DOUBLE, \
         bbox_max_x DOUBLE, bbox_max_y DOUBLE); \
         CREATE TABLE after_shapes (pnu VARCHAR, geometry_wkb BLOB, bbox_min_x DOUBLE, bbox_min_y DOUBLE, \
         bbox_max_x DOUBLE, bbox_max_y DOUBLE);",
    )?;
    let mut before = connection.prepare("INSERT INTO before_raw VALUES (?)")?;
    let mut after = connection.prepare("INSERT INTO after_raw VALUES (?)")?;
    let mut before_shape =
        connection.prepare("INSERT INTO before_shapes VALUES (?, ?, ?, ?, ?, ?)")?;
    let mut after_shape =
        connection.prepare("INSERT INTO after_shapes VALUES (?, ?, ?, ?, ?, ?)")?;
    let mut record = connection.prepare(
        "INSERT INTO number_changes VALUES (?, ?, false, '30', DATE '2099-07-01', NULL)",
    )?;
    let shaped = |statement: &mut duckdb::Statement<'_>,
                  pnu: &str,
                  (x0, y0, x1, y1): (f64, f64, f64, f64)| {
        statement.execute(params![pnu, rectangle(x0, y0, x1, y1), x0, y0, x1, y1])
    };
    // A lot that stays, so each edition holds more than the changes.
    for raw in [&mut before, &mut after] {
        raw.execute(params![lot(9000)])?;
    }
    for index in 0..300_u32 {
        let x = f64::from(index) * 10.0;
        let shift = f64::from(index % 5) / 100.0;
        let (old, new) = (lot(3000 + index), lot(6000 + index));
        before.execute(params![old])?;
        after.execute(params![new])?;
        shaped(&mut before_shape, &old, (x, 0.0, x + 1.0, 1.0))?;
        shaped(
            &mut after_shape,
            &new,
            (x + shift, 0.0, x + 1.0 + shift, 1.0),
        )?;
        record.execute(params![old, new])?;
    }
    let y = 100.0;
    let earlier = [
        (1001, (0.0, y, 1.0, y + 1.0)),
        (1002, (10.0, y, 11.0, y + 1.0)),
        (1003, (20.0, y, 21.0, y + 1.0)),
        (1004, (30.0, y, 31.0, y + 1.0)),
        (1005, (31.0, y, 32.0, y + 1.0)),
        (1006, (50.0, y, 51.0, y + 1.0)),
    ];
    let later = [
        (2001, (0.0, y, 1.0, y + 1.0)),
        (2002, (10.0, y, 10.5, y + 1.0)),
        (2003, (10.5, y, 11.0, y + 1.0)),
        (2004, (20.0, y, 22.0, y + 1.0)),
        (2005, (30.0, y, 32.0, y + 0.5)),
        (2006, (30.0, y + 0.5, 32.0, y + 1.0)),
    ];
    for (main, bounds) in earlier {
        before.execute(params![lot(main)])?;
        shaped(&mut before_shape, &lot(main), bounds)?;
    }
    for (main, bounds) in later {
        after.execute(params![lot(main)])?;
        shaped(&mut after_shape, &lot(main), bounds)?;
    }
    Ok(LineageGroup {
        from_snapshot_id: "synthetic__parcel-209906".to_owned(),
        to_snapshot_id: "synthetic__parcel-209909".to_owned(),
        from_date: "2099-06-01".to_owned(),
        to_date: "2099-09-01".to_owned(),
        from_sido: vec!["99".to_owned()],
        to_sido: vec!["99".to_owned()],
    })
}

/// The geometry rows of a staged group (its own and `needs_review` proposals), as `LINE` spells
/// them without the evidence, sorted.
fn geometry_lines(stage: &DuckDbParquetStage) -> anyhow::Result<Vec<String>> {
    stage
        .connection()
        .prepare(
            "SELECT concat_ws('|', predecessor_pnu, successor_pnu, relation, grade) FROM lineage_rows \
             WHERE evidence_kind = 'geometry_overlap' ORDER BY 1",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(Into::into)
}

/// Rules v3 (root ADR-0113 2026-12-09 addendum): the pair's official links calibrate the cut (the
/// smallest share covered at which they find 99% of geometry's pairs right, over at least 300), and
/// at the cut geometry links what no official record names: the same lot renumbered, a split, a
/// merge (`evidence_strong`), a replot (`evidence_weak`, coordinator D5); a lot nothing overlaps
/// is named in the summary. Without a cut geometry only proposes, one `needs_review` per lot.
#[test]
fn the_official_links_calibrate_the_cut_and_geometry_links_the_rest_at_it() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = geometry_group(&stage)?;
    begin_calibration(&stage)?;
    add_calibration_group(&stage, &group)?;
    let cut = finish_calibration(&stage)?;
    assert_eq!(cut.labelled, 300);
    let at = cut.cut.context("300 right pairs calibrate a cut")?;
    assert!((at - 0.96).abs() < 1e-9, "{at}");
    assert_eq!(cut.precision, Some(1.0));
    assert_eq!(cut.recall, Some(1.0));

    let staged = stage_group(&stage, &shape()?, &group, PINS, &cut, derived_at()?)?;
    let geometry = |main: u32, to: u32, relation: &str, grade: &str| {
        format!("{}|{}|{relation}|{grade}", lot(main), lot(to))
    };
    assert_eq!(
        geometry_lines(&stage)?,
        vec![
            geometry(1001, 2001, "other", "evidence_strong"),
            geometry(1002, 2002, "split", "evidence_strong"),
            geometry(1002, 2003, "split", "evidence_strong"),
            geometry(1003, 2004, "merge", "evidence_strong"),
            geometry(1004, 2005, "other", "evidence_weak"),
            geometry(1004, 2006, "other", "evidence_weak"),
            geometry(1005, 2005, "other", "evidence_weak"),
            geometry(1005, 2006, "other", "evidence_weak"),
        ]
    );
    let summary = staged.summary.geometry;
    assert_eq!(summary.cut, Some(at));
    assert_eq!(
        (
            summary.linked,
            summary.replotted,
            summary.proposed,
            summary.without_overlap,
            summary.disagreements
        ),
        (3, 2, 0, 1, 0)
    );
    // The official records stay official; geometry repeats none of them.
    assert_eq!(staged.summary.links_by_grade.get("official"), Some(&300));

    // A pair too small to calibrate: geometry proposes each lot's best-covering later lot (of two
    // that cover as much, the later PNU).
    let staged = stage_group(
        &stage,
        &shape()?,
        &group,
        PINS,
        &GeometryCut::default(),
        derived_at()?,
    )?;
    assert_eq!(
        geometry_lines(&stage)?,
        vec![
            geometry(1001, 2001, "other", "needs_review"),
            geometry(1002, 2003, "other", "needs_review"),
            geometry(1003, 2004, "other", "needs_review"),
            geometry(1004, 2006, "other", "needs_review"),
            geometry(1005, 2006, "other", "needs_review"),
        ]
    );
    assert_eq!(
        (
            staged.summary.geometry.linked,
            staged.summary.geometry.proposed,
            staged.summary.geometry.without_overlap
        ),
        (0, 5, 1)
    );
    Ok(())
}

/// A vanished parcel's own closing text names the lot it went to whatever its day (rules v3): the
/// provider can keep a closed parcel in its editions long after the history closed it.
#[test]
fn a_closing_text_before_the_window_links_a_parcel_that_vanishes_in_it() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let mut group = geometry_group(&stage)?;
    group.from_date = "2099-08-01".to_owned();
    stage.connection().execute_batch(&format!(
        "INSERT INTO history VALUES ('{}', '40', '1003-1번과 합병되어 말소', '2099-03-02', NULL, NULL, NULL, 1), \
         ('{}', '40', '2001번으로 등록전환되어 말소', '2099-09-02', NULL, NULL, NULL, 2), \
         ('{}', '40', '2006번과 합병되어 말소', '2098-12-01', NULL, NULL, NULL, 3);",
        lot(1006),
        lot(1001),
        lot(1004),
    ))?;
    // 1006 -> 1003-1, which the later edition lacks: no link. 1001's text is after the later edition.
    // 1004 -> 2006, months before the window: an official merge geometry does not repeat.
    let staged = derive(&stage, &group)?;
    let official = stage
        .connection()
        .prepare(
            "SELECT concat_ws('|', predecessor_pnu, successor_pnu, relation, evidence_kind) FROM lineage_rows \
             WHERE grade = 'official' AND evidence_kind = 'history_text' ORDER BY 1",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        official,
        vec![format!("{}|{}|merge|history_text", lot(1004), lot(2006))]
    );
    assert_eq!(staged.summary.links_by_grade.get("official"), Some(&301));
    Ok(())
}

/// A vanished parcel the land and forest ledger still holds is missing, not ended: geometry neither
/// links nor proposes it. One a development project ended has no successor to find, nor one whose
/// registration was erased: the summary names them (root ADR-0113 2026-12-09 addendum).
#[test]
fn geometry_skips_a_parcel_on_the_ledger_and_one_that_ended_without_a_successor(
) -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let group = geometry_group(&stage)?;
    stage.connection().execute_batch(&format!(
        "INSERT INTO ledger_rows VALUES ('{}'); \
         INSERT INTO history VALUES ('{}', '74', '토지개발사업 시행신고', '2099-02-01', NULL, NULL, NULL, 1), \
         ('{}', '90', '등록사항 말소 ( )', '2099-07-15', NULL, NULL, NULL, 2);",
        lot(1001),
        lot(1003),
        lot(1006),
    ))?;
    begin_calibration(&stage)?;
    add_calibration_group(&stage, &group)?;
    let cut = finish_calibration(&stage)?;
    let staged = stage_group(&stage, &shape()?, &group, PINS, &cut, derived_at()?)?;
    let geometry = geometry_lines(&stage)?;
    assert!(
        geometry
            .iter()
            .all(|line| !line.starts_with(&lot(1001)) && !line.starts_with(&lot(1003))),
        "{geometry:?}"
    );
    assert_eq!(geometry.len(), 6, "{geometry:?}");
    let summary = staged.summary.geometry;
    assert_eq!(
        (
            summary.on_ledger,
            summary.development_project,
            summary.erased,
            summary.without_overlap,
            summary.linked
        ),
        (1, 1, 1, 0, 1)
    );
    Ok(())
}
