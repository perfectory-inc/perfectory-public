use super::*;
use std::io::{Cursor, SeekFrom, Write};

struct Fragmented(Cursor<Vec<u8>>);

impl Read for Fragmented {
    fn read(&mut self, target: &mut [u8]) -> std::io::Result<usize> {
        let count = target.len().min(7);
        self.0.read(&mut target[..count])
    }
}

impl Seek for Fragmented {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(position)
    }
}

/// The national ZIP every fixture converts: a provider export of 2099-08-20, vintage `209908`.
pub(super) const SYNTHETIC_ZIP: &str = "OPN20990820SYNTHETIC.zip";

/// Converts with the identity crosswalk: fixtures use the reserved synthetic 시군구 99999, which
/// the real seed declares a hub placeholder (ADR-0142), so composition is tested apart from it.
pub(super) fn convert_fixture(
    zip: Vec<u8>,
    layout: Layout,
    rows_per_part: u64,
) -> anyhow::Result<Value> {
    convert_fixture_via(zip, layout, rows_per_part, &SigunguCrosswalk::identity())
}

pub(super) fn convert_fixture_via(
    zip: Vec<u8>,
    mut layout: Layout,
    rows_per_part: u64,
    sigungu_crosswalk: &SigunguCrosswalk,
) -> anyhow::Result<Value> {
    let temp = std::env::temp_dir().join(format!("hub-price-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp)?;
    let result = (|| {
        layout.rows_per_part = rows_per_part;
        let input_object_key = format!("{}/{SYNTHETIC_ZIP}", layout.source);
        let config = Config {
            vintage: layout.vintage_of(&input_object_key)?,
            input_object_key,
            output_prefix: OutputSink::R2Object(format!(
                "work/{}",
                layout.source.trim_start_matches("bronze/source=")
            )),
            source_snapshot_id: "SYNTHETIC-test".into(),
            summary_path: Some(temp.join("summary.json")),
        };
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        let result = convert(
            Fragmented(Cursor::new(zip)),
            &config,
            &layout,
            sigungu_crosswalk,
            |output| {
                runtime.block_on(open_sink(
                    &OutputSink::LocalPath(temp.join(output_name(output))),
                    None,
                ))
            },
        );
        let manifest = temp.join(output_name(
            &config.output(&format!("{}/manifest.json", config.object_stem()?)),
        ));
        if result.is_err() {
            assert!(!manifest.exists(), "failed conversion published a manifest");
            assert!(
                !temp.join("summary.json").exists(),
                "failed conversion published summary"
            );
        }
        let report = result?;
        let mut value = serde_json::to_value(&report)?;
        let persisted: Value = serde_json::from_slice(&std::fs::read(manifest)?)?;
        assert_eq!(persisted, value);
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(temp.join("summary.json"))?)?,
            value
        );
        let mut rows = Vec::<Value>::new();
        for part in &report.parts {
            let decoded = parquet_rows(&temp.join(&part.object_key))?;
            assert_eq!(decoded.len() as u64, part.rows);
            rows.extend(decoded);
        }
        value["decoded_rows"] = json!(rows);
        Ok(value)
    })();
    std::fs::remove_dir_all(temp)?;
    result
}

pub(super) fn fixture_named(text: &str, member: &str) -> anyhow::Result<Vec<u8>> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive.start_file(
        member,
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true),
    )?;
    archive.write_all(text.as_bytes())?;
    Ok(archive.finish()?.into_inner())
}

/// A Parquet part's rows as JSON, in the order written (its key's `run=` names no column), with `ingested_at_utc` in the one form the
/// load takes (`release_compare_stage::typed`).
fn parquet_rows(path: &std::path::Path) -> anyhow::Result<Vec<Value>> {
    let connection = duckdb::Connection::open_in_memory()?;
    let mut statement = connection.prepare(&format!(
        "SELECT to_json(t)::VARCHAR FROM (SELECT * REPLACE (strftime(ingested_at_utc, '%Y-%m-%dT%H:%M:%SZ') \
         AS ingested_at_utc) FROM read_parquet('{}', hive_partitioning = false)) t ORDER BY source_line_number",
        crate::duckdb_parquet_stage::sql_path(path)?
    ))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    rows.iter()
        .map(|text| Ok(serde_json::from_str(text)?))
        .collect()
}
