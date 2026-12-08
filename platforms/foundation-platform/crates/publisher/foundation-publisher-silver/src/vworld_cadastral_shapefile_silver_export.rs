//! `VWorld` cadastral zipped shapefiles to Silver rows.
//!
//! The JSONL handoff command, and the rows of one collected ZIP for the publisher's own load
//! (`parcel_boundaries_stage`, root ADR-0631).

use std::{
    collections::BTreeMap,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{bail, Context};
use chrono::{DateTime, Utc};
use collection_domain::VWorldCadastralDedupedFeature;
use flate2::{write::GzEncoder, Compression as GzipCompression};
use foundation_outbox::R2ObjectStorage;
use foundation_shapefile::{ShapefileMetadata, ZipShapefileReader};
use foundation_shared_kernel::Pnu;
use lakehouse_application::{
    build_vworld_cadastral_silver_parcel_boundary_handoff,
    normalize_vworld_cadastral_silver_parcel_boundary_rows, VWorldCadastralSilverParcelBoundaryRow,
    VWorldCadastralSilverParcelBoundaryRowsInput,
};
use serde_json::json;

use crate::silver_handoff_io::{
    already_exported, one_of_path_or_key, open_sink, open_source, refuse_existing_outputs,
    utc_setting, HandoffSink, InputSource, OutputSink, PathOrKey, PendingOutput, SeekableSource,
    GZIP_LEVEL,
};
use foundation_shared_kernel::settings::{self, setting};

const INPUT_PATH_ENV: &str = "FOUNDATION_PLATFORM_VWORLD_CADASTRAL_SHAPEFILE_INPUT_PATH";
const OUTPUT_PATH_ENV: &str = "FOUNDATION_PLATFORM_VWORLD_CADASTRAL_SHAPEFILE_OUTPUT_PATH";
const SUMMARY_PATH_ENV: &str = "FOUNDATION_PLATFORM_VWORLD_CADASTRAL_SHAPEFILE_SUMMARY_PATH";
const SOURCE_SNAPSHOT_ID_ENV: &str =
    "FOUNDATION_PLATFORM_VWORLD_CADASTRAL_SHAPEFILE_SOURCE_SNAPSHOT_ID";
const VALID_FROM_UTC_ENV: &str = "FOUNDATION_PLATFORM_VWORLD_CADASTRAL_SHAPEFILE_VALID_FROM_UTC";
const INPUT_OBJECT_KEY_ENV: &str =
    "FOUNDATION_PLATFORM_VWORLD_CADASTRAL_SHAPEFILE_INPUT_OBJECT_KEY";
const OUTPUT_OBJECT_KEY_ENV: &str =
    "FOUNDATION_PLATFORM_VWORLD_CADASTRAL_SHAPEFILE_OUTPUT_OBJECT_KEY";

/// What the run did, in the summary rather than in a sentence.
///
/// A caller that wants to tally converted against skipped had only the log to read, and the log
/// says both outcomes at `info`. The national run set `RUST_LOG=warn`, so it printed neither, and
/// every object it skipped was tallied as converted — the run reported converting 255 objects it
/// had not touched. A field the caller reads cannot be turned off by the level the caller chose
/// for its own noise.
const OUTCOME_CONVERTED: &str = "converted";
const OUTCOME_ALREADY_PRESENT: &str = "already_present";

/// Spelled once so the two summaries a run can write cannot claim different shapes.
const SUMMARY_SCHEMA_VERSION: &str =
    "foundation-platform.vworld_cadastral_shapefile_silver_handoff_export.v1";

/// Runs one `VWorld` cadastral shapefile ZIP to Silver JSONL handoff conversion.
///
/// Either end may be a local path or an R2 object key. With keys on both, the archive is read
/// by ranged request and the handoff is uploaded as it is produced, so a national extract
/// never lands on a disk — the run that produced 45.7 GB of intermediate JSONL staged all of
/// it, and routed it through a laptop on the way.
///
/// # Errors
///
/// Returns an error when configuration, source validation, normalization, or publishing the
/// output fails.
pub async fn run() -> anyhow::Result<()> {
    let config = ExportConfig::from_env()?;

    // Offered every object on every run, the way the loader is offered every batch. Whether this
    // one is already done is answered by the bucket rather than by a record beside the runner,
    // because a record in a third place is a record that can disagree with the other two.
    if already_exported(&config.output).await? {
        write_already_present_summary(&config)?;
        tracing::info!(
            output = %config.output.describe(),
            "VWorld cadastral shapefile Silver handoff already exists; nothing to do"
        );
        return Ok(());
    }

    let report = export_handoff(&config).await?;
    tracing::info!(
        input_feature_count = report.input_feature_count,
        valid_pnu_count = report.valid_pnu_count,
        invalid_pnu_count = report.invalid_pnu_count,
        output_row_count = report.output_row_count,
        output_bytes = report.output_bytes,
        elapsed_milliseconds = report.elapsed_milliseconds,
        input = %config.input.describe(),
        output = %config.output.describe(),
        "VWorld cadastral shapefile Silver handoff export succeeded"
    );
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExportConfig {
    input: InputSource,
    output: OutputSink,
    summary_path: Option<PathBuf>,
    source_snapshot_id: String,
    valid_from_utc: DateTime<Utc>,
}

impl ExportConfig {
    /// Names the object this run opened, in the one shape the re-run guard compares.
    ///
    /// Derived rather than accepted. When it was accepted, two callers spelled the same archive
    /// two ways — `20991231DS99990-1.zip` and `bronze/source=vworldkr__parcel/20991231DS99990-1.zip` — and the
    /// guard, which compares strings, read them as two archives and appended 1,164,467 rows that
    /// were already in the table (root ADR-0068). A value nobody can pass cannot be passed wrong.
    ///
    /// The bare shape is not merely shorter. Sampling the bucket found `export.csv` under twelve
    /// datasets and `page-000001.json` under four; loading one would mark the others ingested,
    /// and they would be absent from a table reporting success.
    fn source_record_id(&self) -> String {
        match &self.input {
            InputSource::R2Object(key) => key.clone(),
            // A local path names something real, and the summary says the run read a local file
            // rather than a collected object. Publication refuses it downstream on that ground,
            // which is the right answer for a run that did not read the bucket.
            InputSource::LocalPath(path) => path.display().to_string(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExportReport {
    input_feature_count: u64,
    valid_pnu_count: u64,
    invalid_pnu_count: u64,
    invalid_pnu_reasons: BTreeMap<String, u64>,
    output_row_count: u64,
    output_bytes: u64,
    elapsed_milliseconds: u128,
    metadata: ShapefileMetadata,
}

struct StreamReport {
    counts: ConvertedCounts,
    contract_table_name: &'static str,
    quality_metrics: BTreeMap<String, u64>,
}

/// What converting one ZIP saw: its features, the PNUs refused and why, the rows built.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ConvertedCounts {
    /// Features the shapefile holds.
    pub input_feature_count: u64,
    /// Features whose PNU parsed.
    pub valid_pnu_count: u64,
    /// Features refused for their PNU.
    pub invalid_pnu_count: u64,
    /// The refusals by reason (`absent`, `length_<n>`, `non_digit`, `daejang_digit_<d>`).
    pub invalid_pnu_reasons: BTreeMap<String, u64>,
    /// Silver rows built.
    pub output_row_count: u64,
}

/// The lineage every row of one converted ZIP carries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RowLineage {
    /// The collected object's key.
    pub source_record_id: String,
    /// The edition's id (`vworld_parcel_editions::snapshot_id`).
    pub source_snapshot_id: String,
    /// The first instant of the edition's base month.
    pub valid_from_utc: DateTime<Utc>,
    /// When the run read it.
    pub ingested_at_utc: DateTime<Utc>,
}

impl ExportConfig {
    fn from_env() -> anyhow::Result<Self> {
        let given = settings::load_args(
            [
                INPUT_PATH_ENV,
                INPUT_OBJECT_KEY_ENV,
                OUTPUT_PATH_ENV,
                OUTPUT_OBJECT_KEY_ENV,
                SUMMARY_PATH_ENV,
                SOURCE_SNAPSHOT_ID_ENV,
                VALID_FROM_UTC_ENV,
            ]
            .map(setting),
        )?;
        let input = match one_of_path_or_key(&given, INPUT_PATH_ENV, INPUT_OBJECT_KEY_ENV)? {
            PathOrKey::Path(path) => InputSource::LocalPath(path),
            PathOrKey::Key(key) => InputSource::R2Object(key),
        };
        let output = match one_of_path_or_key(&given, OUTPUT_PATH_ENV, OUTPUT_OBJECT_KEY_ENV)? {
            PathOrKey::Path(path) => OutputSink::LocalPath(path),
            PathOrKey::Key(key) => OutputSink::R2Object(key),
        };
        Ok(Self {
            input,
            output,
            summary_path: given.optional(SUMMARY_PATH_ENV).map(PathBuf::from),
            source_snapshot_id: given.required(SOURCE_SNAPSHOT_ID_ENV)?,
            valid_from_utc: utc_setting(&given, VALID_FROM_UTC_ENV)?,
        })
    }

    const fn uses_r2(&self) -> bool {
        self.input.is_r2() || self.output.is_r2()
    }
}

/// Names why one source PNU was refused, without deciding what the name means.
///
/// `Pnu::parse` accepts only the standard 대장구분 table (1/2/8/9). Real national cadastral
/// extracts also carry other digits in that position; the repository has no source that
/// defines them, so this reports the digit it saw instead of inventing a category for it.
fn classify_rejected_pnu(raw: &str) -> String {
    if raw.len() != 19 {
        return format!("length_{}", raw.len());
    }
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return "non_digit".to_owned();
    }
    format!("daejang_digit_{}", &raw[10..11])
}

/// Opens both ends, then converts on a thread that is allowed to block.
///
/// The split is not stylistic. `R2SeekableObjectReader` and `R2MultipartUploadWriter` are
/// synchronous by design — the shapefile and ZIP readers want `Read + Seek`, not futures — and
/// they reach R2 by blocking the calling thread on a request. A Tokio worker thread must never
/// be blocked that way, so the conversion runs on the blocking pool while the two handles,
/// which need a runtime to be created at all, are opened here.
async fn export_handoff(config: &ExportConfig) -> anyhow::Result<ExportReport> {
    refuse_existing_outputs(&config.output, config.summary_path.as_deref())?;

    let storage = if config.uses_r2() {
        Some(R2ObjectStorage::from_env().context("failed to configure R2 for a streamed handoff")?)
    } else {
        None
    };
    let source = open_source(&config.input, storage.as_ref()).await?;
    let sink = open_sink(&config.output, storage.as_ref()).await?;

    let owned = config.clone();
    run_where_blocking_is_allowed(move || convert(source, sink, &owned)).await
}

/// Runs `work` on a thread that may block on the runtime.
///
/// Both R2 handles block the calling thread on every request. Doing that on a runtime worker
/// thread panics, and the writer takes its cleanup path while unwinding — so the mistake
/// surfaces as a dead process during a national run rather than as an error. This function is
/// separate so that property has one place to be stated and one place to be tested.
async fn run_where_blocking_is_allowed<F, T>(work: F) -> anyhow::Result<T>
where
    F: FnOnce() -> anyhow::Result<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .context("failed to join the shapefile Silver handoff conversion")?
}

fn convert(
    source: SeekableSource,
    mut sink: HandoffSink,
    config: &ExportConfig,
) -> anyhow::Result<ExportReport> {
    let started = Instant::now();
    let mut reader = ZipShapefileReader::new(source)?;
    let metadata = reader.metadata().clone();

    // Compression sits between the rows and the destination, so neither end knows about it:
    // the row writer still writes lines, and the sink still writes bytes to wherever it goes.
    let compress = config.output.is_compressed();
    let mut stream_report = {
        let mut writer = BufWriter::new(&mut sink);
        if compress {
            let mut gzip = GzEncoder::new(&mut writer, GzipCompression::new(GZIP_LEVEL));
            let report = stream_silver_rows(&mut reader, &mut gzip, config)?;
            // Explicit rather than left to `Drop`: a gzip stream ends with a trailer, and a
            // dropped encoder cannot report a failure to write it. A truncated member reads as
            // a short file rather than as an error, so the rows would go missing quietly.
            gzip.finish().context("failed to finish the gzip stream")?;
            report
        } else {
            let report = stream_silver_rows(&mut reader, &mut writer, config)?;
            writer.flush().context("failed to flush shapefile JSONL")?;
            report
        }
    };
    let output_bytes = sink.finish()?;
    let counts = &stream_report.counts;
    stream_report
        .quality_metrics
        .insert("row_count".to_owned(), counts.output_row_count);
    stream_report
        .quality_metrics
        .insert("invalid_pnu_count".to_owned(), counts.invalid_pnu_count);

    let report = ExportReport {
        input_feature_count: counts.input_feature_count,
        valid_pnu_count: counts.valid_pnu_count,
        invalid_pnu_count: counts.invalid_pnu_count,
        invalid_pnu_reasons: counts.invalid_pnu_reasons.clone(),
        output_row_count: counts.output_row_count,
        output_bytes,
        elapsed_milliseconds: started.elapsed().as_millis(),
        metadata,
    };
    if let Some(summary_path) = &config.summary_path {
        write_summary(
            summary_path,
            config,
            &report,
            stream_report.contract_table_name,
            &stream_report.quality_metrics,
        )?;
    }
    Ok(report)
}

fn stream_silver_rows(
    reader: &mut ZipShapefileReader,
    writer: &mut impl Write,
    config: &ExportConfig,
) -> anyhow::Result<StreamReport> {
    let empty_handoff = build_vworld_cadastral_silver_parcel_boundary_handoff(&[])
        .context("failed to initialize Silver handoff quality metrics")?;
    let mut quality_metrics = empty_handoff.quality_metrics;
    let lineage = RowLineage {
        source_record_id: config.source_record_id(),
        source_snapshot_id: config.source_snapshot_id.clone(),
        valid_from_utc: config.valid_from_utc,
        ingested_at_utc: Utc::now(),
    };
    let counts = for_each_silver_row(reader, &lineage, |row| {
        let handoff =
            build_vworld_cadastral_silver_parcel_boundary_handoff(std::slice::from_ref(&row))
                .context("failed to serialize shapefile Silver parcel-boundary row")?;
        writer
            .write_all(handoff.jsonl.as_bytes())
            .context("failed to stream shapefile Silver JSONL row")?;
        add_quality_metrics(&mut quality_metrics, &handoff.quality_metrics);
        Ok(())
    })?;
    Ok(StreamReport {
        counts,
        contract_table_name: empty_handoff.contract_table_name,
        quality_metrics,
    })
}

/// Hands `row` the Silver row of each feature of `reader` whose PNU parses.
///
/// Every row carries `lineage`; the counts say what the conversion saw. A feature without a valid PNU is counted under its reason and left out; a blank `JIBUN` is a row
/// without a lot label.
///
/// # Errors
/// The shapefile cannot be read, a feature cannot be normalized, or `row` fails.
pub fn for_each_silver_row(
    reader: &mut ZipShapefileReader,
    lineage: &RowLineage,
    mut row: impl FnMut(VWorldCadastralSilverParcelBoundaryRow) -> anyhow::Result<()>,
) -> anyhow::Result<ConvertedCounts> {
    let mut counts = ConvertedCounts::default();
    // A single rejection total cannot be acted on: it does not say whether the source is
    // damaged or whether it carries a register class this repository does not admit. The
    // breakdown is the observation; what each class means is not decided here.
    let input_feature_count = reader.for_each_feature(|source_feature| {
        let Some(raw_pnu) = source_feature.optional_text("PNU")? else {
            counts.invalid_pnu_count += 1;
            *counts
                .invalid_pnu_reasons
                .entry("absent".to_owned())
                .or_insert(0) += 1;
            return Ok(());
        };
        let Ok(pnu) = Pnu::parse(raw_pnu.to_owned()) else {
            counts.invalid_pnu_count += 1;
            *counts
                .invalid_pnu_reasons
                .entry(classify_rejected_pnu(raw_pnu))
                .or_insert(0) += 1;
            return Ok(());
        };
        // The Silver contract does not require `jibun`, and `VWorldCadastralSilverParcelBoundaryRow`
        // holds it as `Option<String>`. A blank one is a parcel whose descriptive label the source
        // left empty, not a broken record: 17 of 584,553 rows across four national extracts. Demanding
        // it here refused those four files whole and discarded 584,536 sound parcels with them.
        let jibun = source_feature.optional_text("JIBUN")?;
        let properties = json!({
            "pnu": pnu.as_str(),
            "jibun": jibun,
            "bonbun": pnu.bonbun(),
            "bubun": pnu.bubun()
        });
        let geometry = source_feature.geometry().clone();
        let record = VWorldCadastralDedupedFeature {
            pnu: pnu.as_str().to_owned(),
            feature: json!({
                "type": "Feature",
                "properties": properties,
                "geometry": geometry
            }),
            properties,
            geometry,
            occurrence_count: 1,
        };
        let rows = normalize_vworld_cadastral_silver_parcel_boundary_rows(
            &VWorldCadastralSilverParcelBoundaryRowsInput {
                records: std::slice::from_ref(&record),
                source_record_id: &lineage.source_record_id,
                source_snapshot_id: &lineage.source_snapshot_id,
                valid_from_utc: lineage.valid_from_utc,
                ingested_at_utc: lineage.ingested_at_utc,
            },
        )
        .context("failed to normalize shapefile feature into Silver parcel boundary")?;
        counts.valid_pnu_count += 1;
        counts.output_row_count +=
            u64::try_from(rows.len()).context("output row count overflow")?;
        for normalized in rows {
            row(normalized)?;
        }
        Ok(())
    })?;
    counts.input_feature_count = input_feature_count;
    Ok(counts)
}

/// The Silver rows of the collected ZIP `object_key`, and what the conversion saw.
///
/// The archive is read by ranged request and never lands on a disk; every row carries `lineage`.
///
/// # Errors
/// The object cannot be opened or read, or a feature cannot be normalized.
pub async fn object_rows(
    storage: &R2ObjectStorage,
    object_key: &str,
    lineage: RowLineage,
) -> anyhow::Result<(Vec<VWorldCadastralSilverParcelBoundaryRow>, ConvertedCounts)> {
    let source = open_source(&InputSource::R2Object(object_key.to_owned()), Some(storage)).await?;
    run_where_blocking_is_allowed(move || {
        let mut reader = ZipShapefileReader::new(source)?;
        let mut rows = Vec::new();
        let counts = for_each_silver_row(&mut reader, &lineage, |row| {
            rows.push(row);
            Ok(())
        })?;
        Ok((rows, counts))
    })
    .await
}

/// States what this run did not prove, for the run it actually was.
///
/// The list was a constant that always claimed the handoff touched neither R2 nor a local-only
/// path. A summary that says it wrote nothing to R2 beside an object it just uploaded is worse
/// than no summary: it is the document somebody reads instead of looking.
fn evidence_limitations(config: &ExportConfig) -> Vec<&'static str> {
    let mut limitations = vec![
        "does_not_write_iceberg_table",
        "does_not_approve_national_rollout",
    ];
    if !config.input.is_r2() {
        limitations.push("read_a_local_file_not_a_collected_object");
    }
    if !config.output.is_r2() {
        limitations.push("does_not_write_r2");
    }
    limitations.sort_unstable();
    limitations
}

fn add_quality_metrics(target: &mut BTreeMap<String, u64>, row: &BTreeMap<String, u64>) {
    for (name, count) in row {
        *target.entry(name.clone()).or_insert(0) += count;
    }
}

/// Records that this run found the handoff already there and did nothing.
///
/// Without it a skipped run leaves no evidence at all, and the only difference between "already
/// converted" and "never asked" is a line in a log that may not have been kept. It carries no
/// counts: this run did not open the archive, so it does not know how many rows the handoff has,
/// and a zero there would be a measurement nobody took.
fn write_already_present_summary(config: &ExportConfig) -> anyhow::Result<()> {
    let Some(path) = config.summary_path.as_ref() else {
        return Ok(());
    };
    if path.exists() {
        bail!("refusing to overwrite existing shapefile summary output");
    }
    let summary = json!({
        "schema_version": SUMMARY_SCHEMA_VERSION,
        "generated_at_utc": Utc::now().to_rfc3339(),
        "outcome": OUTCOME_ALREADY_PRESENT,
        "status": "ready",
        "completion_claim_allowed": false,
        "production_cutover_allowed": false,
        "national_rollout_allowed": false,
        "source": {
            "kind": "vworld_shapefile_zip",
            "input": config.input.describe(),
            "source_record_id": config.source_record_id(),
            "source_snapshot_id": config.source_snapshot_id
        },
        "output": {
            "destination": config.output.describe()
        },
        "measurements_absent_because": "this run did not open the archive",
        "evidence_limitations": evidence_limitations(config)
    });
    write_summary_json(path, &summary)
}

fn write_summary(
    path: &Path,
    config: &ExportConfig,
    report: &ExportReport,
    contract_table_name: &str,
    quality_metrics: &BTreeMap<String, u64>,
) -> anyhow::Result<()> {
    let summary = json!({
        "schema_version": SUMMARY_SCHEMA_VERSION,
        "generated_at_utc": Utc::now().to_rfc3339(),
        "outcome": OUTCOME_CONVERTED,
        "status": "ready",
        "completion_claim_allowed": false,
        "production_cutover_allowed": false,
        "national_rollout_allowed": false,
        "source": {
            "kind": "vworld_shapefile_zip",
            "input": config.input.describe(),
            "dataset_name": report.metadata.dataset_name,
            "cpg_label": report.metadata.cpg_label,
            "source_crs_name": report.metadata.source_crs_name,
            "shape_count": report.metadata.shape_count,
            "dbf_record_count": report.metadata.dbf_record_count,
            "seekable_member_bytes": report.metadata.seekable_member_bytes,
            "input_feature_count": report.input_feature_count,
            "source_record_id": config.source_record_id(),
            "source_snapshot_id": config.source_snapshot_id
        },
        "output": {
            "destination": config.output.describe(),
            "contract": contract_table_name,
            "row_count": report.output_row_count,
            "bytes": report.output_bytes
        },
        "invalid_pnu_reasons": report.invalid_pnu_reasons,
        "quality_metrics": quality_metrics,
        "performance": {
            "elapsed_milliseconds": report.elapsed_milliseconds
        },
        "evidence_limitations": evidence_limitations(config)
    });
    write_summary_json(path, &summary)
}

fn write_summary_json(path: &Path, summary: &serde_json::Value) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec_pretty(summary)
        .context("failed to serialize shapefile export summary")?;
    let mut pending = PendingOutput::create(path)?;
    pending
        .file_mut()?
        .write_all(&bytes)
        .with_context(|| format!("failed to write staged summary for {}", path.display()))?;
    pending.sync_and_commit(path)
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{Cursor, Write as _},
    };

    use chrono::{DateTime, Utc};
    use shapefile::{
        dbase::{self, encoding::EncodingRs, FieldName, FieldValue},
        Point, Polygon, PolygonRing, ShapeWriter, Writer,
    };
    use uuid::Uuid;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    use std::path::PathBuf;

    use super::{
        evidence_limitations, export_handoff, run_where_blocking_is_allowed,
        write_already_present_summary, ExportConfig, InputSource, OutputSink,
    };

    const KOREA_CENTRAL_BELT_2010: &str = concat!(
        r#"PROJCS["Korea_2000_Korea_Central_Belt_2010","#,
        r#"GEOGCS["GCS_Korea_2000",DATUM["D_Korea_2000","#,
        r#"SPHEROID["GRS_1980",6378137.0,298.257222101]],"#,
        r#"PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],"#,
        r#"PROJECTION["Transverse_Mercator"],"#,
        r#"PARAMETER["False_Easting",200000.0],"#,
        r#"PARAMETER["False_Northing",600000.0],"#,
        r#"PARAMETER["Central_Meridian",127.0],"#, // public-repository-safety: reviewed-runtime-coordinate
        r#"PARAMETER["Scale_Factor",1.0],"#,
        r#"PARAMETER["Latitude_Of_Origin",38.0],UNIT["Meter",1.0]]"#,
    );

    #[tokio::test]
    async fn streams_file_source_rows_through_the_existing_silver_contract() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!(
            "foundation-vworld-shapefile-export-{}",
            Uuid::new_v4()
        ));
        fs::create_dir_all(&root)?;
        let input_path = root.join("parcel.zip");
        fs::write(&input_path, fixture_zip()?)?;
        let output_path = root.join("parcel.jsonl");
        let summary_path = root.join("parcel.summary.json");
        let config = ExportConfig {
            input: InputSource::LocalPath(input_path),
            output: OutputSink::LocalPath(output_path.clone()),
            summary_path: Some(summary_path.clone()),
            source_snapshot_id: "vworldkr__parcel:202606".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")?
                .with_timezone(&Utc),
        };

        let report = export_handoff(&config).await?;

        assert_eq!(report.input_feature_count, 3);
        assert_eq!(report.valid_pnu_count, 1);
        assert_eq!(report.invalid_pnu_count, 2);
        assert_eq!(report.output_row_count, 1);
        let lines = fs::read_to_string(&output_path)?
            .lines()
            .map(serde_json::from_str::<serde_json::Value>)
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["pnu"], "9999938029105800001");
        assert_eq!(lines[0]["sido_code"], "99");
        assert_eq!(lines[0]["sigungu_code"], "99999");
        assert_eq!(lines[0]["bjdong_code"], "9999938029");
        assert_eq!(lines[0]["jibun"], "산 580-1");
        assert_eq!(lines[0]["bonbun"], "0580");
        assert_eq!(lines[0]["bubun"], "0001");
        assert_eq!(lines[0]["geometry_srid"], 4326);
        assert_eq!(lines[0]["geometry_wkb_encoding"], "hex");
        assert_eq!(lines[0]["source_record_id"], config.source_record_id());
        let summary: serde_json::Value = serde_json::from_slice(&fs::read(summary_path)?)?;
        assert_eq!(summary["source"]["kind"], "vworld_shapefile_zip");
        assert_eq!(summary["quality_metrics"]["invalid_pnu_count"], 2);
        // A total alone cannot be acted on; the run must say which refusal it saw.
        assert_eq!(summary["invalid_pnu_reasons"]["daejang_digit_0"], 1);
        assert_eq!(summary["invalid_pnu_reasons"]["absent"], 1);
        assert_eq!(summary["output"]["row_count"], 1);
        assert_eq!(summary["output"]["contract"], "silver.parcel_boundary");
        fs::remove_dir_all(root)?;
        Ok(())
    }

    /// The conversion must land where blocking the thread is allowed.
    ///
    /// This is the whole reason the conversion is not simply awaited inline. Both R2 handles
    /// are synchronous and reach R2 by blocking whatever thread calls them; a runtime worker
    /// thread refuses to be blocked, and the refusal arrives as a panic inside the multipart
    /// writer's cleanup — which is to say, during a national run, as a dead process rather
    /// than an error anyone can read.
    ///
    /// The body does exactly what the R2 handles do. Move the work back inline and this test
    /// stops passing; the local-path mode, which never blocks on R2, would not have noticed.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_conversion_runs_where_r2_may_block() -> anyhow::Result<()> {
        let observed = run_where_blocking_is_allowed(|| {
            Ok(tokio::runtime::Handle::current().block_on(async { "blocked" }))
        })
        .await?;

        assert_eq!(observed, "blocked");
        Ok(())
    }

    /// The name decides whether the bytes are compressed, because the reader decides that way.
    ///
    /// Spark opens a `.gz` by its extension and nothing else. A switch beside the name would
    /// let the two disagree, and the file that comes out of that disagreement cannot be opened
    /// by the thing that is supposed to read it.
    #[test]
    fn the_name_is_what_says_the_handoff_is_compressed() {
        let plain = OutputSink::R2Object("work/x/30563-1.jsonl".to_owned());
        let zipped = OutputSink::R2Object("work/x/30563-1.jsonl.gz".to_owned());

        assert!(!plain.is_compressed());
        assert!(zipped.is_compressed());
    }

    /// Local paths answer the same way object keys do.
    ///
    /// They are the mode a single file gets examined in by hand, and a hand-run that produced a
    /// differently-shaped file than the national run would be a difference nobody looks for.
    #[test]
    fn a_local_path_is_read_the_same_way() {
        assert!(OutputSink::LocalPath(PathBuf::from("out/parcel.jsonl.gz")).is_compressed());
        assert!(!OutputSink::LocalPath(PathBuf::from("out/parcel.jsonl")).is_compressed());
    }

    /// A gzip stream ends with a trailer, and a writer dropped without finishing cannot report
    /// that it failed to write one. The result reads as a shorter file rather than as an error,
    /// so the rows go missing without anything saying so.
    #[test]
    fn the_conversion_finishes_the_gzip_stream_rather_than_dropping_it() {
        let source = include_str!("vworld_cadastral_shapefile_silver_export.rs");
        let body = source
            .split_once("fn convert(")
            .map(|(_, rest)| rest)
            .and_then(|rest| rest.split_once("\nfn "))
            .map_or("", |(body, _)| body);

        assert!(
            body.contains("gzip.finish()"),
            "the encoder must be finished explicitly, not left to Drop"
        );
    }

    /// A summary that claims a run wrote nothing to R2 beside the object it just uploaded is
    /// the document somebody reads instead of looking at the bucket.
    #[test]
    fn the_summary_states_the_limitations_of_the_run_it_actually_was() -> anyhow::Result<()> {
        let base = ExportConfig {
            input: InputSource::LocalPath(PathBuf::from("parcel.zip")),
            output: OutputSink::LocalPath(PathBuf::from("parcel.jsonl")),
            summary_path: None,
            source_snapshot_id: "vworldkr__parcel:202606".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")?
                .with_timezone(&Utc),
        };
        assert!(evidence_limitations(&base).contains(&"does_not_write_r2"));

        let streamed = ExportConfig {
            input: InputSource::R2Object("bronze/parcel.zip".to_owned()),
            output: OutputSink::R2Object("silver/parcel.jsonl".to_owned()),
            ..base
        };
        let limitations = evidence_limitations(&streamed);
        assert!(!limitations.contains(&"does_not_write_r2"));
        assert!(!limitations.contains(&"read_a_local_file_not_a_collected_object"));
        // What this command still does not do is unchanged by where the bytes came from.
        assert!(limitations.contains(&"does_not_write_iceberg_table"));
        Ok(())
    }

    /// A skipped run must leave the same kind of evidence a converting run leaves.
    ///
    /// A caller tallying converted against skipped had only the log, and both outcomes are said
    /// at `info`; a run at `warn` printed neither and counted every skip as a conversion. The
    /// The lineage value is the object the run opened, and nothing else can decide it.
    ///
    /// It used to be an environment variable. Two callers spelled the same archive two ways, and
    /// the re-run guard — which compares strings — read them as two archives and appended
    /// 1,164,467 rows already in the table. Deriving it is the fix: there is no longer an input
    /// through which a second spelling can arrive (root ADR-0068).
    #[test]
    fn the_lineage_names_the_object_the_run_opened() -> anyhow::Result<()> {
        let key = "bronze/source=vworldkr__parcel/20991231DS99990-1.zip";
        let streamed = ExportConfig {
            input: InputSource::R2Object(key.to_owned()),
            output: OutputSink::R2Object("work/x.jsonl.gz".to_owned()),
            summary_path: None,
            source_snapshot_id: "vworldkr__parcel:202606".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")?
                .with_timezone(&Utc),
        };
        assert_eq!(streamed.source_record_id(), key);
        // The bare name is what the incident recorded, and what the bucket shows is ambiguous:
        // `export.csv` exists under twelve datasets.
        assert!(streamed.source_record_id().contains('/'));

        let local = ExportConfig {
            input: InputSource::LocalPath(PathBuf::from("parcel.zip")),
            ..streamed
        };
        // A local run names the real file it read, and says so in its limitations rather than
        // borrowing a bucket key it never opened.
        assert_eq!(local.source_record_id(), "parcel.zip");
        assert!(evidence_limitations(&local).contains(&"read_a_local_file_not_a_collected_object"));
        Ok(())
    }

    /// field is in the summary so the tally cannot depend on the level the caller picked.
    #[test]
    fn a_skipped_run_records_that_it_skipped_and_claims_no_measurements() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("foundation-vworld-skip-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let summary_path = root.join("parcel.summary.json");
        let config = ExportConfig {
            input: InputSource::R2Object("bronze/parcel.zip".to_owned()),
            output: OutputSink::R2Object("work/parcel.jsonl.gz".to_owned()),
            summary_path: Some(summary_path.clone()),
            source_snapshot_id: "vworldkr__parcel:202606".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")?
                .with_timezone(&Utc),
        };

        write_already_present_summary(&config)?;

        let summary: serde_json::Value = serde_json::from_slice(&fs::read(&summary_path)?)?;
        assert_eq!(summary["outcome"], "already_present");
        assert_eq!(
            summary["source"]["source_record_id"],
            config.source_record_id()
        );
        // Counts would be a measurement nobody took: this run never opened the archive.
        assert!(summary["output"]["row_count"].is_null());
        assert!(summary["quality_metrics"].is_null());
        assert!(!summary["measurements_absent_because"]
            .as_str()
            .unwrap_or_default()
            .is_empty());

        // Writing over the previous run's evidence would leave one summary for two runs, and the
        // one it kept would be the one whose story is shorter.
        let second = write_already_present_summary(&config);
        assert!(second.is_err(), "두 번째 요약이 첫 번째를 덮어썼다");

        fs::remove_dir_all(&root)?;
        Ok(())
    }

    /// The converting path names its outcome too, or a reader can only tell the two apart by
    /// noticing which fields are missing.
    #[tokio::test]
    async fn a_converting_run_names_its_outcome_in_the_same_field() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("foundation-vworld-done-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let input_path = root.join("parcel.zip");
        fs::write(&input_path, fixture_zip()?)?;
        let summary_path = root.join("parcel.summary.json");
        let config = ExportConfig {
            input: InputSource::LocalPath(input_path),
            output: OutputSink::LocalPath(root.join("parcel.jsonl")),
            summary_path: Some(summary_path.clone()),
            source_snapshot_id: "vworldkr__parcel:202606".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")?
                .with_timezone(&Utc),
        };

        export_handoff(&config).await?;

        let summary: serde_json::Value = serde_json::from_slice(&fs::read(&summary_path)?)?;
        assert_eq!(summary["outcome"], "converted");
        assert_eq!(summary["output"]["row_count"], 1);
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    fn fixture_zip() -> anyhow::Result<Vec<u8>> {
        let mut shp = Cursor::new(Vec::new());
        let mut shx = Cursor::new(Vec::new());
        let mut dbf = Cursor::new(Vec::new());
        {
            let shape_writer = ShapeWriter::with_shx(&mut shp, &mut shx);
            let dbase_writer =
                dbase::TableWriterBuilder::with_encoding(EncodingRs::from(encoding_rs::EUC_KR))
                    .add_character_field(field_name("PNU")?, 19)
                    .add_character_field(field_name("JIBUN")?, 100)
                    .build_with_dest(&mut dbf);
            let mut writer = Writer::new(shape_writer, dbase_writer);
            writer.write_shape_and_record(
                &square(200_000.0, 600_000.0),
                &record("9999938029105800001", "산 580-1"),
            )?;
            writer.write_shape_and_record(
                &square(200_100.0, 600_100.0),
                &record("9999938029005810000", "581"),
            )?;
            writer.write_shape_and_record(
                &square(200_200.0, 600_200.0),
                &record("", "PNU 없는 행"),
            )?;
        }
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in [
            ("parcel.shp", shp.into_inner()),
            ("parcel.shx", shx.into_inner()),
            ("parcel.dbf", dbf.into_inner()),
            ("parcel.prj", KOREA_CENTRAL_BELT_2010.as_bytes().to_vec()),
            ("parcel.cpg", b"EUC-KR".to_vec()),
        ] {
            zip.start_file(name, options)?;
            zip.write_all(&bytes)?;
        }
        Ok(zip.finish()?.into_inner())
    }

    fn field_name(value: &str) -> anyhow::Result<FieldName> {
        FieldName::try_from(value).map_err(|error| anyhow::anyhow!(error))
    }

    fn square(min_x: f64, min_y: f64) -> Polygon {
        Polygon::new(PolygonRing::Outer(vec![
            Point::new(min_x, min_y),
            Point::new(min_x, min_y + 10.0),
            Point::new(min_x + 10.0, min_y + 10.0),
            Point::new(min_x + 10.0, min_y),
            Point::new(min_x, min_y),
        ]))
    }

    fn record(pnu: &str, jibun: &str) -> dbase::Record {
        let mut record = dbase::Record::default();
        record.insert(
            "PNU".to_owned(),
            FieldValue::Character(Some(pnu.to_owned())),
        );
        record.insert(
            "JIBUN".to_owned(),
            FieldValue::Character(Some(jibun.to_owned())),
        );
        record
    }
}
