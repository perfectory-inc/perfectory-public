//! The daily changes of the land lanes (`CH_D003`, `CH_D006`, `CH_D157`), as one handoff that speaks for the keys it names alone.
//!
//! The provider puts up one national CSV a day beside the full 시도 files: the full file's columns, and before its last
//! one the change's number and kind (`I` new, `U` changed, `D` gone). Of a key changed more than once the last change
//! stands, by its number: a file lists its changes mostly newest first.

use anyhow::{ensure, Context};
use chrono::{NaiveDate, Utc};
use duckdb::Connection;

use super::{
    cell, cells_of, mapping_select, member_as_utf8, provider_csv, sql_path, write_handoff,
    ExportConfig, ExportReport, HandoffSink, Lane, SeekableSource, READ_WIDTH, REASON,
};
use crate::duckdb_parquet_stage::DuckDbParquetStage;
use crate::silver_changes::{self, REMOVED};
use foundation_publisher_core::lakehouse_data_commit::Reason;

/// How a lane's daily change files differ from its full ones.
pub(super) struct Changes {
    pub member_prefix: &'static str,
    /// The one column the change files name otherwise: the full files' name, theirs.
    pub renamed: Option<(&'static str, &'static str)>,
    /// A row the full files leave out, over the table's columns: a line that gives one ends its key.
    pub ended_when: &'static str,
    /// What an ending line names its row by, for a provider that leaves the key out of it.
    pub named_by: &'static [&'static str],
}

/// What a required text of an ended row holds that its line leaves out: of its key, the compare finds it by
/// [`Changes::named_by`]; the rest of such a row is not read.
pub const KEY_NOT_GIVEN: &str = "-";
const CHANGE_COLUMNS: [&str; 2] = ["변동순번", "입력구분"];

impl Changes {
    pub(super) fn matches(&self, member: &str) -> bool {
        member.starts_with(self.member_prefix) && member.ends_with(".csv")
    }

    /// The day the one change member of a ZIP is of: `CH_D003_00_20991202.csv`.
    pub(super) fn day(&self, members: &[String]) -> Option<NaiveDate> {
        let mut changes = members.iter().filter(|name| self.matches(name));
        let (Some(name), None) = (changes.next(), changes.next()) else {
            return None;
        };
        let day = name.strip_suffix(".csv")?.rsplit('_').next()?;
        NaiveDate::parse_from_str(day, "%Y%m%d").ok()
    }

    fn header(&self, lane: &Lane) -> Vec<&'static str> {
        let mut header: Vec<&str> = lane
            .expected_header
            .iter()
            .map(|name| match self.renamed {
                Some((full, change)) if full == *name => change,
                _ => name,
            })
            .collect();
        let before_last = header.len() - 1;
        header.splice(before_last..before_last, CHANGE_COLUMNS);
        header
    }
}

/// The change files' records as the full file's: the change's two cells out of the row, under their own names.
fn as_full_records(lane: &Lane, records: &str) -> String {
    let at = lane.csv_columns.len() - 1;
    let cells = (0..READ_WIDTH)
        .map(|position| {
            let from = if position < at {
                position
            } else {
                position + 2
            };
            let value = if from < READ_WIDTH {
                cell(from)
            } else {
                "CAST(NULL AS VARCHAR)".to_owned()
            };
            format!("{value} AS {}", cell(position))
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "(SELECT {cells}, TRY_CAST(replace(trim({}), ',', '') AS BIGINT) AS change_no, trim({}) AS change_kind \
         FROM {records})",
        cell(at),
        cell(at + 1)
    )
}

/// Reads the change files, oldest first, and writes the last change of each key they name.
pub(super) fn convert(
    sources: Vec<(String, SeekableSource)>,
    sink: HandoffSink,
    config: &ExportConfig,
    lane: &Lane,
) -> anyhow::Result<ExportReport> {
    let started = std::time::Instant::now();
    let changes = lane
        .changes
        .as_ref()
        .with_context(|| format!("{} reads no daily changes", lane.contract.table_name))?;
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let connection = stage.connection();
    let ingested_at_utc = Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let member = stage.directory().join("changes.csv");
    let header = changes.header(lane);
    let mut transcode_milliseconds = 0;
    let days = sources.len();
    for (day, (record, source)) in sources.into_iter().enumerate() {
        let reading = std::time::Instant::now();
        member_as_utf8(
            &stage,
            source,
            &member,
            |name| changes.matches(name),
            &header,
            lane,
        )
        .with_context(|| format!("the change file {record}"))?;
        transcode_milliseconds += reading.elapsed().as_millis();
        let records = provider_csv::read_csv_after_header(
            &member,
            lane.delimiter.unwrap_or(b','),
            READ_WIDTH,
        )?;
        let select = mapping_select(
            lane,
            &as_full_records(lane, &records),
            &record,
            &config.source_snapshot_id,
            &ingested_at_utc,
            ", change_no, change_kind",
        )?;
        let into = if day == 0 {
            "CREATE TABLE lines AS"
        } else {
            "INSERT INTO lines"
        };
        connection
            .execute_batch(&format!("{into} SELECT {day} AS day, * FROM ({select})"))
            .with_context(|| format!("DuckDB failed to read the changes of {record}"))?;
    }
    let handoff = stage.directory().join("handoff.parquet");
    let mut report = write_last(connection, changes, lane, &sql_path(&handoff)?)?;
    report.dataset_name = format!("{}: {days} days", changes.member_prefix);
    report.transcode_milliseconds = transcode_milliseconds;
    report.output_bytes = write_handoff(&handoff, sink)?;
    report.elapsed_milliseconds = started.elapsed().as_millis();
    Ok(report)
}

/// The last change of each key of `lines`, written to `handoff`: the row it leaves, or its key marked removed.
fn write_last(
    connection: &Connection,
    changes: &Changes,
    lane: &Lane,
    handoff: &str,
) -> anyhow::Result<ExportReport> {
    let table = lane.contract.table_name;
    let unread: i64 = connection.query_row(
        &format!(
            "SELECT count(*) FROM lines WHERE NOT coalesce({REASON} LIKE 'field_%', false) \
             AND (change_no IS NULL OR change_kind NOT IN ('I', 'U', 'D'))"
        ),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        unread == 0,
        "{unread} changes of {table} state no number or no known kind"
    );
    let latest = lane
        .contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps no newest row per key"))?;
    let removal = silver_changes::removal_column(lane.contract)
        .with_context(|| format!("{table} marks no key removed"))?;
    let required = |name: &str| {
        lane.contract
            .columns
            .iter()
            .any(|column| column.name == name && column.required)
    };
    let given = |names: &[&str]| {
        names
            .iter()
            .map(|name| format!(" AND {name} IS NOT NULL"))
            .collect::<String>()
    };
    let key_given: Vec<&str> = latest
        .key
        .iter()
        .copied()
        .filter(|name| required(name))
        .collect();
    let named = if changes.named_by.is_empty() {
        "false".to_owned()
    } else {
        format!("change_kind = 'D'{}", given(changes.named_by))
    };
    // A line refused for a value of its own is not in a full file's rows either: its key is ended, and it is counted.
    connection.execute_batch(&format!(
        "CREATE TABLE changed AS SELECT *, row_number() OVER (ORDER BY day, change_no) AS turn, \
           CASE WHEN {REASON} LIKE 'field_%' THEN 'refused' \
                WHEN is_pnu(pnu){key_given} THEN \
                  CASE WHEN change_kind = 'D' OR {REASON} IS NOT NULL OR coalesce({ended_when}, false) \
                       THEN 'ended' ELSE 'stands' END \
                WHEN {named} THEN 'unnamed' ELSE 'refused' END AS outcome FROM lines",
        key_given = given(&key_given),
        ended_when = changes.ended_when,
    ))?;
    let key = latest.key.join(", ");
    let names = changes
        .named_by
        .iter()
        .map(|name| format!(", CASE WHEN outcome = 'unnamed' THEN {name} END"))
        .collect::<String>();
    // A row the provider names and then ends by the names alone is gone.
    let gone = if changes.named_by.is_empty() {
        "false".to_owned()
    } else {
        format!(
            "outcome <> 'unnamed' AND turn < coalesce(max(turn) FILTER (outcome = 'unnamed') \
             OVER (PARTITION BY {}), 0)",
            changes.named_by.join(", ")
        )
    };
    let columns = lane
        .contract
        .columns
        .iter()
        .map(|column| {
            let name = column.name;
            if name == removal {
                return format!("CASE WHEN outcome <> 'stands' THEN '{REMOVED}' END AS {name}");
            }
            if name == "source_record_id" {
                return format!(
                    "{name} || '#' || first_value(change_kind) OVER (PARTITION BY {key}{names} ORDER BY turn) AS {name}"
                );
            }
            if !column.required {
                return name.to_owned();
            }
            match column.logical_type {
                "string" => format!("coalesce({name}, '{KEY_NOT_GIVEN}') AS {name}"),
                "double" | "int" | "long" => format!("coalesce({name}, 0) AS {name}"),
                _ => name.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection
        .execute_batch(&format!(
            "COPY (SELECT {columns} FROM changed WHERE outcome <> 'refused' \
             QUALIFY row_number() OVER (PARTITION BY {key}{names} ORDER BY turn DESC) = 1 AND NOT ({gone}) \
             ORDER BY {key}) TO '{handoff}' (FORMAT parquet, COMPRESSION zstd)"
        ))
        .with_context(|| format!("DuckDB failed to write the changes of {table}"))?;
    account(connection, lane, handoff)
}

/// What became of the lines: a handoff row, a reason, or an earlier change of a key changed again.
fn account(connection: &Connection, lane: &Lane, handoff: &str) -> anyhow::Result<ExportReport> {
    let mut report = ExportReport {
        unread_values: cells_of(connection, lane, "changed WHERE outcome = 'stands'")?,
        ..ExportReport::default()
    };
    let mut statement = connection.prepare(&format!(
        "SELECT CASE WHEN outcome = 'refused' THEN coalesce({REASON}, 'change_without_key') \
           WHEN outcome = 'ended' AND change_kind <> 'D' THEN {REASON} END, count(*), count(*) FILTER (outcome <> 'refused') \
         FROM changed GROUP BY 1"
    ))?;
    let mut held = 0;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let lines = u64::try_from(row.get::<_, i64>(1)?)?;
        report.input_row_count += lines;
        held += u64::try_from(row.get::<_, i64>(2)?)?;
        if let Some(reason) = row.get::<_, Option<String>>(0)? {
            report.rejected_row_reasons.insert(reason, lines);
        }
    }
    let written: i64 = connection.query_row(
        &format!("SELECT count(*) FROM read_parquet('{handoff}')"),
        [],
        |row| row.get(0),
    )?;
    report.output_row_count = u64::try_from(written)?;
    if held > report.output_row_count {
        report.rejected_row_reasons.insert(
            Reason::DUPLICATE_KEY.name().to_owned(),
            held - report.output_row_count,
        );
    }
    report.rejected_row_count = report.rejected_row_reasons.values().sum();
    Ok(report)
}

#[cfg(test)]
#[path = "land_changes_tests.rs"]
mod tests;
