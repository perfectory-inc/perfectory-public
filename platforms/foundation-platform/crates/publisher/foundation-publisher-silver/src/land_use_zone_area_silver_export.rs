//! 용도지역지구 도형 ZIP to Silver Parquet handoff.
//!
//! One VWorld NA/24 full-data ZIP holds one layer as `AL_D<layer>_00_<YYYYMMDD>.shp/.dbf/.prj` (no
//! `.cpg`; the DBF is CP949). The Silver refresh runs this export once per layer of a release, as it
//! runs the land CSV exports once per 시도 (`land_use_silver_export`, same environment names). Both
//! members stream from the archive feature by feature (`SequentialShapefileReader`), so the largest
//! served layer never sits in memory whole; the geometry is reprojected to EPSG:4326 by the shared
//! reader. Each area is appended to a `DuckDB` stage as it is read, and the stage writes the layer as
//! one Parquet handoff in the work store, as the land CSV exports do (W138, W140): the WKB is a
//! binary column and its checksum is `DuckDB`'s `sha256`, no hex text and no gzip JSON Lines.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{ensure, Context};
use chrono::Utc;
use duckdb::params;
use foundation_outbox::{object_storage::WorkStoreSettings, R2ObjectStorage};
use foundation_shapefile::{SequentialShapefileReader, ShapefileFeature};
use lakehouse_application::{
    geometry_bounding_box, geometry_to_wkb, parse_geojson_polygonal_geometry,
};
use lakehouse_domain::SILVER_LAND_USE_ZONE_AREA;
use regex::Regex;
use serde_json::json;

use crate::data_go_kr_file_data_stage::literal;
use crate::duckdb_parquet_stage::{sql_path, DuckDbParquetStage};
use crate::silver_handoff_io::{
    already_exported_in, bronze_reader, one_of_path_or_key, open_sink, open_source,
    refuse_existing_outputs, HandoffSink, InputSource, OutputSink, PathOrKey, SeekableSource,
};
use foundation_shared_kernel::settings::{self, setting};

/// The environment names the Silver refresh sets for one object (`land::export_environment`).
pub const ENV_PREFIX: &str = "FOUNDATION_PLATFORM_LAND_USE_ZONE_AREA";
const SUMMARY_SCHEMA_VERSION: &str =
    "foundation-platform.land_use_zone_area_silver_handoff_export.v1";
/// The members the export converts: a full release of one layer, which the provider files as one
/// shapefile or, past a million areas, as `<name>.shp`, `<name>(2).shp`, … `CH_` change files are
/// not read.
const MEMBER: &str =
    r"^AL_D(?P<layer>[0-9]{3})_00_(?P<vintage>[0-9]{8})(?:\((?P<part>[0-9]+)\))?\.shp$";
/// The CRS the shared reader writes (it reprojects every Korea 2000 belt to EPSG:4326).
const GEOMETRY_SRID: i32 = 4326;
/// The DBF has no `.cpg`; its text is CP949, which the provider's other land files are too.
const DBF_ENCODING: &str = "cp949";
/// The handoff's form, which the lane's contract states (`handoff_suffix`).
pub const HANDOFF_SUFFIX: &str = ".parquet";
/// The areas as the reader yields them; the layer and the lineage are added when the stage writes.
const AREAS: &str = "CREATE TABLE areas (zone_feature_id VARCHAR, layer_name VARCHAR, \
    sigungu_code VARCHAR, zone_code VARCHAR, zone_name VARCHAR, field_a7 VARCHAR, \
    field_a8 VARCHAR, field_a9 VARCHAR, geometry_wkb BLOB, geometry_srid INTEGER, \
    bbox_min_x DOUBLE, bbox_min_y DOUBLE, bbox_max_x DOUBLE, bbox_max_y DOUBLE)";

/// Whether a ZIP member is one this export converts: any shapefile but the further parts of a split
/// layer (`…(2).shp`), which its first one brings. A ZIP with two is refused by the Silver refresh.
#[must_use]
pub fn converts_member(name: &str) -> bool {
    name.to_ascii_lowercase()
        .strip_suffix(".shp")
        .is_some_and(|stem| !stem.ends_with(')'))
}

/// The layer a ZIP's shapefiles release and the stems of its parts, in order. Refused: a member
/// that is no full release, two layers or vintages in one ZIP, and parts that are not 1, 2, ….
fn layer_parts(names: &[String]) -> anyhow::Result<(String, Vec<&str>)> {
    let member = Regex::new(MEMBER).context("the member rule is a regex")?;
    let mut parts = BTreeMap::new();
    let mut releases = BTreeSet::new();
    for name in names
        .iter()
        .filter(|name| name.to_ascii_lowercase().ends_with(".shp"))
    {
        let captures = member.captures(name).with_context(|| {
            format!("{name} is not a full release of one layer (AL_D<layer>_00_<YYYYMMDD>.shp)")
        })?;
        let part: usize = captures
            .name("part")
            .map_or(Ok(1), |part| part.as_str().parse())?;
        releases.insert((captures["layer"].to_owned(), captures["vintage"].to_owned()));
        ensure!(
            parts.insert(part, name.trim_end_matches(".shp")).is_none(),
            "the ZIP holds part {part} of its layer twice"
        );
    }
    ensure!(
        releases.len() == 1 && parts.keys().copied().eq(1..=parts.len()),
        "the ZIP holds {releases:?} in parts {:?}; one ZIP is one release of one layer, whole",
        parts.keys()
    );
    let (layer, _) = releases.first().context("a release was counted")?;
    Ok((format!("D{layer}"), parts.into_values().collect()))
}

/// Exports one layer's full release.
///
/// # Errors
/// Refuses a ZIP that is not one full-release layer, an unreadable shapefile, and failed IO.
pub async fn run() -> anyhow::Result<()> {
    let config = ExportConfig::from_env()?;
    // The handoff lives in the work store (W140): the run that wrote it reads it back, inside AWS.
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
            tracing::info!(output = %config.output.describe(), "zone-area handoff already exists; nothing to do");
            return Ok(());
        }
    }
    let report = export_handoff(&config, work.as_ref()).await?;
    tracing::info!(
        layer = %report.layer_code,
        input_feature_count = report.input_feature_count,
        output_row_count = report.output_row_count,
        rejected_row_count = report.rejected_row_reasons.values().sum::<u64>(),
        elapsed_milliseconds = report.elapsed_milliseconds,
        "zone-area Silver handoff export succeeded"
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
    layer_code: String,
    dataset_name: String,
    input_feature_count: u64,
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
    // Two readers of the one object: the SHP and DBF members stream side by side.
    let reader = if config.input.is_r2() {
        Some(bronze_reader()?)
    } else {
        None
    };
    let shapes = open_source(&config.input, reader.as_ref()).await?;
    let attributes = open_source(&config.input, reader.as_ref()).await?;
    let sink = open_sink(&config.output, work).await?;
    let owned = config.clone();
    let report = tokio::task::spawn_blocking(move || convert(shapes, attributes, sink, &owned))
        .await
        .context("failed to join the zone-area conversion")??;
    write_summary(config, Some(&report))?;
    Ok(report)
}

fn convert(
    shapes: SeekableSource,
    attributes: SeekableSource,
    mut sink: HandoffSink,
    config: &ExportConfig,
) -> anyhow::Result<ExportReport> {
    let started = Instant::now();
    ensure!(
        config.output.describe().ends_with(HANDOFF_SUFFIX),
        "a zone-area handoff is Parquet ({HANDOFF_SUFFIX}), not {}",
        config.output.describe()
    );
    let mut shape_zip = zip::ZipArchive::new(shapes).context("failed to open the zone-area ZIP")?;
    let mut attribute_zip =
        zip::ZipArchive::new(attributes).context("failed to open the zone-area ZIP")?;
    let names: Vec<String> = shape_zip
        .file_names()
        .map(|name| name.map(std::borrow::Cow::into_owned))
        .collect::<Result<_, _>>()
        .context("failed to decode the zone-area ZIP member names")?;
    let (layer_code, stems) = layer_parts(&names)?;
    let dataset_name = stems.join(", ");

    let mut report = ExportReport {
        layer_code: layer_code.clone(),
        dataset_name: dataset_name.clone(),
        ..ExportReport::default()
    };
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let connection = stage.connection();
    connection.execute_batch(AREAS)?;
    let (mut rows, mut rejected) = (0_u64, BTreeMap::<String, u64>::new());
    for stem in stems {
        let mut prj = String::new();
        shape_zip
            .by_name(&format!("{stem}.prj"))
            .with_context(|| format!("{stem} has no .prj"))?
            .read_to_string(&mut prj)
            .context("the .prj is not text")?;
        let shp = shape_zip
            .by_name(&format!("{stem}.shp"))
            .context("failed to open the .shp member")?;
        let dbf = attribute_zip
            .by_name(&format!("{stem}.dbf"))
            .with_context(|| format!("{stem} has no .dbf"))?;
        let mut reader = SequentialShapefileReader::new(shp, dbf, stem, &prj, DBF_ENCODING)?;
        let mut appender = connection.appender("areas")?;
        report.input_feature_count += reader.for_each_feature(|feature| {
            match area(&feature) {
                Ok(area) => {
                    appender.append_row(params![
                        area.zone_feature_id,
                        area.layer_name,
                        area.sigungu_code,
                        area.zone_code,
                        area.zone_name,
                        area.field_a7,
                        area.field_a8,
                        area.field_a9,
                        area.geometry_wkb,
                        GEOMETRY_SRID,
                        area.bbox[0],
                        area.bbox[1],
                        area.bbox[2],
                        area.bbox[3],
                    ])?;
                    rows += 1;
                }
                Err(reason) => *rejected.entry(reason).or_insert(0) += 1,
            }
            Ok(())
        })?;
        appender.flush().context("failed to append the areas")?;
    }
    report.output_row_count = rows;
    report.rejected_row_reasons = rejected;
    ensure!(
        report.output_row_count > 0,
        "{dataset_name} produced no area at all; {} features were read",
        report.input_feature_count
    );
    let handoff = stage.directory().join("handoff.parquet");
    connection
        .execute_batch(&format!(
            "COPY (SELECT {layer} AS layer_code, *, sha256(geometry_wkb) AS geometry_checksum_sha256, \
             {record} AS source_record_id, {snapshot} AS source_snapshot_id, \
             TIMESTAMP '{ingested}' AS ingested_at_utc FROM areas) \
             TO '{path}' (FORMAT parquet, COMPRESSION zstd)",
            layer = literal(&layer_code),
            record = literal(&config.source_record_id()),
            snapshot = literal(&config.source_snapshot_id),
            ingested = Utc::now().format("%Y-%m-%d %H:%M:%S"),
            path = sql_path(&handoff)?,
        ))
        .context("DuckDB failed to write the zone-area Parquet handoff")?;
    let mut written = fs::File::open(&handoff).context("failed to open the Parquet handoff")?;
    std::io::copy(&mut written, &mut sink).context("failed to write the Parquet handoff")?;
    drop(written);
    drop(stage);
    report.output_bytes = sink.finish()?;
    report.elapsed_milliseconds = started.elapsed().as_millis();
    Ok(report)
}

/// A DBF text cell as the provider wrote it, without its padding: the unnamed columns pad with
/// NUL bytes as well as spaces.
fn cell(feature: &ShapefileFeature, field: &str) -> anyhow::Result<Option<String>> {
    Ok(feature
        .optional_text(field)?
        .map(|value| {
            value
                .trim_matches(|c: char| c == '\0' || c.is_whitespace())
                .to_owned()
        })
        .filter(|value| !value.is_empty()))
}

/// One area as the reader yields it.
struct Area {
    zone_feature_id: String,
    layer_name: Option<String>,
    sigungu_code: String,
    zone_code: Option<String>,
    zone_name: Option<String>,
    field_a7: Option<String>,
    field_a8: Option<String>,
    field_a9: Option<String>,
    geometry_wkb: Vec<u8>,
    /// Min x, min y, max x, max y.
    bbox: [f64; 4],
}

/// One area's contract columns (the layer and the lineage are the stage's), or the reason it is
/// refused.
fn area(feature: &ShapefileFeature) -> Result<Area, String> {
    let text =
        |field: &str| cell(feature, field).map_err(|error| format!("unreadable_{field}: {error}"));
    let Some(zone_feature_id) = text("A1")? else {
        return Err("blank_zone_feature_id".to_owned());
    };
    // Part of the key with the area number: an area split at a 시군구 boundary shares `A1`.
    let Some(sigungu_code) = text("A4")? else {
        return Err("blank_sigungu_code".to_owned());
    };
    let geometry = parse_geojson_polygonal_geometry(feature.geometry(), &zone_feature_id)
        .map_err(|_| "invalid_geometry".to_owned())?;
    let bbox = geometry_bounding_box(&geometry).map_err(|_| "empty_geometry".to_owned())?;
    let geometry_wkb = geometry_to_wkb(&geometry).map_err(|_| "unencodable_geometry".to_owned())?;
    Ok(Area {
        zone_feature_id,
        layer_name: text("A2")?,
        sigungu_code,
        zone_code: text("A5")?,
        zone_name: text("A6")?,
        field_a7: text("A7")?,
        field_a8: text("A8")?,
        field_a9: text("A9")?,
        geometry_wkb,
        bbox: [bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y],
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
                "dataset_name": report.dataset_name,
                "layer_code": report.layer_code,
                "source_record_id": config.source_record_id(),
                "source_snapshot_id": config.source_snapshot_id,
                "input_row_count": report.input_feature_count,
            },
            "output": {
                "destination": config.output.describe(),
                "contract": SILVER_LAND_USE_ZONE_AREA.table_name,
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
                "contract": SILVER_LAND_USE_ZONE_AREA.table_name,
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
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    std::fs::write(path, format!("{}\n", serde_json::to_string_pretty(value)?))
        .with_context(|| format!("failed to write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write as _};

    use sha2::Digest as _;

    use shapefile::{
        dbase::{self, encoding::EncodingRs, FieldName, FieldValue},
        Point, Polygon, PolygonRing, ShapeWriter, Writer,
    };
    use zip::{write::SimpleFileOptions, ZipWriter};

    use super::*;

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
    const FIELDS: [(&str, u8); 8] = [
        ("A1", 33),
        ("A2", 254),
        ("A4", 5),
        ("A5", 6),
        ("A6", 200),
        ("A7", 8),
        ("A8", 200),
        ("A9", 200),
    ];

    /// Synthetic layer: each shapefile holds two areas and one without its id (no real code or place).
    fn layer_zip(stems: &[&str]) -> anyhow::Result<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for stem in stems {
            add_shapefile(&mut zip, stem)?;
        }
        Ok(zip.finish()?.into_inner())
    }

    fn add_shapefile(zip: &mut ZipWriter<Cursor<Vec<u8>>>, stem: &str) -> anyhow::Result<()> {
        let (mut shp, mut shx, mut dbf) = (
            Cursor::new(Vec::new()),
            Cursor::new(Vec::new()),
            Cursor::new(Vec::new()),
        );
        {
            let mut table =
                dbase::TableWriterBuilder::with_encoding(EncodingRs::from(encoding_rs::EUC_KR));
            for (name, length) in FIELDS {
                table = table.add_character_field(
                    FieldName::try_from(name).map_err(|e| anyhow::anyhow!(e))?,
                    length,
                );
            }
            let mut writer = Writer::new(
                ShapeWriter::with_shx(&mut shp, &mut shx),
                table.build_with_dest(&mut dbf),
            );
            for (x, id) in [
                (200_000.0, "99999000099999000000UDV1000000001"),
                (200_100.0, "99999000099999000000UDV1000000002"),
                (200_200.0, ""),
            ] {
                let polygon = Polygon::new(PolygonRing::Outer(vec![
                    Point::new(x, 600_000.0),
                    Point::new(x, 600_010.0),
                    Point::new(x + 10.0, 600_010.0),
                    Point::new(x + 10.0, 600_000.0),
                    Point::new(x, 600_000.0),
                ]));
                let mut record = dbase::Record::default();
                for (name, value) in [
                    ("A1", id),
                    ("A2", "가상법/가상구역"),
                    ("A4", "99999"),
                    ("A5", "UDV100"),
                    ("A6", "가상구역"),
                    ("A7", "\0\0\0\0\0\0\0\0"),
                    ("A8", ""),
                    ("A9", "비고"),
                ] {
                    record.insert(
                        name.to_owned(),
                        FieldValue::Character(Some(value.to_owned())),
                    );
                }
                writer.write_shape_and_record(&polygon, &record)?;
            }
        }
        for (name, bytes) in [
            (format!("{stem}.shp"), shp.into_inner()),
            (format!("{stem}.shx"), shx.into_inner()),
            (format!("{stem}.dbf"), dbf.into_inner()),
            (
                format!("{stem}.prj"),
                KOREA_CENTRAL_BELT_2010.as_bytes().to_vec(),
            ),
        ] {
            zip.start_file(name, SimpleFileOptions::default())?;
            zip.write_all(&bytes)?;
        }
        Ok(())
    }

    /// The export of `zip` and, when it converted, its handoff's rows: each column as text, the
    /// WKB as hex.
    async fn export(
        zip: Vec<u8>,
    ) -> anyhow::Result<(ExportReport, Vec<BTreeMap<String, Option<String>>>)> {
        let root = std::env::temp_dir().join(format!("zone-area-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root)?;
        let input = root.join("layer.zip");
        std::fs::write(&input, zip)?;
        let output = root.join("layer.parquet");
        let config = ExportConfig {
            input: InputSource::LocalPath(input),
            output: OutputSink::LocalPath(output.clone()),
            summary_path: Some(root.join("summary.json")),
            source_snapshot_id: "vworldkr-land-use-zone:20991231".to_owned(),
        };
        let result = export_handoff(&config, None).await;
        let rows = match &result {
            Ok(_) => {
                let connection = duckdb::Connection::open_in_memory()?;
                let mut statement = connection.prepare(&format!(
                    "SELECT * REPLACE (hex(geometry_wkb) AS geometry_wkb) FROM read_parquet('{}')",
                    sql_path(&output)?
                ))?;
                let mut found = statement.query([])?;
                let names: Vec<String> = found
                    .as_ref()
                    .context("a query has columns")?
                    .column_names();
                let mut rows = Vec::new();
                while let Some(row) = found.next()? {
                    let mut values = BTreeMap::new();
                    for (index, name) in names.iter().enumerate() {
                        let value: duckdb::types::Value = row.get(index)?;
                        let text = match value {
                            duckdb::types::Value::Null => None,
                            duckdb::types::Value::Text(text) => Some(text),
                            other => Some(format!("{other:?}")),
                        };
                        values.insert(name.clone(), text);
                    }
                    rows.push(values);
                }
                rows
            }
            Err(_) => Vec::new(),
        };
        std::fs::remove_dir_all(&root)?;
        Ok((result?, rows))
    }

    #[tokio::test]
    async fn a_layer_becomes_contract_rows_and_an_area_without_its_id_is_counted(
    ) -> anyhow::Result<()> {
        let (report, rows) = export(layer_zip(&["AL_D999_00_20991231"])?).await?;
        assert_eq!(
            (report.input_feature_count, report.output_row_count),
            (3, 2)
        );
        assert_eq!(
            report.rejected_row_reasons.get("blank_zone_feature_id"),
            Some(&1)
        );
        let text = |column: &str| rows[0].get(column).cloned().flatten();
        assert_eq!(text("layer_code").as_deref(), Some("D999"));
        assert_eq!(text("zone_code").as_deref(), Some("UDV100"));
        assert_eq!(text("field_a7"), None, "NUL padding is no value");
        assert_eq!(text("field_a8"), None);
        assert_eq!(text("field_a9").as_deref(), Some("비고"));
        assert_eq!(text("geometry_srid").as_deref(), Some("Int(4326)"));
        let wkb = text("geometry_wkb").unwrap_or_default();
        // The shared reader returns every shape as a MultiPolygon (WKB type 6).
        assert!(
            wkb.starts_with("0106000000"),
            "little-endian WKB multipolygon: {wkb}"
        );
        // The checksum the export wrote before W138: the lowercase hex SHA-256 of the WKB bytes.
        let bytes = (0..wkb.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&wkb[at..at + 2], 16))
            .collect::<Result<Vec<u8>, _>>()?;
        let expected: String = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(text("geometry_checksum_sha256"), Some(expected));
        let columns: std::collections::BTreeSet<&str> =
            rows[0].keys().map(String::as_str).collect();
        let contract: std::collections::BTreeSet<&str> = SILVER_LAND_USE_ZONE_AREA
            .columns
            .iter()
            .map(|column| column.name)
            .filter(|name| {
                crate::silver_changes::removal_column(&SILVER_LAND_USE_ZONE_AREA) != Some(*name)
            })
            .collect();
        assert_eq!(columns, contract);
        Ok(())
    }

    #[tokio::test]
    async fn a_split_layer_is_read_whole() -> anyhow::Result<()> {
        // The ZIP's own order is not the parts' order.
        let zip = layer_zip(&["AL_D999_00_20991231(2)", "AL_D999_00_20991231"])?;
        let (report, rows) = export(zip).await?;
        assert_eq!(
            (report.input_feature_count, report.output_row_count),
            (6, 4)
        );
        assert_eq!(rows.len(), 4);
        assert_eq!(
            report.dataset_name,
            "AL_D999_00_20991231, AL_D999_00_20991231(2)"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_change_file_or_a_layer_not_whole_is_refused() -> anyhow::Result<()> {
        let change = export(layer_zip(&["CH_D999_00_20991231"])?).await;
        assert!(change.is_err_and(|error| error.to_string().contains("full release")));
        for stems in [
            &["AL_D999_00_20991231(2)"][..],
            &["AL_D999_00_20991231", "AL_D999_00_20991231(3)"],
            &["AL_D999_00_20991231", "AL_D998_00_20991231(2)"],
            &["AL_D999_00_20991231", "AL_D999_00_20991130(2)"],
        ] {
            let refused = export(layer_zip(stems)?).await;
            assert!(
                refused.is_err_and(|error| error.to_string().contains("one release of one layer")),
                "{stems:?}"
            );
        }
        assert!(
            converts_member("AL_D032_00_20260609.shp")
                && !converts_member("AL_D032_00_20260609(2).shp")
                && !converts_member("AL_D032_00_20260609.dbf")
        );
        Ok(())
    }
}
