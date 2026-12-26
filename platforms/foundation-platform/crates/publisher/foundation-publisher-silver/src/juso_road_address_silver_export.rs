//! Road addresses to a Silver Parquet handoff: one 시도 zip of the 주소정보 전자지도 base, or the daily changes after it.
//!
//! The base lands once per 시도 zip in Bronze (`jusogokr__electronic_map_base`), each zip one
//! `<시도코드>/` folder with the layers of `juso-electronic-map.contract.json` `base.layers`. This
//! export reads two of them, attributes only (no geometry): every building of `building`
//! (`TL_SPBD_BULD`) and the road names of `road_section` (`TL_SPRD_MANAGE`). The DBFs stream from
//! the archive record by record into a `DuckDB` stage (no `.cpg`; the text is CP949), which joins
//! each building to its road's name by its 시군구 and road code, makes the parcel's PNU from its lot
//! number, folds an address's buildings into its one row, and writes one Parquet handoff in the work store,
//! as the land exports do. The Silver refresh runs it once per 시도 of a release (`land::export_environment`).
//!
//! The daily changes (`jusogokr__road_address_korean`, a zip a day) are read together, in the order given: the last
//! line of an address in [`CHANGES_TABLE`] is what it is now, whole, or that it is gone.

use std::{
    collections::BTreeMap,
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
use foundation_shapefile::for_each_dbf_record;
use lakehouse_domain::SILVER_JUSO_ROAD_ADDRESS;
use serde::Deserialize;
use serde_json::{json, Map as JsonMap, Value as JsonValue};

use crate::data_go_kr_file_data_stage::literal;
use crate::duckdb_parquet_stage::{sql_path, DuckDbParquetStage};
use crate::silver_changes::{self, REMOVED};
use crate::silver_handoff_io::{
    already_exported_in, bronze_reader, one_of_path_or_key, open_sink, open_source,
    refuse_existing_outputs, HandoffSink, InputSource, OutputSink, PathOrKey, SeekableSource,
};
use foundation_shared_kernel::settings::{self, setting};

/// The source contract, embedded once: the collector lands the base by the same bytes.
pub const CONTRACT_JSON: &str = include_str!(
    "../../../../datasets/sources/juso-electronic-map-bulk/juso-electronic-map.contract.json"
);
/// The environment names the Silver refresh sets for one object (`land::export_environment`).
pub const ENV_PREFIX: &str = "FOUNDATION_PLATFORM_JUSO_ROAD_ADDRESS";
/// The handoff's form, which the lane's contract states (`handoff_suffix`).
pub const HANDOFF_SUFFIX: &str = ".parquet";
const SUMMARY_SCHEMA_VERSION: &str =
    "foundation-platform.juso_road_address_silver_handoff_export.v1";
/// No `.cpg` ships with the layers; the DBF language driver is 0 and the text is CP949.
const DBF_ENCODING: &str = "cp949";
/// What both sources fill: an address as one line of its source wrote it, in reading order.
const LINES: &str =
    "CREATE TABLE lines (road_address_management_no VARCHAR, pnu VARCHAR, road_name VARCHAR, \
    underground BOOLEAN, building_main_no INTEGER, building_sub_no INTEGER, removed BOOLEAN, \
    source_record_id VARCHAR, reason VARCHAR, line_no BIGINT)";
const ROADS: &str =
    "CREATE TABLE roads (sigungu_code VARCHAR, road_code VARCHAR, road_name VARCHAR)";
/// The daily changes' table of addresses, one line an address: CP949, `|` between columns, no header. Their other table
/// (`TH_SGCO_RNADR_LNBR`, an address's further lots) is not read: the base holds the first lot alone, so the rows would
/// know the further lots of the addresses that changed since, and of no other.
const CHANGES_TABLE: &str = "TH_SGCO_RNADR_MST";
/// The columns of a [`CHANGES_TABLE`] line up to the last one read, the reason of the change.
const CHANGE_COLUMNS: usize = 21;
/// Why a line has no row: its lot's 본번 is 0.
const NO_LOT: &str = "no_lot_number";

/// Whether a ZIP member is the one this export converts: the building layer's `.shp` in a
/// `<시도코드>/` folder (the Silver refresh's one member per object; the road layer is read beside it).
#[must_use]
pub fn converts_member(name: &str) -> bool {
    layers().is_ok_and(|layers| layers.member(name, &layers.building, "shp").is_some())
}

/// The two layers' names, from the contract's `base.layers`.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Layers {
    building: String,
    road_section: String,
}

impl Layers {
    /// `<folder>/<layer>.<extension>` when `name` is that member of a five-digit 시도 folder: the folder.
    fn member<'a>(&self, name: &'a str, layer: &str, extension: &str) -> Option<&'a str> {
        let folder = name.strip_suffix(&format!("/{layer}.{extension}"))?;
        (folder.len() == 5 && folder.bytes().all(|b| b.is_ascii_digit())).then_some(folder)
    }
}

fn layers() -> anyhow::Result<Layers> {
    #[derive(Deserialize)]
    struct Contract {
        base: Base,
    }
    #[derive(Deserialize)]
    struct Base {
        layers: BTreeMap<String, String>,
    }
    let contract: Contract =
        serde_json::from_str(CONTRACT_JSON).context("the juso contract's base is not valid")?;
    let layer = |kind: &str| {
        contract
            .base
            .layers
            .get(kind)
            .cloned()
            .with_context(|| format!("the juso contract's base.layers has no {kind}"))
    };
    Ok(Layers {
        building: layer("building")?,
        road_section: layer("road_section")?,
    })
}

/// Exports one 시도 zip's road addresses.
///
/// # Errors
/// Refuses a base zip without the two layers, an address on two lots, a change line of another shape, and failed IO.
pub async fn run() -> anyhow::Result<()> {
    let config = ExportConfig::from_env()?;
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
            tracing::info!(output = %config.output.describe(), "juso road address handoff already exists; nothing to do");
            return Ok(());
        }
    }
    let report = export_handoff(&config, work.as_ref()).await?;
    tracing::info!(
        folder = %report.folder,
        input_row_count = report.input_row_count,
        output_row_count = report.output_row_count,
        rejected_row_count = report.rejected_row_reasons.values().sum::<u64>(),
        elapsed_milliseconds = report.elapsed_milliseconds,
        "juso road address Silver handoff export succeeded"
    );
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExportConfig {
    /// The base zip, or the daily changes' zips, oldest first.
    inputs: Vec<InputSource>,
    changes: bool,
    output: OutputSink,
    summary_path: Option<PathBuf>,
    source_snapshot_id: String,
}

impl ExportConfig {
    fn from_env() -> anyhow::Result<Self> {
        let name = |suffix: &str| format!("{ENV_PREFIX}_{suffix}");
        let given = settings::load_args(
            [
                "INPUT_PATH",
                "INPUT_OBJECT_KEY",
                "CHANGE_OBJECT_KEYS",
                "OUTPUT_PATH",
                "OUTPUT_OBJECT_KEY",
                "SOURCE_SNAPSHOT_ID",
                "SUMMARY_PATH",
            ]
            .map(|suffix| setting(&name(suffix))),
        )?;
        let changes = given.optional(&name("CHANGE_OBJECT_KEYS"));
        let inputs = match &changes {
            Some(keys) => keys
                .lines()
                .map(|key| InputSource::R2Object(key.to_owned()))
                .collect(),
            None => vec![match one_of_path_or_key(
                &given,
                &name("INPUT_PATH"),
                &name("INPUT_OBJECT_KEY"),
            )? {
                PathOrKey::Path(path) => InputSource::LocalPath(path),
                PathOrKey::Key(key) => InputSource::R2Object(key),
            }],
        };
        let output =
            match one_of_path_or_key(&given, &name("OUTPUT_PATH"), &name("OUTPUT_OBJECT_KEY"))? {
                PathOrKey::Path(path) => OutputSink::LocalPath(path),
                PathOrKey::Key(key) => OutputSink::R2Object(key),
            };
        Ok(Self {
            inputs,
            changes: changes.is_some(),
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
    folder: String,
    input_row_count: u64,
    road_count: u64,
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
        .context("failed to join the juso road address conversion")??;
    write_summary(config, Some(&report))?;
    Ok(report)
}

fn convert(
    sources: Vec<(String, SeekableSource)>,
    mut sink: HandoffSink,
    config: &ExportConfig,
) -> anyhow::Result<ExportReport> {
    let started = Instant::now();
    ensure!(
        config.output.describe().ends_with(HANDOFF_SUFFIX),
        "a juso road address handoff is Parquet ({HANDOFF_SUFFIX}), not {}",
        config.output.describe()
    );
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let connection = stage.connection();
    connection.execute_batch(LINES)?;
    let mut report = if config.changes {
        read_changes(connection, sources)?
    } else {
        read_base(connection, sources)?
    };
    let handoff = stage.directory().join("handoff.parquet");
    connection
        .execute_batch(&format!(
            "COPY (SELECT pnu, road_address_management_no, substr(road_address_management_no, 1, 5) AS sigungu_code, \
             substr(road_address_management_no, 9, 7) AS road_code, road_name, underground, building_main_no, \
             building_sub_no, source_record_id || coalesce('#' || first_value(reason) OVER (\
             PARTITION BY road_address_management_no ORDER BY line_no), '') AS source_record_id, {snapshot} AS source_snapshot_id, \
             TIMESTAMP '{ingested}' AS ingested_at_utc, CASE WHEN removed THEN '{REMOVED}' END AS {removal} \
             FROM lines QUALIFY row_number() OVER (PARTITION BY road_address_management_no ORDER BY line_no DESC) = 1 \
             ORDER BY pnu, road_address_management_no) TO '{path}' (FORMAT parquet, COMPRESSION zstd)",
            removal = silver_changes::removal_column(&SILVER_JUSO_ROAD_ADDRESS)
                .context("the road addresses keep no removal marker")?,
            snapshot = literal(&config.source_snapshot_id),
            ingested = Utc::now().format("%Y-%m-%d %H:%M:%S"),
            path = sql_path(&handoff)?,
        ))
        .context("DuckDB failed to write the juso road address Parquet handoff")?;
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
    // The provider's days without an address's change are changes of nothing; a 시도 without an address is none.
    ensure!(
        config.changes || rows > 0,
        "{} produced no road address at all; {} buildings were read",
        report.folder,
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

/// The base zip's buildings into `lines`, each with its road's name.
fn read_base(
    connection: &Connection,
    sources: Vec<(String, SeekableSource)>,
) -> anyhow::Result<ExportReport> {
    let Ok([(record, source)]) = <[_; 1]>::try_from(sources) else {
        bail!("a base export reads one zip");
    };
    let layers = layers()?;
    let mut zip = zip::ZipArchive::new(source).context("failed to open the juso base zip")?;
    let names = member_names(&zip)?;
    let folders: Vec<&str> = names
        .iter()
        .filter_map(|name| layers.member(name, &layers.building, "shp"))
        .collect();
    let [folder] = folders.as_slice() else {
        bail!(
            "the zip holds {} <시도코드>/{}.shp members, not one",
            folders.len(),
            layers.building
        );
    };
    let folder = (*folder).to_owned();
    connection.execute_batch(ROADS)?;
    let mut report = ExportReport {
        folder: folder.clone(),
        ..ExportReport::default()
    };
    {
        let roads = zip
            .by_name(&format!("{folder}/{}.dbf", layers.road_section))
            .with_context(|| format!("{folder} has no {}.dbf", layers.road_section))?;
        let mut appender = connection.appender("roads")?;
        report.road_count = for_each_dbf_record(roads, DBF_ENCODING, |row| {
            appender.append_row(params![
                text(&row, "SIG_CD"),
                text(&row, "RN_CD"),
                text(&row, "RN")
            ])?;
            Ok(())
        })?;
        appender.flush().context("failed to append the roads")?;
    }
    let mut rejected = BTreeMap::<String, u64>::new();
    {
        let buildings = zip
            .by_name(&format!("{folder}/{}.dbf", layers.building))
            .with_context(|| format!("{folder} has no {}.dbf", layers.building))?;
        let mut appender = connection.appender("lines")?;
        let mut line_no = 0_i64;
        report.input_row_count = for_each_dbf_record(buildings, DBF_ENCODING, |row| {
            line_no += 1;
            match base_address(&row) {
                Ok(address) => {
                    append(&mut appender, &address, None, false, &record, None, line_no)?
                }
                Err(reason) => *rejected.entry(reason.to_owned()).or_insert(0) += 1,
            }
            Ok(())
        })?;
        appender.flush().context("failed to append the buildings")?;
    }
    let two_lots: i64 = connection.query_row(
        "SELECT count(*) FROM (SELECT 1 FROM lines GROUP BY road_address_management_no \
         HAVING count(DISTINCT pnu) > 1)",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        two_lots == 0,
        "{folder}: the buildings of {two_lots} road addresses name more than one lot"
    );
    // A road's sections all carry its one name (no 시군구 and road code with two, measured on the
    // 202610 base); `min` keeps the read deterministic should one ever differ.
    connection.execute_batch(
        "CREATE TABLE road_names AS SELECT sigungu_code || road_code AS road, min(road_name) AS road_name \
         FROM roads WHERE road_name IS NOT NULL GROUP BY ALL; \
         UPDATE lines SET road_name = r.road_name FROM road_names r \
         WHERE r.road = substr(road_address_management_no, 1, 5) || substr(road_address_management_no, 9, 7);",
    )?;
    let unnamed = connection.execute("DELETE FROM lines WHERE road_name IS NULL", [])?;
    if unnamed > 0 {
        rejected.insert("no_road_name".to_owned(), u64::try_from(unnamed)?);
    }
    report.rejected_row_reasons = rejected;
    Ok(report)
}

/// The daily changes' address lines into `lines`, zip after zip as given.
fn read_changes(
    connection: &Connection,
    sources: Vec<(String, SeekableSource)>,
) -> anyhow::Result<ExportReport> {
    let mut report = ExportReport::default();
    let mut appender = connection.appender("lines")?;
    let mut line_no = 0_i64;
    for (record, source) in sources {
        let mut zip = zip::ZipArchive::new(source)
            .with_context(|| format!("failed to open the change zip {record}"))?;
        let names = member_names(&zip)?;
        let tables: Vec<&String> = names
            .iter()
            .filter(|name| name.to_uppercase().contains(CHANGES_TABLE))
            .collect();
        let name = match tables.as_slice() {
            // A day on which no address changed.
            [] => continue,
            [name] => *name,
            many => bail!("{record} holds {} {CHANGES_TABLE} members", many.len()),
        };
        let mut lines = BufReader::new(zip.by_name(name)?);
        let mut raw = Vec::new();
        while lines.read_until(b'\n', &mut raw)? > 0 {
            let (line, _, _) = encoding_rs::EUC_KR.decode(&raw);
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            raw.clear();
            if line.is_empty() {
                continue;
            }
            line_no += 1;
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let number = cells[0];
            ensure!(
                cells.len() >= CHANGE_COLUMNS && is_code(number, 26),
                "{record}: line {line_no} of the changes is no {CHANGES_TABLE} line ({} columns)",
                cells.len()
            );
            let change = cells[CHANGE_COLUMNS - 1];
            match change {
                // 폐지. The compare reads the number alone of it, and a marker repeats the row it ends.
                "63" => append(
                    &mut appender,
                    &Address::ended(number),
                    Some("-"),
                    true,
                    &record,
                    Some(change),
                    line_no,
                )?,
                // 신규, 수정: the line is the address, whole.
                "31" | "34" => match changed_address(&cells) {
                    Ok(address) => append(
                        &mut appender,
                        &address,
                        Some(cells[10]),
                        false,
                        &record,
                        Some(change),
                        line_no,
                    )?,
                    // The address is on no lot now: it has no row, and the one it had is ended.
                    Err(NO_LOT) => {
                        *report
                            .rejected_row_reasons
                            .entry(NO_LOT.to_owned())
                            .or_insert(0) += 1;
                        append(
                            &mut appender,
                            &Address::ended(number),
                            Some("-"),
                            true,
                            &record,
                            Some(change),
                            line_no,
                        )?;
                    }
                    Err(reason) => bail!("{record}: line {line_no} of the changes: {reason}"),
                },
                other => bail!(
                    "{record}: line {line_no} changes an address for the unknown reason {other:?}"
                ),
            }
        }
    }
    appender.flush().context("failed to append the changes")?;
    report.input_row_count = u64::try_from(line_no)?;
    Ok(report)
}

fn member_names<S: std::io::Read + std::io::Seek>(
    zip: &zip::ZipArchive<S>,
) -> anyhow::Result<Vec<String>> {
    zip.file_names()
        .map(|name| name.map(std::borrow::Cow::into_owned))
        .collect::<Result<_, _>>()
        .context("failed to decode the juso zip member names")
}

fn append(
    appender: &mut duckdb::Appender<'_>,
    address: &Address,
    road_name: Option<&str>,
    removed: bool,
    record: &str,
    reason: Option<&str>,
    line_no: i64,
) -> anyhow::Result<()> {
    Ok(appender.append_row(params![
        address.number,
        address.pnu,
        road_name,
        address.underground,
        address.building_main_no,
        address.building_sub_no,
        removed,
        record,
        reason,
        line_no,
    ])?)
}

/// A DBF cell as text: a character cell without its padding (blank is none), a number as written.
fn text(row: &JsonMap<String, JsonValue>, column: &str) -> Option<String> {
    match row.get(column)? {
        JsonValue::String(text) => Some(text.clone()),
        JsonValue::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// One address as a line of either source gives it; its 시군구 and road codes are in its number.
struct Address {
    number: String,
    pnu: String,
    underground: bool,
    building_main_no: i32,
    building_sub_no: i32,
}

impl Address {
    /// An address its change ended: only its number is read again, and a lot the line can no longer name is not asked.
    fn ended(number: &str) -> Self {
        Self {
            number: number.to_owned(),
            pnu: number.to_owned(),
            underground: false,
            building_main_no: 0,
            building_sub_no: 0,
        }
    }
}

fn is_code(value: &str, width: usize) -> bool {
    value.len() == width && value.bytes().all(|b| b.is_ascii_digit())
}

fn number(
    value: Option<&str>,
    within: RangeInclusive<i32>,
    reason: &'static str,
) -> Result<i32, &'static str> {
    value
        .and_then(|value| value.parse::<i32>().ok())
        .filter(|value| within.contains(value))
        .ok_or(reason)
}

/// A building's 본번 and 부번: five digits each of the 도로명관리번호, and a motorway's 본번 passes 9999.
fn building_numbers(main: Option<&str>, sub: Option<&str>) -> Result<(i32, i32), &'static str> {
    let reason = "invalid_building_number";
    Ok((
        number(main, 1..=99_999, reason)?,
        number(sub, 0..=99_999, reason)?,
    ))
}

/// The PNU of a lot: the 법정동's ten digits, the 산 digit (0 → 1, 1 → 2) and the lot numbers.
fn pnu(
    legal_dong: &str,
    mountain: Option<&str>,
    lot: (Option<&str>, Option<&str>),
) -> Result<String, &'static str> {
    let land = match mountain {
        Some("0") => '1',
        Some("1") => '2',
        _ => return Err("invalid_mountain_flag"),
    };
    let main = match number(lot.0, 0..=9999, "invalid_lot_number")? {
        0 => return Err(NO_LOT),
        main => main,
    };
    let sub = number(lot.1, 0..=9999, "invalid_lot_number")?;
    Ok(format!("{legal_dong}{land}{main:04}{sub:04}"))
}

/// One building's address, or the reason it is refused.
fn base_address(row: &JsonMap<String, JsonValue>) -> Result<Address, &'static str> {
    let cell = |column: &str| text(row, column);
    let digits = |column: &str, width: usize, reason: &'static str| {
        cell(column)
            .filter(|value| is_code(value, width))
            .ok_or(reason)
    };
    let sigungu = digits("SIG_CD", 5, "invalid_sigungu_code")?;
    let emd = digits("EMD_CD", 3, "invalid_emd_code")?;
    let ri = digits("LI_CD", 2, "invalid_ri_code")?;
    let road = digits("RN_CD", 7, "invalid_road_code")?;
    let place = digits("BULD_SE_CD", 1, "invalid_underground_flag")?;
    let (main, sub) = building_numbers(cell("BULD_MNNM").as_deref(), cell("BULD_SLNO").as_deref())?;
    Ok(Address {
        number: format!("{sigungu}{emd}{road}{place}{main:05}{sub:05}"),
        pnu: pnu(
            &format!("{sigungu}{emd}{ri}"),
            cell("MNTN_YN").as_deref(),
            (cell("LNBR_MNNM").as_deref(), cell("LNBR_SLNO").as_deref()),
        )?,
        underground: place == "1",
        building_main_no: main,
        building_sub_no: sub,
    })
}

/// A changed address's line, or the reason it is refused.
fn changed_address(cells: &[&str]) -> Result<Address, &'static str> {
    if !is_code(cells[1], 10) {
        return Err("invalid_legal_dong_code");
    }
    if cells[10].is_empty() {
        return Err("no_road_name");
    }
    let (building_main_no, building_sub_no) = building_numbers(Some(cells[12]), Some(cells[13]))?;
    Ok(Address {
        number: cells[0].to_owned(),
        pnu: pnu(cells[1], Some(cells[6]), (Some(cells[7]), Some(cells[8])))?,
        underground: cells[11] == "1",
        building_main_no,
        building_sub_no,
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
                "sido_folder": report.folder,
                "source_snapshot_id": config.source_snapshot_id,
                "input_row_count": report.input_row_count,
                "road_count": report.road_count,
            },
            "output": {
                "destination": config.output.describe(),
                "contract": SILVER_JUSO_ROAD_ADDRESS.table_name,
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
                "contract": SILVER_JUSO_ROAD_ADDRESS.table_name,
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
