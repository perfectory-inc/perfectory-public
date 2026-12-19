//! 주소정보 전자지도 base: one 시도 zip's road addresses to a Silver Parquet handoff.
//!
//! The base lands once per 시도 zip in Bronze (`jusogokr__electronic_map_base`), each zip one
//! `<시도코드>/` folder with the layers of `juso-electronic-map.contract.json` `base.layers`. This
//! export reads two of them, attributes only (no geometry): every building of `building`
//! (`TL_SPBD_BULD`) and the road names of `road_section` (`TL_SPRD_MANAGE`). The DBFs stream from
//! the archive record by record into a `DuckDB` stage (no `.cpg`; the text is CP949), which joins
//! each building to its road's name by its 시군구 and road code, makes the parcel's PNU from its lot
//! number, and writes one Parquet handoff in the work store, as the land exports do. The Silver
//! refresh runs it once per 시도 of a release (`land::export_environment`).

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use chrono::Utc;
use duckdb::params;
use foundation_outbox::{object_storage::WorkStoreSettings, R2ObjectStorage};
use foundation_shapefile::for_each_dbf_record;
use lakehouse_domain::SILVER_JUSO_ROAD_ADDRESS;
use serde::Deserialize;
use serde_json::{json, Map as JsonMap, Value as JsonValue};

use crate::data_go_kr_file_data_stage::literal;
use crate::duckdb_parquet_stage::{sql_path, DuckDbParquetStage};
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
const BUILDINGS: &str =
    "CREATE TABLE buildings (building_management_no VARCHAR, sigungu_code VARCHAR, \
    emd_code VARCHAR, ri_code VARCHAR, mountain BOOLEAN, lot_main INTEGER, lot_sub INTEGER, \
    road_code VARCHAR, underground BOOLEAN, building_main_no INTEGER, building_sub_no INTEGER)";
const ROADS: &str =
    "CREATE TABLE roads (sigungu_code VARCHAR, road_code VARCHAR, road_name VARCHAR)";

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
/// Refuses a zip without the two layers, an unreadable DBF, a repeated building, and failed IO.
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
    input: InputSource,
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
                "OUTPUT_PATH",
                "OUTPUT_OBJECT_KEY",
                "SOURCE_SNAPSHOT_ID",
                "SUMMARY_PATH",
            ]
            .map(|suffix| setting(&name(suffix))),
        )?;
        let input =
            match one_of_path_or_key(&given, &name("INPUT_PATH"), &name("INPUT_OBJECT_KEY"))? {
                PathOrKey::Path(path) => InputSource::LocalPath(path),
                PathOrKey::Key(key) => InputSource::R2Object(key),
            };
        let output =
            match one_of_path_or_key(&given, &name("OUTPUT_PATH"), &name("OUTPUT_OBJECT_KEY"))? {
                PathOrKey::Path(path) => OutputSink::LocalPath(path),
                PathOrKey::Key(key) => OutputSink::R2Object(key),
            };
        Ok(Self {
            input,
            output,
            summary_path: given.optional(&name("SUMMARY_PATH")).map(PathBuf::from),
            source_snapshot_id: given.required(&name("SOURCE_SNAPSHOT_ID"))?,
        })
    }

    /// The object this run opened (derived, never passed).
    fn source_record_id(&self) -> String {
        match &self.input {
            InputSource::R2Object(key) => key.clone(),
            InputSource::LocalPath(path) => path.display().to_string(),
        }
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
    let reader = if config.input.is_r2() {
        Some(bronze_reader()?)
    } else {
        None
    };
    let source = open_source(&config.input, reader.as_ref()).await?;
    let sink = open_sink(&config.output, work).await?;
    let owned = config.clone();
    let report = tokio::task::spawn_blocking(move || convert(source, sink, &owned))
        .await
        .context("failed to join the juso road address conversion")??;
    write_summary(config, Some(&report))?;
    Ok(report)
}

fn convert(
    source: SeekableSource,
    mut sink: HandoffSink,
    config: &ExportConfig,
) -> anyhow::Result<ExportReport> {
    let started = Instant::now();
    ensure!(
        config.output.describe().ends_with(HANDOFF_SUFFIX),
        "a juso road address handoff is Parquet ({HANDOFF_SUFFIX}), not {}",
        config.output.describe()
    );
    let layers = layers()?;
    let mut zip = zip::ZipArchive::new(source).context("failed to open the juso base zip")?;
    let names: Vec<String> = zip
        .file_names()
        .map(|name| name.map(std::borrow::Cow::into_owned))
        .collect::<Result<_, _>>()
        .context("failed to decode the juso base zip member names")?;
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
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let connection = stage.connection();
    connection.execute_batch(&format!("{BUILDINGS}; {ROADS};"))?;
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
        let mut appender = connection.appender("buildings")?;
        report.input_row_count = for_each_dbf_record(buildings, DBF_ENCODING, |row| {
            match building(&row) {
                Ok(b) => appender.append_row(params![
                    b.building_management_no,
                    b.sigungu_code,
                    b.emd_code,
                    b.ri_code,
                    b.mountain,
                    b.lot_main,
                    b.lot_sub,
                    b.road_code,
                    b.underground,
                    b.building_main_no,
                    b.building_sub_no,
                ])?,
                Err(reason) => *rejected.entry(reason.to_owned()).or_insert(0) += 1,
            }
            Ok(())
        })?;
        appender.flush().context("failed to append the buildings")?;
    }
    let repeated: i64 = connection.query_row(
        "SELECT count(*) - count(DISTINCT building_management_no) FROM buildings",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        repeated == 0,
        "{folder}: {repeated} buildings repeat a building management number"
    );
    // A road's sections all carry its one name (no 시군구 and road code with two, measured on the
    // 202610 base); `min` keeps the read deterministic should one ever differ.
    connection.execute_batch(
        "CREATE TABLE road_names AS SELECT sigungu_code, road_code, min(road_name) AS road_name \
         FROM roads WHERE road_name IS NOT NULL GROUP BY ALL",
    )?;
    let unnamed: i64 = connection.query_row(
        "SELECT count(*) FROM buildings b ANTI JOIN road_names r USING (sigungu_code, road_code)",
        [],
        |row| row.get(0),
    )?;
    if unnamed > 0 {
        rejected.insert("no_road_name".to_owned(), u64::try_from(unnamed)?);
    }
    let handoff = stage.directory().join("handoff.parquet");
    connection
        .execute_batch(&format!(
            "COPY (SELECT b.sigungu_code || b.emd_code || b.ri_code || CASE WHEN b.mountain THEN '2' ELSE '1' END \
             || lpad(CAST(b.lot_main AS VARCHAR), 4, '0') || lpad(CAST(b.lot_sub AS VARCHAR), 4, '0') AS pnu, \
             b.building_management_no, b.sigungu_code, b.road_code, r.road_name, b.underground, \
             b.building_main_no, b.building_sub_no, {record} AS source_record_id, \
             {snapshot} AS source_snapshot_id, TIMESTAMP '{ingested}' AS ingested_at_utc \
             FROM buildings b JOIN road_names r USING (sigungu_code, road_code) \
             ORDER BY pnu, building_management_no) \
             TO '{path}' (FORMAT parquet, COMPRESSION zstd)",
            record = literal(&config.source_record_id()),
            snapshot = literal(&config.source_snapshot_id),
            ingested = Utc::now().format("%Y-%m-%d %H:%M:%S"),
            path = sql_path(&handoff)?,
        ))
        .context("DuckDB failed to write the juso road address Parquet handoff")?;
    let rows: i64 = connection.query_row(
        &format!("SELECT count(*) FROM '{}'", sql_path(&handoff)?),
        [],
        |row| row.get(0),
    )?;
    report.output_row_count = u64::try_from(rows)?;
    report.rejected_row_reasons = rejected;
    ensure!(
        report.output_row_count > 0,
        "{folder} produced no road address at all; {} buildings were read",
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

/// A DBF cell as text: a character cell without its padding (blank is none), a number as written.
fn text(row: &JsonMap<String, JsonValue>, column: &str) -> Option<String> {
    match row.get(column)? {
        JsonValue::String(text) => Some(text.clone()),
        JsonValue::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// One building as the stage holds it.
struct Building {
    building_management_no: String,
    sigungu_code: String,
    emd_code: String,
    ri_code: String,
    mountain: bool,
    lot_main: i32,
    lot_sub: i32,
    road_code: String,
    underground: bool,
    building_main_no: i32,
    building_sub_no: i32,
}

/// One building's columns, or the reason it is refused.
fn building(row: &JsonMap<String, JsonValue>) -> Result<Building, &'static str> {
    let digits = |column: &str, width: usize, reason: &'static str| {
        text(row, column)
            .filter(|value| value.len() == width && value.bytes().all(|b| b.is_ascii_digit()))
            .ok_or(reason)
    };
    let number = |column: &str, low: i32, reason: &'static str| {
        text(row, column)
            .and_then(|value| value.parse::<i32>().ok())
            .filter(|value| (low..=9999).contains(value))
            .ok_or(reason)
    };
    Ok(Building {
        building_management_no: text(row, "BD_MGT_SN").ok_or("blank_building_management_no")?,
        sigungu_code: digits("SIG_CD", 5, "invalid_sigungu_code")?,
        emd_code: digits("EMD_CD", 3, "invalid_emd_code")?,
        ri_code: digits("LI_CD", 2, "invalid_ri_code")?,
        mountain: match text(row, "MNTN_YN").as_deref() {
            Some("0") => false,
            Some("1") => true,
            _ => return Err("invalid_mountain_flag"),
        },
        lot_main: number("LNBR_MNNM", 1, "invalid_lot_number")?,
        lot_sub: number("LNBR_SLNO", 0, "invalid_lot_number")?,
        road_code: digits("RN_CD", 7, "invalid_road_code")?,
        underground: text(row, "BULD_SE_CD").as_deref() == Some("1"),
        building_main_no: number("BULD_MNNM", 1, "invalid_building_number")?,
        building_sub_no: number("BULD_SLNO", 0, "invalid_building_number")?,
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
                "input": config.input.describe(),
                "sido_folder": report.folder,
                "source_record_id": config.source_record_id(),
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
                "input": config.input.describe(),
                "source_record_id": config.source_record_id(),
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
