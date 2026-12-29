//! The relation lines on synthetic rows (99999 법정동 codes only).

use super::*;
use crate::duckdb_parquet_stage::{contract_table, create_contract_table};

/// The lane code version the builds run under.
const CODE: &str = "0123456789abcdef0123";

/// A history row: PNU, sequence, reason code, reason, the release it came in, its row state.
type HistoryRow = (
    String,
    i64,
    &'static str,
    Option<&'static str>,
    &'static str,
    Option<&'static str>,
);
/// A line: PNU, sequence, kind, related 지번, related PNU, parse status. Every event here is the
/// parcel's first.
type Line = (String, i64, String, Option<String>, Option<String>, String);

/// A synthetic PNU of 법정동 9999900000: the ledger digit, 본번 and 부번.
fn pnu(ledger: u8, main: u16, sub: u16) -> String {
    format!("9999900000{ledger}{main:04}{sub:04}")
}

fn line(at: String, kind: &str, jibun: Option<&str>, related: Option<String>) -> Line {
    let status = if related.is_some() {
        "parsed"
    } else {
        "unparsed"
    };
    (
        at,
        1,
        kind.to_owned(),
        jibun.map(str::to_owned),
        related,
        status.to_owned(),
    )
}

/// The rows as a query of the history's columns.
fn history(rows: &[HistoryRow]) -> String {
    let text = |value: Option<&str>| value.map_or_else(|| "NULL".to_owned(), |v| format!("'{v}'"));
    let values = rows
        .iter()
        .map(|(pnu, seq, code, reason, release, state)| {
            format!(
                "('{pnu}', {seq}, '{code}', {}, '2001-02-03', '{release}', \
                 TIMESTAMPTZ '2099-01-01 00:00:00+00', {}, 'synthetic')",
                text(*reason),
                text(*state)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "SELECT *, transfer_history_seq AS parcel_history_seq FROM (VALUES {values}) AS t(pnu, transfer_history_seq, reason_code, reason, \
         moved_at, source_snapshot_id, ingested_at_utc, row_state, source_record_id)"
    )
}

fn first_history() -> Vec<HistoryRow> {
    vec![
        (
            pnu(1, 1, 0),
            1,
            "10",
            Some("산 12-3번에서 등록전환"),
            "r1",
            None,
        ),
        (pnu(1, 1, 0), 2, "21", Some("1번에서 분할"), "r1", None),
        (
            pnu(1, 2, 0),
            1,
            "10",
            Some("산 7번에서 등록전환"),
            "r1",
            None,
        ),
        (
            pnu(2, 12, 3),
            1,
            "11",
            Some("1번으로 등록전환되어 말소"),
            "r1",
            None,
        ),
        (
            pnu(1, 3, 0),
            1,
            "43",
            Some("산 1-2에서 지번변경"),
            "r1",
            None,
        ),
        (pnu(1, 4, 0), 1, "43", Some("88에서 지번변경"), "r1", None),
        (pnu(1, 5, 0), 1, "43", Some("에서 지번변경"), "r1", None),
        (pnu(1, 6, 0), 1, "10", None, "r1", None),
        (
            pnu(1, 7, 0),
            1,
            "10",
            Some("산 0-1번에서 등록전환"),
            "r1",
            None,
        ),
        // A later release gave the event another reason: no line.
        (
            pnu(1, 8, 0),
            1,
            "10",
            Some("산 9-9번에서 등록전환"),
            "r1",
            None,
        ),
        (pnu(1, 8, 0), 1, "21", Some("9번에서 분할"), "r2", None),
        // A later release removed the event: no line.
        (pnu(1, 9, 0), 1, "43", Some("5에서 지번변경"), "r1", None),
        (
            pnu(1, 9, 0),
            1,
            "43",
            Some("5에서 지번변경"),
            "r2",
            Some("removed"),
        ),
    ]
}

/// The lines a build appends, without its removal markers.
fn appended_lines(stage: &DuckDbParquetStage) -> anyhow::Result<Vec<Line>> {
    let mut statement = stage.connection().prepare(&format!(
        "SELECT pnu, transfer_history_seq, relation_kind, related_jibun, related_pnu, parse_status \
         FROM {APPENDED} WHERE row_state IS NULL ORDER BY pnu, transfer_history_seq"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
        ))
    })?;
    let lines: Vec<Line> = rows.collect::<Result<_, _>>()?;
    Ok(lines)
}

/// A stage holding the history `rows` and an empty relation table.
fn staged(rows: &[HistoryRow]) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    contract_table(
        stage.connection(),
        &SILVER_LAND_TRANSFER_HISTORY,
        "history_rows",
        &history(rows),
    )?;
    create_contract_table(
        stage.connection(),
        &SILVER_LAND_TRANSFER_RELATION,
        "relation_current",
    )?;
    Ok((directory, stage))
}

/// The build's rows, as the table's commit would hold them.
fn committed(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
    stage.connection().execute_batch(&format!(
        "INSERT INTO relation_current BY NAME SELECT * FROM {APPENDED}"
    ))?;
    Ok(())
}

#[test]
fn a_first_build_reads_every_current_line_and_counts_what_it_cannot_read() -> anyhow::Result<()> {
    let (_directory, stage) = staged(&first_history())?;

    let build = stage_relations(
        &stage,
        "history_rows",
        "relation_current",
        42,
        CODE,
        4_102_444_800,
    )?;
    assert_eq!(build.build_id, build_id(42, CODE));
    assert_eq!((build.lines, build.appended, build.removed), (8, 8, 0));
    // Only the versions of the keys that hold a line are held: not the 분할 event (1-0, 2).
    let held: i64 =
        stage
            .connection()
            .query_row("SELECT count(*) FROM relation_history_keys", [], |row| {
                row.get(0)
            })?;
    assert_eq!(held, 12);
    let count = |code: &str, status: &str| {
        build
            .parse
            .get(code)
            .and_then(|statuses| statuses.get(status))
            .copied()
            .unwrap_or(0)
    };
    assert_eq!((count("10", "parsed"), count("10", "unparsed")), (2, 2));
    assert_eq!((count("11", "parsed"), count("11", "unparsed")), (1, 0));
    assert_eq!((count("43", "parsed"), count("43", "unparsed")), (2, 1));

    let from = "registration_conversion_from";
    let changed = "jibun_change_from";
    assert_eq!(
        appended_lines(&stage)?,
        vec![
            line(pnu(1, 1, 0), from, Some("산12-3"), Some(pnu(2, 12, 3))),
            line(pnu(1, 2, 0), from, Some("산7"), Some(pnu(2, 7, 0))),
            line(pnu(1, 3, 0), changed, Some("산1-2"), Some(pnu(2, 1, 2))),
            line(pnu(1, 4, 0), changed, Some("88"), Some(pnu(1, 88, 0))),
            line(pnu(1, 5, 0), changed, None, None),
            line(pnu(1, 6, 0), from, None, None),
            line(pnu(1, 7, 0), from, None, None),
            line(
                pnu(2, 12, 3),
                "registration_conversion_to",
                Some("1"),
                Some(pnu(1, 1, 0))
            ),
        ]
    );
    let stamped: (String, String, Option<i64>) = stage.connection().query_row(
        &format!(
            "SELECT DISTINCT source_record_id, source_snapshot_id, source_line_number FROM {APPENDED}"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(stamped, (build_id(42, CODE), "42".to_owned(), None));
    Ok(())
}

#[test]
fn a_build_of_an_older_history_does_not_read_the_present_one() {
    // A rebuild records its build under the code version too (`code_change::recorded_as`).
    let recorded = BTreeSet::from([
        build_id(42, CODE),
        format!("{}@{CODE}", build_id(431, CODE)),
    ]);
    assert!(reads_history(&recorded, 42) && reads_history(&recorded, 431));
    assert!(!reads_history(&recorded, 4) && !reads_history(&recorded, 43));
}

#[test]
fn a_later_build_appends_only_the_lines_that_moved_and_a_marker_per_line_gone() -> anyhow::Result<()>
{
    let (_directory, stage) = staged(&first_history())?;
    stage_relations(
        &stage,
        "history_rows",
        "relation_current",
        42,
        CODE,
        4_102_444_800,
    )?;
    committed(&stage)?;

    // The next release: one sentence corrected, one event removed, the rest as they were.
    let mut next = first_history();
    next.push((
        pnu(1, 2, 0),
        1,
        "10",
        Some("산 7-1번에서 등록전환"),
        "r3",
        None,
    ));
    next.push((
        pnu(1, 3, 0),
        1,
        "43",
        Some("산 1-2에서 지번변경"),
        "r3",
        Some("removed"),
    ));
    contract_table(
        stage.connection(),
        &SILVER_LAND_TRANSFER_HISTORY,
        "history_rows",
        &history(&next),
    )?;
    let build = stage_relations(
        &stage,
        "history_rows",
        "relation_current",
        43,
        CODE,
        4_102_531_200,
    )?;
    assert_eq!((build.lines, build.appended, build.removed), (7, 2, 1));
    assert_eq!(
        appended_lines(&stage)?,
        vec![line(
            pnu(1, 2, 0),
            "registration_conversion_from",
            Some("산7-1"),
            Some(pnu(2, 7, 1))
        )]
    );
    let marker: (String, String) = stage.connection().query_row(
        &format!("SELECT pnu, source_record_id FROM {APPENDED} WHERE row_state = 'removed'"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(marker, (pnu(1, 3, 0), build_id(43, CODE)));

    // The same history read again by the same rules: nothing to append.
    committed(&stage)?;
    let again = stage_relations(
        &stage,
        "history_rows",
        "relation_current",
        43,
        CODE,
        4_102_617_600,
    )?;
    assert_eq!((again.lines, again.appended, again.removed), (7, 0, 0));
    Ok(())
}
