//! The two tables of 도로명주소 한글 to Silver Parquet handoffs: every road address, and every further lot of one.
//!
//! The provider puts up one national zip a month (`jusogokr__road_address_korean_full`), each table a file a 시도, and a
//! zip of the changes a day (`jusogokr__road_address_korean`), each table one file. Both are CP949 lines of the same
//! columns, `|` between them and no header, so one reader reads both: the last line of a key is what it is now, whole,
//! or that it is gone. The Silver refresh runs an export once for a month's zip and once for the days it lacks after it.
//!
//! Measured 2026-12-27: the days of November 2026 laid on the zip of October are the zip of November, both tables, to
//! the row.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead as _, BufReader},
    ops::RangeInclusive,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use chrono::Utc;
use duckdb::{params, Connection};
use foundation_outbox::{object_storage::WorkStoreSettings, R2ObjectStorage};
use foundation_publisher_core::lakehouse_data_commit::Reason;
use lakehouse_domain::{LakehouseTableContract, SILVER_JUSO_RELATED_LOT, SILVER_JUSO_ROAD_ADDRESS};
use serde_json::json;

use crate::duckdb_parquet_stage::{literal, sql_path, DuckDbParquetStage};
use crate::silver_changes::{self, ENDED, REMOVED};
use crate::silver_handoff_io::{
    already_exported_in, bronze_reader, listed_objects, one_of_path_or_key, open_sink, open_source,
    refuse_existing_outputs, HandoffSink, InputSource, OutputSink, PathOrKey, SeekableSource,
};
use foundation_shared_kernel::settings::{self, setting};

/// The handoffs' form, which the lanes' contracts state (`handoff_suffix`).
pub const HANDOFF_SUFFIX: &str = ".parquet";
const SUMMARY_SCHEMA_VERSION: &str = "foundation-platform.juso_silver_handoff_export.v2";
/// A line of either table as its source wrote it, in reading order; what the table does not have is null.
const LINES: &str =
    "CREATE TABLE lines (road_address_management_no VARCHAR, pnu VARCHAR, road_name VARCHAR, \
    underground BOOLEAN, building_main_no INTEGER, building_sub_no INTEGER, state VARCHAR, \
    source_record_id VARCHAR, reason VARCHAR, line_no BIGINT)";
/// Why a line has no row: its lot's 본번 is 0.
const NO_LOT: &str = "no_lot_number";
/// What a day's file holds, as its one line, when the table did not change that day.
const NOTHING: &str = "No Data";
/// How many of the zips and lines that cannot be read a run's error names.
const REFUSALS_TOLD: usize = 50;

/// One table of the source and the Silver table its lines are the rows of.
pub struct Table {
    /// The environment names the Silver refresh sets for one object (`land::export_environment`).
    pub env_prefix: &'static str,
    pub contract: &'static LakehouseTableContract,
    /// Its files in a month's zip: this, the 시도 in English and `.txt`.
    whole: &'static str,
    /// Its file in a day's zip holds this in its name.
    changes: &'static str,
    /// The column of a change's reason (`31` new, `34` changed, `63` gone), blank in a month's file.
    reason: usize,
    read: fn(&[&str]) -> Result<Line, &'static str>,
    /// The line that ends a key.
    end: fn(&[&str]) -> Result<Line, &'static str>,
    /// The line that ends a key says what it last was, and the table keeps that ([`ENDED`]).
    pub keeps_ended: bool,
}

/// 도로명주소: one line an address, with its one 대표지번.
pub static ROAD_ADDRESS: Table = Table {
    env_prefix: "FOUNDATION_PLATFORM_JUSO_ROAD_ADDRESS",
    contract: &SILVER_JUSO_ROAD_ADDRESS,
    whole: "rnaddrkor_",
    changes: "TH_SGCO_RNADR_MST",
    reason: 20,
    read: road_address,
    end: ended_address,
    keeps_ended: true,
};

/// 관련지번: one line for each further lot of an address.
pub static RELATED_LOT: Table = Table {
    env_prefix: "FOUNDATION_PLATFORM_JUSO_RELATED_LOT",
    contract: &SILVER_JUSO_RELATED_LOT,
    whole: "jibun_rnaddrkor_",
    changes: "TH_SGCO_RNADR_LNBR",
    reason: 13,
    read: related_lot,
    end: related_lot,
    keeps_ended: false,
};

impl Table {
    /// The 시도 a member of a month's zip is this table's file of.
    fn sido<'a>(&self, member: &'a str) -> Option<&'a str> {
        let name = member.strip_prefix(self.whole)?.strip_suffix(".txt")?;
        (!name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase())).then_some(name)
    }

    /// Whether a ZIP member is one this export reads of a month's zip.
    #[must_use]
    pub fn converts_member(&self, name: &str) -> bool {
        self.sido(name).is_some()
    }
}

/// Exports a month's zip, or the days after it, as the rows of `table`.
///
/// # Errors
/// Refuses a zip without the table's files, a line of another shape, and failed IO.
pub async fn run(table: &'static Table) -> anyhow::Result<()> {
    let config = ExportConfig::from_env(table)?;
    // The handoff lives in the work store: the run that wrote it reads it back, inside AWS.
    let work = match &config.output {
        OutputSink::R2Object(_) => Some(
            R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?)
                .await
                .context("failed to configure the work store for the handoff")?,
        ),
        OutputSink::LocalPath(_) => None,
    };
    if let Some(work) = &work {
        if already_exported_in(&config.output, work).await? {
            write_summary(&config, None)?;
            tracing::info!(output = %config.output.describe(), "the juso handoff already exists; nothing to do");
            return Ok(());
        }
    }
    let report = export_handoff(&config, work.as_ref()).await?;
    tracing::info!(
        table = table.contract.table_name.as_str(),
        input_row_count = report.input_row_count,
        output_row_count = report.output_row_count,
        rejected_row_count = report.rejected_row_reasons.values().sum::<u64>(),
        elapsed_milliseconds = report.elapsed_milliseconds,
        "juso Silver handoff export succeeded"
    );
    Ok(())
}

#[derive(Clone)]
struct ExportConfig {
    table: &'static Table,
    /// A month's zip, or the daily changes' zips, oldest first.
    inputs: Vec<InputSource>,
    changes: bool,
    /// How many of the days, the first ones, are from before the month they are laid on: only the addresses they end are
    /// read of them.
    before: usize,
    /// The two-digit codes of the 시도 a month's zip holds, each and no other; none for the days.
    sido: Option<BTreeSet<String>>,
    output: OutputSink,
    summary_path: Option<PathBuf>,
    source_snapshot_id: String,
}

impl ExportConfig {
    fn from_env(table: &'static Table) -> anyhow::Result<Self> {
        let name = |suffix: &str| format!("{}_{suffix}", table.env_prefix);
        let given = settings::load_args(
            [
                "INPUT_PATH",
                "INPUT_OBJECT_KEY",
                "CHANGE_LIST_PATH",
                "CHANGES_BEFORE",
                "OUTPUT_PATH",
                "OUTPUT_OBJECT_KEY",
                "SOURCE_SNAPSHOT_ID",
                "SUMMARY_PATH",
                "SIDO",
            ]
            .map(|suffix| setting(&name(suffix))),
        )?;
        let changes = given.optional(&name("CHANGE_LIST_PATH"));
        let inputs = match &changes {
            Some(list) => listed_objects(Path::new(list))?,
            None => vec![match one_of_path_or_key(
                &given,
                &name("INPUT_PATH"),
                &name("INPUT_OBJECT_KEY"),
            )? {
                PathOrKey::Path(path) => InputSource::LocalPath(path),
                PathOrKey::Key(key) => InputSource::R2Object(key),
            }],
        };
        let sido = match &changes {
            Some(_) => None,
            None => Some(
                given
                    .required(&name("SIDO"))?
                    .split(',')
                    .map(str::to_owned)
                    .collect(),
            ),
        };
        let output =
            match one_of_path_or_key(&given, &name("OUTPUT_PATH"), &name("OUTPUT_OBJECT_KEY"))? {
                PathOrKey::Path(path) => OutputSink::LocalPath(path),
                PathOrKey::Key(key) => OutputSink::R2Object(key),
            };
        Ok(Self {
            table,
            inputs,
            changes: changes.is_some(),
            before: given
                .optional(&name("CHANGES_BEFORE"))
                .map_or(Ok(0), |days| days.parse())
                .context("the days before the month are not a count")?,
            sido,
            output,
            summary_path: given.optional(&name("SUMMARY_PATH")).map(PathBuf::from),
            source_snapshot_id: given.required(&name("SOURCE_SNAPSHOT_ID"))?,
        })
    }
}

/// The object a row was read from (derived, never passed).
fn source_record_id(input: &InputSource) -> String {
    match input {
        InputSource::R2Object(key) => key.clone(),
        InputSource::LocalPath(path) => path.display().to_string(),
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ExportReport {
    /// The two-digit 시도 codes of the lines read.
    sido: BTreeSet<String>,
    input_row_count: u64,
    output_row_count: u64,
    rejected_row_reasons: BTreeMap<String, u64>,
    output_bytes: u64,
    elapsed_milliseconds: u128,
}

async fn export_handoff(
    config: &ExportConfig,
    work: Option<&R2ObjectStorage>,
) -> anyhow::Result<ExportReport> {
    refuse_existing_outputs(&config.output, config.summary_path.as_deref())?;
    let reader = if config.inputs.iter().any(InputSource::is_r2) {
        Some(bronze_reader()?)
    } else {
        None
    };
    let mut sources = Vec::with_capacity(config.inputs.len());
    for input in &config.inputs {
        sources.push((
            source_record_id(input),
            open_source(input, reader.as_ref()).await?,
        ));
    }
    let sink = open_sink(&config.output, work).await?;
    let owned = config.clone();
    let report = tokio::task::spawn_blocking(move || convert(sources, sink, &owned))
        .await
        .context("failed to join the juso conversion")??;
    write_summary(config, Some(&report))?;
    Ok(report)
}

fn convert(
    sources: Vec<(String, SeekableSource)>,
    mut sink: HandoffSink,
    config: &ExportConfig,
) -> anyhow::Result<ExportReport> {
    let started = Instant::now();
    let contract = config.table.contract;
    ensure!(
        config.output.describe().ends_with(HANDOFF_SUFFIX),
        "a juso handoff is Parquet ({HANDOFF_SUFFIX}), not {}",
        config.output.describe()
    );
    let key = contract
        .current_row_latest()
        .context("a juso table keeps the latest row of a key")?
        .key
        .join(", ");
    // An address's ending and what it last was are two rows.
    let of = format!("{key}, state IS NOT DISTINCT FROM '{ENDED}'");
    let removal =
        silver_changes::removal_column(contract).context("a juso table marks a vanished key")?;
    let columns: Vec<String> = contract
        .columns
        .iter()
        .map(|column| {
            let value = match column.name {
                "sigungu_code" => "substr(road_address_management_no, 1, 5)".to_owned(),
                "road_code" => "substr(road_address_management_no, 9, 7)".to_owned(),
                // The reason of the change that first named the key.
                "source_record_id" => format!(
                    "source_record_id || coalesce('#' || first_value(reason) OVER (PARTITION BY {of} ORDER BY line_no), '')"
                ),
                "source_snapshot_id" => literal(&config.source_snapshot_id),
                "ingested_at_utc" => {
                    format!("TIMESTAMP '{}'", Utc::now().format("%Y-%m-%d %H:%M:%S"))
                }
                name if name == removal => "state".to_owned(),
                name => name.to_owned(),
            };
            format!("{value} AS {}", column.name)
        })
        .collect();
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let connection = stage.connection();
    connection.execute_batch(LINES)?;
    let mut report = read(connection, sources, config)?;
    if let Some(sido) = &config.sido {
        ensure!(
            report.sido == *sido,
            "the zip holds lines of the 시도 {:?}, and those of its month are {sido:?}",
            report.sido
        );
    }
    let handoff = stage.directory().join("handoff.parquet");
    connection
        .execute_batch(&format!(
            "COPY (SELECT {} FROM lines \
             QUALIFY row_number() OVER (PARTITION BY {of} ORDER BY line_no DESC) = 1 \
             ORDER BY {}) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
            columns.join(", "),
            contract.sort_order.join(", "),
            sql_path(&handoff)?,
        ))
        .context("DuckDB failed to write the juso Parquet handoff")?;
    let (lines, rows): (i64, i64) = connection.query_row(
        &format!(
            "SELECT (SELECT count(*) FROM lines), (SELECT count(*) FROM '{}')",
            sql_path(&handoff)?
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    report.output_row_count = u64::try_from(rows)?;
    if lines > rows {
        report.rejected_row_reasons.insert(
            Reason::DUPLICATE_KEY.name().to_owned(),
            u64::try_from(lines - rows)?,
        );
    }
    // The provider's days without a change of the table are changes of nothing; a month without a row is none.
    ensure!(
        config.changes || rows > 0,
        "the zip gave no row of {} at all; {} lines were read",
        contract.table_name,
        report.input_row_count
    );
    let mut written = fs::File::open(&handoff).context("failed to open the Parquet handoff")?;
    std::io::copy(&mut written, &mut sink).context("failed to write the Parquet handoff")?;
    drop(written);
    drop(stage);
    report.output_bytes = sink.finish()?;
    report.elapsed_milliseconds = started.elapsed().as_millis();
    Ok(report)
}

/// The table's lines of a month's zip or of the days, zip after zip as given, into `lines`. What cannot be read is told
/// all at once: the days are read by the thousand, and a run that stopped at its first one would tell one a run.
fn read(
    connection: &Connection,
    sources: Vec<(String, SeekableSource)>,
    config: &ExportConfig,
) -> anyhow::Result<ExportReport> {
    let mut report = ExportReport::default();
    let mut appender = connection.appender("lines")?;
    let mut line_no = 0_i64;
    let mut refused: Vec<String> = Vec::new();
    // What the log tells of the days whose lines give no row: the zips without the table's file, and the older days'
    // changes by reason.
    let mut without: Vec<String> = Vec::new();
    let mut passed: BTreeMap<String, u64> = BTreeMap::new();
    for (index, (record, source)) in sources.into_iter().enumerate() {
        let before = index < config.before;
        let opened = zip::ZipArchive::new(source)
            .context("failed to open the zip")
            .and_then(|zip| Ok((members(&zip, config.table, config.changes)?, zip)));
        let Ok((names, mut zip)) =
            opened.map_err(|error| refused.push(format!("{record}: {error:#}")))
        else {
            continue;
        };
        if names.is_empty() {
            without.push(record.clone());
        }
        for name in names {
            let mut lines = BufReader::new(zip.by_name(&name)?);
            let mut raw = Vec::new();
            while lines.read_until(b'\n', &mut raw)? > 0 {
                let (line, _, _) = encoding_rs::EUC_KR.decode(&raw);
                let line = line.trim_end_matches(['\r', '\n']).to_owned();
                raw.clear();
                if line.is_empty() || (config.changes && line == NOTHING) {
                    continue;
                }
                line_no += 1;
                let cells: Vec<&str> = line.split('|').map(str::trim).collect();
                // An older day is read for what it ends, and its other reasons end nothing.
                if let Some(other) = cells
                    .get(config.table.reason)
                    .filter(|reason| before && is_code(reason, 2) && **reason != "63")
                {
                    *passed.entry((*other).to_owned()).or_insert(0) += 1;
                    continue;
                }
                let Ok((read, reason, removed)) = state(config.table, &cells, config.changes)
                    .map_err(|e| {
                        refused.push(format!("{record}: line {line_no}, in {name}: {e:#}"))
                    })
                else {
                    continue;
                };
                let mut reject = |why: &str| {
                    *report
                        .rejected_row_reasons
                        .entry(why.to_owned())
                        .or_insert(0) += 1;
                };
                if read.is_none() || (removed && reason != Some("63")) {
                    reject(NO_LOT);
                }
                let mut rows = Vec::with_capacity(2);
                if let Some(read) = read.filter(|_| !before) {
                    rows.push((read, removed.then_some(REMOVED)));
                }
                if config.table.keeps_ended && reason == Some("63") {
                    match (config.table.read)(&cells) {
                        Ok(last) => rows.push((last, Some(ENDED))),
                        Err(why) => reject(why),
                    }
                }
                let sido = &cells[1][..2];
                if !rows.is_empty() && !report.sido.contains(sido) {
                    report.sido.insert(sido.to_owned());
                }
                for (read, state) in rows {
                    appender.append_row(params![
                        read.number,
                        read.pnu,
                        read.road_name,
                        read.underground,
                        read.building_main_no,
                        read.building_sub_no,
                        state,
                        record,
                        reason,
                        line_no,
                    ])?;
                }
            }
        }
    }
    tracing::info!(zips_without_the_table = ?without, older_changes_by_reason = ?passed, "the zips were read");
    ensure!(
        refused.is_empty(),
        "{} zips or lines cannot be read, the first of them:\n{}",
        refused.len(),
        refused[..refused.len().min(REFUSALS_TOLD)].join("\n")
    );
    appender.flush().context("failed to append the lines")?;
    report.input_row_count = u64::try_from(line_no)?;
    Ok(report)
}

/// The table's files in a zip: of a month's, one for every 시도 the zip has a file of; of a day's, one or none.
fn members<S: std::io::Read + std::io::Seek>(
    zip: &zip::ZipArchive<S>,
    table: &Table,
    changes: bool,
) -> anyhow::Result<Vec<String>> {
    let names = zip
        .file_names()
        .map(|name| name.map(std::borrow::Cow::into_owned))
        .collect::<Result<Vec<String>, _>>()
        .context("failed to decode its member names")?;
    if changes {
        let found: Vec<String> = names
            .into_iter()
            .filter(|name| name.to_uppercase().contains(table.changes))
            .collect();
        ensure!(
            found.len() < 2,
            "{} members of {}",
            found.len(),
            table.changes
        );
        return Ok(found);
    }
    let sido = |of: &Table| -> BTreeSet<String> {
        names
            .iter()
            .filter_map(|name| of.sido(name))
            .map(str::to_owned)
            .collect()
    };
    let own = sido(table);
    ensure!(
        !own.is_empty() && sido(&ROAD_ADDRESS) == sido(&RELATED_LOT),
        "the files of the two tables are not of the same 시도: {names:?}"
    );
    Ok(names
        .into_iter()
        .filter(|name| table.converts_member(name))
        .collect())
}

/// What a line says of its key now: its row, why it changed, and whether it is gone. No row: a further lot without a
/// number, which names no key.
#[allow(clippy::type_complexity)]
fn state<'a>(
    table: &Table,
    cells: &[&'a str],
    changes: bool,
) -> anyhow::Result<(Option<Line>, Option<&'a str>, bool)> {
    ensure!(
        cells.len() > table.reason && is_code(cells[0], 26) && is_code(cells[1], 10),
        "{} columns are no line of the table",
        cells.len()
    );
    let reason = cells[table.reason];
    let refused = |why: &str| anyhow::anyhow!("the line is refused: {why}");
    match reason {
        "63" if changes => match (table.end)(cells) {
            Ok(line) => Ok((Some(line), Some(reason), true)),
            Err(NO_LOT) => Ok((None, Some(reason), true)),
            Err(why) => Err(refused(why)),
        },
        // 신규, 수정: the line is the row, whole.
        "31" | "34" if changes => match (table.read)(cells) {
            Ok(line) => Ok((Some(line), Some(reason), false)),
            // The address is on no lot now: it has no row, and the one it had is ended.
            Err(NO_LOT) => Ok(((table.end)(cells).ok(), Some(reason), true)),
            Err(why) => Err(refused(why)),
        },
        "" if !changes => match (table.read)(cells) {
            Ok(line) => Ok((Some(line), None, false)),
            Err(NO_LOT) => Ok((None, None, false)),
            Err(why) => Err(refused(why)),
        },
        other => bail!("the unknown reason {other:?}"),
    }
}

/// A line of either table; its 시군구 and road codes are in its number.
struct Line {
    number: String,
    pnu: String,
    road_name: Option<String>,
    underground: Option<bool>,
    building_main_no: Option<i32>,
    building_sub_no: Option<i32>,
}

fn is_code(value: &str, width: usize) -> bool {
    value.len() == width && value.bytes().all(|b| b.is_ascii_digit())
}

fn number(
    value: &str,
    within: RangeInclusive<i32>,
    reason: &'static str,
) -> Result<i32, &'static str> {
    value
        .parse::<i32>()
        .ok()
        .filter(|value| within.contains(value))
        .ok_or(reason)
}

/// A building's 본번 and 부번: five digits each of the 도로명관리번호, and a motorway's 본번 passes 9999.
fn building_numbers(main: &str, sub: &str) -> Result<(i32, i32), &'static str> {
    let reason = "invalid_building_number";
    Ok((
        number(main, 1..=99_999, reason)?,
        number(sub, 0..=99_999, reason)?,
    ))
}

/// The PNU of a line's lot, which both tables write in the same columns: the 법정동's ten digits, the 산 digit
/// (0 → 1, 1 → 2) and the lot numbers.
fn pnu(cells: &[&str]) -> Result<String, &'static str> {
    let land = match cells[6] {
        "0" => '1',
        "1" => '2',
        _ => return Err("invalid_mountain_flag"),
    };
    let main = match number(cells[7], 0..=9999, "invalid_lot_number")? {
        0 => return Err(NO_LOT),
        main => main,
    };
    let sub = number(cells[8], 0..=9999, "invalid_lot_number")?;
    Ok(format!("{}{land}{main:04}{sub:04}", cells[1]))
}

/// An address's line.
fn road_address(cells: &[&str]) -> Result<Line, &'static str> {
    let road_name = cells[10];
    if road_name.is_empty() {
        return Err("no_road_name");
    }
    let (main, sub) = building_numbers(cells[12], cells[13])?;
    Ok(Line {
        number: cells[0].to_owned(),
        pnu: pnu(cells)?,
        road_name: Some(road_name.to_owned()),
        // 0 지상, 1 지하, 2 공중, 3 수상.
        underground: Some(match cells[11] {
            "1" => true,
            "0" | "2" | "3" => false,
            _ => return Err("invalid_underground"),
        }),
        building_main_no: Some(main),
        building_sub_no: Some(sub),
    })
}

/// The line that ends an address: its number alone is read again (the compare repeats the row it ends), and a lot the
/// line can no longer name is not asked.
fn ended_address(cells: &[&str]) -> Result<Line, &'static str> {
    Ok(Line {
        number: cells[0].to_owned(),
        pnu: "-".to_owned(),
        road_name: Some("-".to_owned()),
        underground: Some(false),
        building_main_no: Some(0),
        building_sub_no: Some(0),
    })
}

/// A further lot's line, whether it begins or ends it: the lot is in its key.
fn related_lot(cells: &[&str]) -> Result<Line, &'static str> {
    Ok(Line {
        number: cells[0].to_owned(),
        pnu: pnu(cells)?,
        road_name: None,
        underground: None,
        building_main_no: None,
        building_sub_no: None,
    })
}

/// The summary `land::export_rows` reads: the outcome, the snapshot id and the rows.
fn write_summary(config: &ExportConfig, report: Option<&ExportReport>) -> anyhow::Result<()> {
    let Some(path) = &config.summary_path else {
        return Ok(());
    };
    let summary = match report {
        Some(report) => json!({
            "schema_version": SUMMARY_SCHEMA_VERSION,
            "outcome": "converted",
            "status": "ready",
            "source": {
                "inputs": config.inputs.iter().map(InputSource::describe).collect::<Vec<_>>(),
                "sido": report.sido,
                "source_snapshot_id": config.source_snapshot_id,
                "input_row_count": report.input_row_count,
            },
            "output": {
                "destination": config.output.describe(),
                "contract": config.table.contract.table_name,
                "row_count": report.output_row_count,
                "bytes": report.output_bytes,
            },
            "rejected_row_count": report.rejected_row_reasons.values().sum::<u64>(),
            "rejected_row_reasons": report.rejected_row_reasons,
            "performance": { "elapsed_milliseconds": report.elapsed_milliseconds },
        }),
        None => json!({
            "schema_version": SUMMARY_SCHEMA_VERSION,
            "outcome": "already_present",
            "status": "ready",
            "source": {
                "inputs": config.inputs.iter().map(InputSource::describe).collect::<Vec<_>>(),
                "source_snapshot_id": config.source_snapshot_id,
            },
            "output": {
                "destination": config.output.describe(),
                "contract": config.table.contract.table_name,
            },
            "measurements_absent_because": "the handoff already exists and this run did not rebuild it",
        }),
    };
    write_json(path, &summary)
}

fn write_json(path: &Path, value: &serde_json::Value) -> anyhow::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    fs::write(path, format!("{}\n", serde_json::to_string_pretty(value)?))
        .with_context(|| format!("failed to write {}", path.display()))
}

#[cfg(test)]
#[path = "juso_road_address_silver_export_tests.rs"]
mod tests;
