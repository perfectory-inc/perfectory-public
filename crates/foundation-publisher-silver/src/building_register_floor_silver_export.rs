//! 층별개요 Bronze-to-Silver normalization export: one national release, its ZIP read twice.

use std::path::PathBuf;

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use foundation_shared_kernel::{
    pnu::SigunguCrosswalk,
    settings::{self, prefixes::BUILDING_REGISTER_FLOOR_SILVER_HANDOFF as ENV_PREFIX},
};
use lakehouse_application::{
    building_register_floor_silver_row_to_jsonl,
    building_register_row_identity::natural_key_occurrences, floor_key_rank,
    normalize_building_register_floor_silver_rows,
    parse_building_register_floor_source_row_from_hub_bulk_text_line,
    BuildingRegisterFloorSilverRowsInput, BuildingRegisterFloorSourceRow,
};
use lakehouse_domain::SILVER_BUILDING_REGISTER_FLOORS;

use crate::{
    building_register_zip_lines::decode_zip_lines,
    hub_provider_release::{ProviderMonth, ProviderRelease},
    register_handoff::{
        bronze_object_key, locate_zip_object, utc_from_env, write_file, HandoffWriter, OutputFormat,
    },
    sigungu_crosswalk::hub_placeholders,
};

struct FloorExportConfig {
    bronze_local_object_root: PathBuf,
    source_slug: String,
    /// Exact Bronze zip to export; required when monthly zips accumulate.
    source_object: Option<String>,
    output_path: PathBuf,
    summary_path: Option<PathBuf>,
    source_snapshot_id: String,
    valid_from_utc: DateTime<Utc>,
    chunk_rows: Option<usize>,
    output_format: OutputFormat,
}

impl FloorExportConfig {
    fn from_env() -> anyhow::Result<Self> {
        let name = |suffix: &str| format!("{ENV_PREFIX}_{suffix}");
        Ok(Self {
            bronze_local_object_root: PathBuf::from(settings::required(&name("BRONZE_ROOT"))?),
            source_slug: settings::required(&name("SOURCE_SLUG"))?,
            source_object: settings::one(&name("SOURCE_OBJECT"))?,
            output_path: PathBuf::from(settings::required(&name("OUTPUT_PATH"))?),
            summary_path: settings::one(&name("SUMMARY_PATH"))?.map(PathBuf::from),
            source_snapshot_id: settings::required(&name("SOURCE_SNAPSHOT_ID"))?,
            valid_from_utc: utc_from_env(&name("VALID_FROM_UTC"))?,
            chunk_rows: settings::one_parsed::<usize>(&name("CHUNK_ROWS"))?,
            output_format: OutputFormat::from_env(&name("OUTPUT_FORMAT"))?,
        })
    }
}

/// Runs the local 층별개요 Bronze-to-Silver normalization export.
///
/// # Errors
/// Returns an error when configuration, source decoding, normalization, or output writing fails.
pub async fn run() -> anyhow::Result<()> {
    let config = FloorExportConfig::from_env()?;
    let row_count = tokio::task::spawn_blocking(move || export_handoff(&config))
        .await
        .context("failed to join the floor export")??;
    tracing::info!(
        row_count,
        "building-register floor Silver handoff export succeeded"
    );
    Ok(())
}

/// Writes the release's rows and returns their number.
fn export_handoff(config: &FloorExportConfig) -> anyhow::Result<usize> {
    let object_path = locate_zip_object(
        &config.bronze_local_object_root,
        &config.source_slug,
        config.source_object.as_deref(),
        "층별개요",
    )?;
    // The rows are valid from the first of the provider month; the file must be
    // one that month exported (`hub_provider_release`).
    ProviderRelease::of_paths_in(
        ProviderMonth::from_valid_from(config.valid_from_utc)?,
        [object_path.as_path()],
    )?;
    let bronze_object_key = bronze_object_key(&config.bronze_local_object_root, &object_path)?;
    let placeholders = hub_placeholders()?;

    // A floor holds one row per use and the provider names no row, so a row's occurrence among the
    // rows sharing its identity needs the whole file: the first read ranks them, 20 bytes a row.
    let mut ranks = Vec::new();
    decode_zip_lines(&object_path, None, |line, line_number| {
        let record = parse_line(&placeholders, line, &bronze_object_key, line_number)?;
        let index = u32::try_from(ranks.len()).context("층별개요 release exceeds u32 rows")?;
        ranks.push(floor_key_rank(&record, index));
        Ok(())
    })?;
    if ranks.is_empty() {
        bail!("the floor release yielded no rows, which is not a state this dataset has");
    }
    let occurrences = natural_key_occurrences(ranks);

    let mut writer = HandoffWriter::new(
        &SILVER_BUILDING_REGISTER_FLOORS,
        &config.output_path,
        config.chunk_rows,
        config.output_format,
    )?;
    let ingested_at_utc = Utc::now();
    let mut row_count = 0usize;
    decode_zip_lines(&object_path, None, |line, line_number| {
        let mut record = parse_line(&placeholders, line, &bronze_object_key, line_number)?;
        record.key_occurrence = Some(
            *occurrences
                .get(row_count)
                .context("층별개요 Bronze object changed between its two reads")?,
        );
        row_count += 1;
        let rows =
            normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
                records: std::slice::from_ref(&record),
                source_snapshot_id: config.source_snapshot_id.as_str(),
                bronze_object_key: &bronze_object_key,
                valid_from_utc: config.valid_from_utc,
                ingested_at_utc,
            })
            .with_context(|| {
                format!("failed to build 층별개요 Silver row at line {line_number}")
            })?;
        for row in &rows {
            writer.write_line(&building_register_floor_silver_row_to_jsonl(row)?)?;
        }
        Ok(())
    })?;
    ensure!(
        row_count == occurrences.len(),
        "층별개요 Bronze object changed between its two reads"
    );
    writer
        .flush()
        .context("failed to flush building-register floor Silver handoff")?;

    if let Some(summary_path) = &config.summary_path {
        let summary = serde_json::json!({
            "schema_version": "foundation-platform.building_register_floor_silver_handoff_export.v2",
            "bronze_object_key": bronze_object_key,
            "source_snapshot_id": config.source_snapshot_id,
            "row_count": row_count,
        });
        write_file(summary_path, &serde_json::to_vec(&summary)?)?;
    }
    Ok(row_count)
}

fn parse_line(
    placeholders: &SigunguCrosswalk,
    line: &str,
    bronze_object_key: &str,
    line_number: u64,
) -> anyhow::Result<BuildingRegisterFloorSourceRow> {
    parse_building_register_floor_source_row_from_hub_bulk_text_line(
        placeholders,
        line,
        bronze_object_key,
        line_number,
    )
    .with_context(|| format!("failed to parse 층별개요 line {line_number}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, File},
        io::Write as _,
        path::Path,
    };

    const SLUG: &str = "hubgokr__building_register_floor_overview";

    /// A 33-field line: 층구분 code and name, 층번호, its written name, and the area of one use.
    fn floor_line(pk: &str, [code, name, number, label]: [&str; 4], area_m2: &str) -> String {
        let mut fields = vec![""; 33];
        fields[0] = pk;
        fields[4] = "99999";
        fields[5] = "00001";
        fields[6] = "0";
        fields[7] = "0001";
        fields[8] = "0000";
        fields[18] = code;
        fields[19] = name;
        fields[20] = number;
        fields[21] = label;
        fields[28] = area_m2;
        fields.join("|")
    }

    fn write_zip(root: &Path, name: &str, lines: &[String]) -> anyhow::Result<()> {
        let directory = root.join("bronze").join(format!("source={SLUG}"));
        fs::create_dir_all(&directory)?;
        let mut zip = zip::ZipWriter::new(File::create(directory.join(name))?);
        zip.start_file("mart_djy_04.txt", zip::write::SimpleFileOptions::default())?;
        zip.write_all(lines.join("\n").as_bytes())?;
        zip.finish()?;
        Ok(())
    }

    fn config(root: &Path, output: &Path) -> anyhow::Result<FloorExportConfig> {
        Ok(FloorExportConfig {
            bronze_local_object_root: root.to_path_buf(),
            source_slug: SLUG.to_owned(),
            source_object: None,
            output_path: output.to_path_buf(),
            summary_path: Some(root.join("summary.json")),
            source_snapshot_id: "synthetic-building-register-floor-209912".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2099-12-01T00:00:00Z")?.to_utc(),
            chunk_rows: None,
            output_format: OutputFormat::Jsonl,
        })
    }

    fn rows(path: &Path) -> anyhow::Result<Vec<serde_json::Value>> {
        fs::read_to_string(path)?
            .lines()
            .map(|line| Ok(serde_json::from_str(line)?))
            .collect()
    }

    /// The two rooms of one floor stand apart in the file with another building between them: each
    /// keeps its own id, and a floor is what its code and number say, whatever its name says.
    #[test]
    fn a_floor_s_rows_are_told_apart_over_the_whole_file() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        write_zip(
            root.path(),
            "OPN209912310000000001.zip",
            &[
                floor_line("SYNTHETIC-1", ["20", "지상", "1", "1층"], "10.5"),
                floor_line("SYNTHETIC-2", ["10", "지하", "1", "지2층"], "3"),
                floor_line("SYNTHETIC-1", ["20", "지상", "1", "1층"], "7"),
            ],
        )?;
        let output = root.path().join("floors.jsonl");
        let config = config(root.path(), &output)?;
        assert_eq!(export_handoff(&config)?, 3);

        let rows = rows(&output)?;
        let ids = rows
            .iter()
            .map(|row| row["floor_row_id"].to_string())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids.len(), 3);
        // 99999 is what the hub writes for a district it does not know: no lot is made of it.
        assert!(rows[0]["pnu"].is_null());
        assert_eq!(rows[0]["area_m2"], 10.5);
        assert_eq!(rows[1]["floor_kind"], "basement");
        assert_eq!(rows[1]["floor_index"], -1);
        assert_eq!(rows[1]["floor_label_raw"], "지2층");
        let summary: serde_json::Value =
            serde_json::from_slice(&fs::read(root.path().join("summary.json"))?)?;
        assert_eq!(summary["row_count"], 3);
        Ok(())
    }

    /// The lane's own form: the table's Parquet in parts of a number of rows.
    #[test]
    fn the_parts_hold_the_table_s_columns() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        write_zip(
            root.path(),
            "OPN209912310000000001.zip",
            &[
                floor_line("SYNTHETIC-1", ["20", "지상", "1", "1층"], "10.5"),
                floor_line("SYNTHETIC-1", ["20", "지상", "2", "2층"], "10.5"),
            ],
        )?;
        let output = root.path().join("handoff");
        let mut config = config(root.path(), &output)?;
        config.chunk_rows = Some(1);
        config.output_format = OutputFormat::Parquet;
        assert_eq!(export_handoff(&config)?, 2);
        let columns = SILVER_BUILDING_REGISTER_FLOORS.columns.len();
        for part in ["part-000001.parquet", "part-000002.parquet"] {
            let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(
                File::open(output.join(part))?,
            )?;
            assert_eq!(reader.metadata().file_metadata().num_rows(), 1);
            assert_eq!(reader.schema().fields().len(), columns);
        }
        Ok(())
    }

    #[test]
    fn a_file_of_another_month_is_refused_before_output() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        write_zip(
            root.path(),
            "OPN209911300000000001.zip",
            &[floor_line(
                "SYNTHETIC-1",
                ["20", "지상", "1", "1층"],
                "10.5",
            )],
        )?;
        let output = root.path().join("floors.jsonl");
        assert!(export_handoff(&config(root.path(), &output)?).is_err());
        assert!(!output.exists());
        Ok(())
    }
}
