//! The Silver rows of one collected `VWorld` cadastral ZIP, for the publisher's own load
//! (`parcel_boundaries_stage`).

use std::collections::BTreeMap;

use anyhow::Context;
use chrono::{DateTime, Utc};
use foundation_outbox::R2ObjectStorage;
use foundation_shapefile::ZipShapefileReader;
use foundation_shared_kernel::Pnu;
use lakehouse_application::{
    normalize_vworld_cadastral_silver_parcel_boundary_rows, VWorldCadastralFeature,
    VWorldCadastralSilverParcelBoundaryRow, VWorldCadastralSilverParcelBoundaryRowsInput,
};
use serde_json::json;

use crate::silver_handoff_io::{open_source, InputSource};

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
        .context("failed to join the shapefile conversion")?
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
        let record = VWorldCadastralFeature {
            pnu: pnu.as_str().to_owned(),
            properties,
            geometry: source_feature.geometry().clone(),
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

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write as _};

    use chrono::DateTime;
    use foundation_shapefile::ZipShapefileReader;
    use shapefile::{
        dbase::{self, encoding::EncodingRs, FieldName, FieldValue},
        Point, Polygon, PolygonRing, ShapeWriter, Writer,
    };
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    use super::{for_each_silver_row, run_where_blocking_is_allowed, RowLineage};
    use crate::silver_handoff_io::SeekableSource;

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

    #[test]
    fn a_zips_valid_parcels_become_rows_and_the_refused_are_counted_by_reason() -> anyhow::Result<()>
    {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("parcel.zip");
        std::fs::write(&path, fixture_zip()?)?;
        let source = SeekableSource::Local(std::io::BufReader::new(std::fs::File::open(&path)?));
        let at = DateTime::from_timestamp(4_070_908_800, 0)
            .ok_or_else(|| anyhow::anyhow!("an instant"))?;
        let lineage = RowLineage {
            source_record_id: "bronze/source=vworldkr__parcel/synthetic.zip".to_owned(),
            source_snapshot_id: "vworldkr__parcel:209901".to_owned(),
            valid_from_utc: at,
            ingested_at_utc: at,
        };

        let mut rows = Vec::new();
        let counts = for_each_silver_row(&mut ZipShapefileReader::new(source)?, &lineage, |row| {
            rows.push(row);
            Ok(())
        })?;

        assert_eq!(counts.input_feature_count, 3);
        assert_eq!(counts.valid_pnu_count, 1);
        assert_eq!(counts.invalid_pnu_count, 2);
        // A total alone cannot be acted on; the run must say which refusal it saw.
        assert_eq!(counts.invalid_pnu_reasons["daejang_digit_0"], 1);
        assert_eq!(counts.invalid_pnu_reasons["absent"], 1);
        assert_eq!(counts.output_row_count, 1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].pnu, "9999938029105800001");
        assert_eq!(rows[0].sido_code, "99");
        assert_eq!(rows[0].sigungu_code, "99999");
        assert_eq!(rows[0].bjdong_code, "9999938029");
        assert_eq!(rows[0].jibun.as_deref(), Some("산 580-1"));
        assert_eq!(rows[0].bonbun.as_deref(), Some("0580"));
        assert_eq!(rows[0].bubun.as_deref(), Some("0001"));
        assert_eq!(rows[0].geometry_srid, 4326);
        assert_eq!(rows[0].source_record_id, lineage.source_record_id);
        assert_eq!(rows[0].source_snapshot_id, lineage.source_snapshot_id);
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
