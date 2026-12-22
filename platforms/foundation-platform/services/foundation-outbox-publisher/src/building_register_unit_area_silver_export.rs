//! Building-register unit-area (전유공용면적) Bronze-to-Silver normalization export command.

use foundation_shared_kernel::settings;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

mod r2_parts;

use anyhow::{anyhow, bail, Context};
use chrono::{DateTime, Utc};
use foundation_publisher_silver::building_register_zip_lines::map_zip_lines;
use foundation_publisher_silver::hub_provider_release::ProviderMonth;
use foundation_publisher_silver::register_handoff::{
    bronze_object_key, locate_zip_object, utc_from_env, write_file,
};
use foundation_publisher_silver::sigungu_crosswalk::{hub_sido_tally, hub_sigungu_crosswalk};
use foundation_publisher_silver::silver_handoff_io::{open_sink, HandoffSink, OutputSink};
use foundation_shared_kernel::pnu::SigunguCrosswalk;
use lakehouse_application::building_register_row_identity::natural_key_occurrences;
use lakehouse_application::{
    building_register_unit_area_silver_part_row_to_jsonl,
    normalize_building_register_unit_area_silver_rows,
    parse_building_register_unit_area_source_row_from_hub_bulk_text_line_via, unit_area_key_rank,
    BuildingRegisterUnitAreaSilverRowsInput,
};

const DEFAULT_SOURCE_SLUG: &str = "hubgokr__building_register_exclusive_common_area";

struct UnitAreaExportConfig {
    bronze_local_object_root: PathBuf,
    source_slug: String,
    /// Exact Bronze zip file name to export. Required when the source prefix
    /// holds more than one zip — monthly snapshots accumulate, and a silent
    /// sorted-first pick would load an unverified month into canonical.
    source_object: Option<String>,
    summary_path: Option<PathBuf>,
    source_snapshot_id: String,
    valid_from_utc: DateTime<Utc>,
    max_rows: Option<usize>,
    /// The rows of one part.
    part_rows: u64,
    /// The lane's handoff prefix, where the parts and their manifest go.
    output_object_prefix: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct UnitAreaExportReport {
    row_count: usize,
    accepted_count: u64,
    bronze_object_key: String,
}

/// Runs the local 전유공용면적 Bronze-to-Silver normalization export.
///
/// # Errors
/// Returns an error when configuration, source decoding, normalization, or
/// output writing fails.
pub async fn run() -> anyhow::Result<()> {
    let config = UnitAreaExportConfig::from_env()?;
    let crosswalk = hub_sigungu_crosswalk().await?;
    // The parts and their manifest go to the work store (W140), read back by the same run.
    let storage = foundation_outbox::R2ObjectStorage::work_store(
        &foundation_outbox::object_storage::WorkStoreSettings::from_env()?,
    )
    .await
    .context("the unit-area part export writes the work store")?;
    let runtime = tokio::runtime::Handle::current();
    let report = tokio::task::spawn_blocking(move || {
        export_handoff_via(&config, &crosswalk, |output: &OutputSink| {
            runtime.block_on(open_sink(output, Some(&storage)))
        })
    })
    .await
    .context("failed to join the unit-area part export")??;
    tracing::info!(
        row_count = report.row_count,
        accepted_count = report.accepted_count,
        bronze_object_key = %report.bronze_object_key,
        "전유공용면적 unit-area Silver normalization export succeeded"
    );
    Ok(())
}

fn export_handoff_via(
    config: &UnitAreaExportConfig,
    sigungu_crosswalk: &SigunguCrosswalk,
    open: impl FnMut(&OutputSink) -> anyhow::Result<HandoffSink>,
) -> anyhow::Result<UnitAreaExportReport> {
    let object_path = locate_zip_object(
        &config.bronze_local_object_root,
        &config.source_slug,
        config.source_object.as_deref(),
        "전유공용면적",
    )?;
    // The rows are valid from the first of the provider month; the file must be
    // one that month exported (`hub_provider_release`).
    crate::hub_provider_release::ProviderRelease::of_paths_in(
        crate::hub_provider_release::ProviderMonth::from_valid_from(config.valid_from_utc)?,
        [object_path.as_path()],
    )?;
    let bronze_object_key = bronze_object_key(&config.bronze_local_object_root, &object_path)?;
    let mut sido_tally = hub_sido_tally(sigungu_crosswalk)?;

    let layout = r2_parts::Layout {
        prefix: config.output_object_prefix.clone(),
        input_object_key: bronze_object_key.clone(),
        source_snapshot_id: config.source_snapshot_id.clone(),
        vintage: ProviderMonth::from_valid_from(config.valid_from_utc)?.vintage(),
        rows_per_part: config.part_rows,
        attempt: format!("run={}", uuid::Uuid::new_v4()),
    };
    let mut parts = r2_parts::PartWriter::new(&layout, open)?;
    let ingested_at_utc = Utc::now();
    let mut row_count = 0usize;
    let mut accepted_count = 0u64;
    let mut reason_counts = BTreeMap::<String, u64>::new();
    let mut area_kind_counts = BTreeMap::<String, u64>::new();

    let parse = |line: &str, line_number: u64| {
        parse_building_register_unit_area_source_row_from_hub_bulk_text_line_via(
            sigungu_crosswalk,
            line,
            &bronze_object_key,
            line_number,
        )
        .with_context(|| format!("failed to parse 전유공용면적 line {line_number}"))
    };

    // Pass 1 ranks every row's natural key over the whole release: a unit's rows
    // are not always adjacent (718,460 of 19,855,147 registers in the 2026-10 file), so a row's
    // occurrence among the rows sharing its identity needs the whole file. 20 bytes a row.
    let mut ranks = Vec::new();
    map_zip_lines(
        &object_path,
        config.max_rows,
        |line, line_number, row| {
            let index = u32::try_from(row).context("전유공용면적 release exceeds u32 rows")?;
            Ok(unit_area_key_rank(&parse(line, line_number)?, index))
        },
        |rank| {
            ranks.push(rank);
            Ok(())
        },
    )?;
    let occurrences = natural_key_occurrences(ranks);

    let rows_read = map_zip_lines(
        &object_path,
        config.max_rows,
        |line, line_number, row_index| {
            let mut record = parse(line, line_number)?;
            record.key_occurrence = Some(
                *occurrences
                    .get(row_index)
                    .context("전유공용면적 Bronze object changed between its two reads")?,
            );
            let rows = normalize_building_register_unit_area_silver_rows(
                &BuildingRegisterUnitAreaSilverRowsInput {
                    records: std::slice::from_ref(&record),
                    source_snapshot_id: config.source_snapshot_id.as_str(),
                    bronze_object_key: &bronze_object_key,
                    valid_from_utc: config.valid_from_utc,
                    ingested_at_utc,
                },
            )
            .with_context(|| {
                format!("failed to build 전유공용면적 Silver row at line {line_number}")
            })?;
            let [row] = <[_; 1]>::try_from(rows)
                .map_err(|rows| anyhow!("line {line_number} made {} rows, not one", rows.len()))?;
            let part_key = layout.part_key_of(u64::try_from(row_index)?)?;
            let part_line = building_register_unit_area_silver_part_row_to_jsonl(&row, &part_key)
                .context("failed to serialize a unit-area part row")?;
            Ok((record.register_parcel_key, row, part_line))
        },
        |(register_parcel_key, row, part_line)| {
            sido_tally.observe(&register_parcel_key);
            parts.write_row(&part_line, row.pnu.is_some())?;
            row_count += 1;
            if row.normalization_status == "accepted" {
                accepted_count += 1;
            }
            *reason_counts.entry(row.normalization_reason).or_insert(0) += 1;
            *area_kind_counts.entry(row.area_kind).or_insert(0) += 1;
            Ok(())
        },
    )?;
    if rows_read != occurrences.len() {
        bail!("전유공용면적 Bronze object changed between its two reads");
    }
    let parts = parts.finish(u64::try_from(rows_read)?)?;
    tracing::info!(parts = parts.len(), "전유공용면적 handoff parts published");
    let sido = sido_tally.finish()?;

    if let Some(summary_path) = &config.summary_path {
        write_summary(
            config,
            &bronze_object_key,
            row_count,
            accepted_count,
            &reason_counts,
            &area_kind_counts,
            &sido,
            summary_path,
        )?;
    }

    Ok(UnitAreaExportReport {
        row_count,
        accepted_count,
        bronze_object_key,
    })
}

impl UnitAreaExportConfig {
    fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            bronze_local_object_root: PathBuf::from(settings::required(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_BRONZE_ROOT",
            )?),
            source_slug: settings::one(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_SOURCE_SLUG",
            )?
            .unwrap_or_else(|| DEFAULT_SOURCE_SLUG.to_owned()),
            source_object: settings::one(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_SOURCE_OBJECT",
            )?,
            summary_path: settings::one(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_SUMMARY_PATH",
            )?
            .map(PathBuf::from),
            source_snapshot_id: settings::required(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_SOURCE_SNAPSHOT_ID",
            )?,
            valid_from_utc: utc_from_env(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_VALID_FROM_UTC",
            )?,
            max_rows: settings::one_parsed::<usize>(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_MAX_ROWS",
            )?,
            part_rows: settings::one_parsed::<u64>("FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_CHUNK_ROWS")?
                .context("the export names its CHUNK_ROWS, the rows of one part")?,
            output_object_prefix: settings::required(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF_OUTPUT_OBJECT_PREFIX",
            )?,
        })
    }
}

fn write_summary(
    config: &UnitAreaExportConfig,
    bronze_object_key: &str,
    row_count: usize,
    accepted_count: u64,
    reason_counts: &BTreeMap<String, u64>,
    area_kind_counts: &BTreeMap<String, u64>,
    sido: &serde_json::Value,
    summary_path: &Path,
) -> anyhow::Result<()> {
    let proposal_count = row_count as u64 - accepted_count;
    let summary = serde_json::json!({
        "schema_version": "foundation-platform.building_register_unit_area_silver_handoff_export.v1",
        "generated_at_utc": Utc::now().to_rfc3339(),
        "status": "ready",
        "completion_claim_allowed": false,
        "production_cutover_allowed": false,
        "source": {
            "bronze_local_object_root": config.bronze_local_object_root.display().to_string(),
            "source_slug": config.source_slug,
            "bronze_object_key": bronze_object_key,
            "source_snapshot_id": config.source_snapshot_id,
            "max_rows": config.max_rows,
        },
        "output": {
            "object_prefix": config.output_object_prefix,
            "contract": "silver.building_register_unit_area",
            "row_count": row_count,
            "accepted_count": accepted_count,
            "proposal_required_count": proposal_count,
            "reason_counts": reason_counts,
            "area_kind_counts": area_kind_counts,
            "sigungu_sido": sido,
        },
        "evidence_limitations": [
            "local_bronze_to_silver_handoff_only",
            "does_not_write_iceberg_table",
            "does_not_approve_production_cutover"
        ]
    });
    let payload = serde_json::to_vec_pretty(&summary)
        .context("failed to serialize 전유공용면적 Silver export summary")?;
    write_file(summary_path, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, File},
        io::Write as _,
    };

    use arrow_array::{Array, RecordBatch};
    use uuid::Uuid;
    use zip::{write::SimpleFileOptions, ZipWriter};

    const PREFIX: &str = "work/hubgokr__building_register_exclusive_common_area";

    /// The export with its R2 keys as files under the root's `r2`: the writer only sees the sink it
    /// is handed.
    fn export_via(
        config: &UnitAreaExportConfig,
        crosswalk: &SigunguCrosswalk,
    ) -> anyhow::Result<UnitAreaExportReport> {
        export_handoff_via(config, crosswalk, |output| {
            let OutputSink::R2Object(key) = output else {
                anyhow::bail!("the part writer writes R2 keys");
            };
            let path = config.bronze_local_object_root.join("r2").join(key);
            fs::create_dir_all(path.parent().context("a key has a parent")?)?;
            Ok(HandoffSink::Local {
                pending: foundation_publisher_silver::silver_handoff_io::PendingOutput::create(
                    &path,
                )?,
                final_path: path,
            })
        })
    }

    /// The export under the seed's own pairs; the real one needs a projection file.
    fn export_handoff(config: &UnitAreaExportConfig) -> anyhow::Result<UnitAreaExportReport> {
        export_via(config, &crate::test_crosswalk::seed()?)
    }

    /// The files of the parts a manifest under the root's `r2` names, in order.
    fn part_files(root: &Path) -> anyhow::Result<(serde_json::Value, Vec<PathBuf>)> {
        let outputs = root.join("r2");
        let manifest: serde_json::Value = serde_json::from_slice(&fs::read(
            outputs.join(format!("{PREFIX}/OPN209912310000000002/manifest.json")),
        )?)?;
        let files = manifest["parts"]
            .as_array()
            .context("parts")?
            .iter()
            .map(|part| Ok(outputs.join(part["object_key"].as_str().context("part key")?)))
            .collect::<anyhow::Result<_>>()?;
        Ok((manifest, files))
    }

    fn temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("{name}-{}", Uuid::new_v4()))
    }

    /// Synthetic 39-field line that exercises the provider's documented layout.
    fn area_line(pk: &str, unit: &str, area_kind_code: &str, area_m2: &str) -> String {
        let mut fields = vec![String::new(); 39];
        fields[0] = pk.to_owned();
        fields[2] = "집합".to_owned();
        fields[4] = "전유부".to_owned();
        fields[8] = "99999".to_owned();
        fields[9] = "00301".to_owned();
        fields[10] = "0".to_owned();
        fields[11] = "0171".to_owned();
        fields[12] = "0000".to_owned();
        fields[21] = "SYNTHETIC-BUILDING".to_owned();
        fields[22] = unit.to_owned();
        fields[23] = "20".to_owned();
        fields[24] = "지상".to_owned();
        fields[25] = "4".to_owned();
        fields[26] = area_kind_code.to_owned();
        fields[27] = if area_kind_code == "1" {
            "전유"
        } else {
            "공용"
        }
        .to_owned();
        fields[29] = "주건축물".to_owned();
        fields[30] = "4층".to_owned();
        fields[32] = "철골철근콘크리트구조".to_owned();
        fields[34] = "14202".to_owned();
        fields[35] = "오피스텔".to_owned();
        fields[36] = "오피스텔".to_owned();
        fields[37] = area_m2.to_owned();
        fields[38] = "20991231".to_owned();
        fields.join("|")
    }

    fn write_zip_file(path: &Path, entry_name: &str, payload: &[u8]) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut buffer = Vec::new();
        {
            let cursor = std::io::Cursor::new(&mut buffer);
            let mut writer = ZipWriter::new(cursor);
            writer.start_file(entry_name, SimpleFileOptions::default())?;
            writer.write_all(payload)?;
            writer.finish()?;
        }
        fs::write(path, buffer)?;
        Ok(())
    }

    #[test]
    fn multi_zip_source_requires_explicit_object_pin() -> anyhow::Result<()> {
        // 월별 zip이 누적된 prefix에서 sorted-first 를 조용히 고르면 검증 안 된
        // 스냅샷이 canonical 로 실린다 — 핀 없이 2개 이상이면 시끄럽게 실패한다.
        let root = temp_root("foundation-platform-building-register-unit-area-multi-zip");
        let dir = format!("bronze/source={DEFAULT_SOURCE_SLUG}");
        let payload = area_line(
            "SYNTHETIC-AREA-PK-0001",
            "SYNTHETIC-UNIT-416",
            "1",
            "42.125",
        );
        for name in ["OPN209912310000000001.zip", "OPN209912310000000002.zip"] {
            write_zip_file(
                &root.join(&dir).join(name),
                "mart_djy_06.txt",
                payload.as_bytes(),
            )?;
        }

        let mut config = UnitAreaExportConfig {
            bronze_local_object_root: root.clone(),
            source_slug: DEFAULT_SOURCE_SLUG.to_owned(),
            source_object: None,
            summary_path: None,
            source_snapshot_id: "synthetic-building-register-unit-area-20991231".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2099-12-01T00:00:00Z")?.to_utc(),
            max_rows: None,
            part_rows: 2,
            output_object_prefix: PREFIX.to_owned(),
        };
        let error = export_handoff(&config).expect_err("ambiguous source must fail");
        assert!(error.to_string().contains("source_object"), "{error}");

        // 핀을 주면 sorted-first 가 아닌 지정 zip 을 정확히 선택한다.
        config.source_object = Some("OPN209912310000000002.zip".to_owned());
        let report = export_handoff(&config)?;
        assert_eq!(report.row_count, 1);
        assert!(report
            .bronze_object_key
            .ends_with("OPN209912310000000002.zip"));

        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_file_of_another_month_or_a_mid_month_validity_is_refused_before_output(
    ) -> anyhow::Result<()> {
        let root = temp_root("foundation-platform-building-register-unit-area-other-month");
        let name = "OPN209912310000000001.zip";
        write_zip_file(
            &root
                .join(format!("bronze/source={DEFAULT_SOURCE_SLUG}"))
                .join(name),
            "mart_djy_06.txt",
            area_line(
                "SYNTHETIC-AREA-PK-0001",
                "SYNTHETIC-UNIT-416",
                "1",
                "42.125",
            )
            .as_bytes(),
        )?;
        let mut config = UnitAreaExportConfig {
            bronze_local_object_root: root.clone(),
            source_slug: DEFAULT_SOURCE_SLUG.to_owned(),
            source_object: Some(name.to_owned()),
            summary_path: None,
            source_snapshot_id: "synthetic-building-register-unit-area-209911".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2099-11-01T00:00:00Z")?.to_utc(),
            max_rows: None,
            part_rows: 2,
            output_object_prefix: PREFIX.to_owned(),
        };
        let error = export_handoff(&config).expect_err("a December file is not a November release");
        assert!(
            error
                .to_string()
                .contains("outside the provider month 2099-11"),
            "{error:#}"
        );
        assert!(!root.join("r2").exists());

        // The export day posing as validity is refused.
        config.valid_from_utc = DateTime::parse_from_rfc3339("2099-12-31T00:00:00Z")?.to_utc();
        let error = export_handoff(&config).expect_err("mid-month validity must fail");
        assert!(
            error.to_string().contains("start of a provider month"),
            "{error:#}"
        );
        assert!(!root.join("r2").exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    /// The release goes out as Parquet parts under a manifest the hub
    /// part lanes load and resume, every row naming its part, the last part the only short one.
    #[test]
    fn exports_parts_under_a_manifest_the_part_lanes_load() -> anyhow::Result<()> {
        let root = temp_root("foundation-platform-building-register-unit-area-r2-parts");
        let object_key =
            "bronze/source=hubgokr__building_register_exclusive_common_area/OPN209912310000000002.zip";
        let payload = [
            area_line(
                "SYNTHETIC-AREA-PK-0001",
                "SYNTHETIC-UNIT-416",
                "1",
                "42.125",
            ),
            area_line("SYNTHETIC-AREA-PK-0001", "SYNTHETIC-UNIT-416", "2", "8.250"),
            area_line(
                "SYNTHETIC-AREA-PK-0002",
                "SYNTHETIC-UNIT-417",
                "1",
                "30.500",
            ),
        ]
        .join("\n");
        write_zip_file(
            &root.join(object_key),
            "mart_djy_06.txt",
            payload.as_bytes(),
        )?;
        let config = UnitAreaExportConfig {
            bronze_local_object_root: root.clone(),
            source_slug: DEFAULT_SOURCE_SLUG.to_owned(),
            source_object: None,
            summary_path: None,
            source_snapshot_id: "synthetic-building-register-unit-area-209912".to_owned(),
            valid_from_utc: DateTime::parse_from_rfc3339("2099-12-01T00:00:00Z")?.to_utc(),
            max_rows: None,
            part_rows: 2,
            output_object_prefix: PREFIX.to_owned(),
        };
        let report = export_via(&config, &SigunguCrosswalk::identity())?;
        assert_eq!(report.row_count, 3);

        let (manifest, files) = part_files(&root)?;
        assert_eq!(manifest["input_object_key"], object_key);
        assert_eq!(manifest["vintage"], "209912");
        assert_eq!(manifest["output_object_prefix"], PREFIX);
        assert_eq!(
            (
                manifest["rows_read"].as_u64(),
                manifest["rows_emitted"].as_u64()
            ),
            (Some(3), Some(3))
        );
        let parts = manifest["parts"].as_array().context("parts")?;
        assert_eq!(
            parts.iter().map(|p| p["rows"].as_u64()).collect::<Vec<_>>(),
            [Some(2), Some(1)]
        );
        for (index, (part, file)) in parts.iter().zip(&files).enumerate() {
            let key = part["object_key"].as_str().context("part key")?;
            assert!(
                key.starts_with(&format!("{PREFIX}/OPN209912310000000002/run="))
                    && key.ends_with(&format!("/part-{:04}.parquet", index + 1)),
                "{key}"
            );
            let batches = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(
                File::open(file)?,
            )?
            .build()?;
            for batch in batches {
                let batch = batch?;
                let parts = batch
                    .column_by_name("source_part_id")
                    .and_then(|column| column.as_any().downcast_ref::<arrow_array::StringArray>())
                    .context("a part holds source_part_id")?;
                assert!(
                    parts.iter().all(|part| part == Some(key)),
                    "a row names the part it is loaded from"
                );
            }
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn the_parts_hold_the_typed_rows_and_the_summary_counts_them() -> anyhow::Result<()> {
        let root = temp_root("foundation-platform-building-register-unit-area-parquet-export");
        let object_key =
            "bronze/source=hubgokr__building_register_exclusive_common_area/OPN209912310000000002.zip";
        let payload = [
            area_line(
                "SYNTHETIC-AREA-PK-0001",
                "SYNTHETIC-UNIT-416",
                "1",
                "42.125",
            ),
            area_line("SYNTHETIC-AREA-PK-0001", "SYNTHETIC-UNIT-416", "2", "8.250"),
            area_line("SYNTHETIC-AREA-PK-INVALID", "", "9", "abc"),
        ]
        .join("\n");
        write_zip_file(
            &root.join(object_key),
            "mart_djy_06.txt",
            payload.as_bytes(),
        )?;
        let summary_path = root.join("summary").join("unit-area-summary.json");

        let report = export_via(
            &UnitAreaExportConfig {
                bronze_local_object_root: root.clone(),
                source_slug: DEFAULT_SOURCE_SLUG.to_owned(),
                source_object: None,
                summary_path: Some(summary_path.clone()),
                source_snapshot_id: "synthetic-building-register-unit-area-20991231".to_owned(),
                valid_from_utc: DateTime::parse_from_rfc3339("2099-12-01T00:00:00Z")?.to_utc(),
                max_rows: None,
                part_rows: 2,
                output_object_prefix: PREFIX.to_owned(),
            },
            &SigunguCrosswalk::identity(),
        )?;

        assert_eq!(report.row_count, 3);
        assert_eq!(report.accepted_count, 2);
        let (_, files) = part_files(&root)?;
        assert_eq!(files.len(), 2);

        let first_batch = read_first_parquet_batch(&files[0])?;
        assert_eq!(first_batch.num_rows(), 2);
        assert_eq!(first_batch.schema().field(0).name(), "area_row_id");
        // 표준 PNU (허브 대지구분 0 → 표준 1) + 내부 조인 키는 허브 조립 유지.
        assert_eq!(string_value(&first_batch, "pnu", 0)?, "9999900301101710000");
        assert_eq!(
            string_value(&first_batch, "register_parcel_key", 0)?,
            "9999900301001710000"
        );
        assert_eq!(string_value(&first_batch, "area_kind", 0)?, "exclusive");
        assert_eq!(string_value(&first_batch, "area_kind", 1)?, "common");
        // Lineage column must be present in the Parquet schema (gold requires it).
        assert!(first_batch
            .schema()
            .column_with_name("source_record_id")
            .is_some());
        assert_eq!(
            string_value(&first_batch, "unit_designation", 0)?,
            "SYNTHETIC-UNIT-416"
        );
        assert!((f64_value(&first_batch, "area_m2", 0)? - 42.125).abs() < 1e-9);
        assert_eq!(
            string_value(&first_batch, "normalization_status", 0)?,
            "accepted"
        );

        let second_batch = read_first_parquet_batch(&files[1])?;
        assert_eq!(second_batch.num_rows(), 1);
        assert_eq!(
            string_value(&second_batch, "normalization_status", 0)?,
            "proposal_required"
        );
        assert_eq!(
            string_value(&second_batch, "normalization_reason", 0)?,
            "invalid_area"
        );

        let summary =
            serde_json::from_str::<serde_json::Value>(&fs::read_to_string(&summary_path)?)?;
        assert_eq!(summary["output"]["row_count"], 3);
        assert_eq!(summary["output"]["accepted_count"], 2);
        assert_eq!(summary["output"]["area_kind_counts"]["exclusive"], 1);
        assert_eq!(summary["output"]["area_kind_counts"]["common"], 1);
        assert_eq!(summary["output"]["area_kind_counts"]["unknown"], 1);

        fs::remove_dir_all(root)?;
        Ok(())
    }

    fn read_first_parquet_batch(path: &PathBuf) -> anyhow::Result<RecordBatch> {
        let file = File::open(path)?;
        let builder = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)?;
        let mut reader = builder.build()?;
        reader
            .next()
            .transpose()?
            .ok_or_else(|| anyhow::anyhow!("expected at least one parquet batch"))
    }

    fn string_value(batch: &RecordBatch, column_name: &str, row: usize) -> anyhow::Result<String> {
        let column_index = column_index(batch, column_name)?;
        let array = batch
            .column(column_index)
            .as_any()
            .downcast_ref::<arrow_array::StringArray>()
            .with_context(|| format!("column {column_name} is not Utf8"))?;
        if array.is_null(row) {
            return Ok(String::new());
        }
        Ok(array.value(row).to_owned())
    }

    fn f64_value(batch: &RecordBatch, column_name: &str, row: usize) -> anyhow::Result<f64> {
        let column_index = column_index(batch, column_name)?;
        let array = batch
            .column(column_index)
            .as_any()
            .downcast_ref::<arrow_array::Float64Array>()
            .with_context(|| format!("column {column_name} is not Float64"))?;
        Ok(array.value(row))
    }

    fn column_index(batch: &RecordBatch, column_name: &str) -> anyhow::Result<usize> {
        batch
            .schema()
            .fields()
            .iter()
            .position(|field| field.name() == column_name)
            .with_context(|| format!("missing column {column_name}"))
    }
}
