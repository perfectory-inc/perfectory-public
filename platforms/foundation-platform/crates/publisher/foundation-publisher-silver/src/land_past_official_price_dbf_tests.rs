use shapefile::dbase::{self, encoding::EncodingRs, FieldName, FieldValue};

use super::*;

/// One synthetic record: the parcel, the year it is priced for ("" when it never was), and A9 with the four years
/// before it.
type Parcel = (&'static str, &'static str, [Option<f64>; 5]);

/// A DBF of the provider's twenty unnamed columns (no real parcel).
fn dbf(columns: &[String], parcels: &[Parcel]) -> anyhow::Result<Vec<u8>> {
    const PRICES: [&str; 5] = ["A9", "A16", "A17", "A18", "A19"];
    let mut table = dbase::TableWriterBuilder::with_encoding(EncodingRs::from(encoding_rs::EUC_KR));
    for column in columns {
        let name = FieldName::try_from(column.as_str()).map_err(|e| anyhow::anyhow!(e))?;
        table = if PRICES.contains(&column.as_str()) {
            table.add_numeric_field(name, 9, 0)
        } else {
            table.add_character_field(name, 40)
        };
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut writer = table.build_with_dest(&mut bytes);
    for (pnu, year, prices) in parcels {
        let mut record = dbase::Record::default();
        for column in columns {
            let value = match PRICES.iter().position(|price| price == column) {
                Some(position) => FieldValue::Numeric(prices[position]),
                None => FieldValue::Character(match column.as_str() {
                    "A0" => Some((*pnu).to_owned()),
                    "A7" => Some((*year).to_owned()).filter(|year| !year.is_empty()),
                    _ => Some("가상, 리".to_owned()),
                }),
            };
            record.insert(column.clone(), value);
        }
        writer.write_record(&record)?;
    }
    drop(writer);
    Ok(bytes.into_inner())
}

async fn export(
    members: &[(&str, usize, &[Parcel])],
) -> anyhow::Result<(ExportReport, Vec<serde_json::Value>)> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("source.zip");
    let output = temp.path().join("handoff.parquet");
    let mut zip = zip::ZipWriter::new(fs::File::create(&input)?);
    for (member, columns, parcels) in members {
        let columns: Vec<String> = (0..*columns).map(|n| format!("A{n}")).collect();
        zip.start_file::<_, ()>(*member, zip::write::FileOptions::default())?;
        zip.write_all(&dbf(&columns, parcels)?)?;
    }
    zip.finish()?;
    let config = ExportConfig {
        input: InputSource::LocalPath(input),
        output: OutputSink::LocalPath(output.clone()),
        summary_path: None,
        source_snapshot_id: "SYNTHETIC-test".into(),
    };
    let report = export_handoff(&config, &LAND_PAST_OFFICIAL_PRICE_LANE, None).await?;
    let rows = handoff_body(&output)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    Ok((report, rows))
}

const FIRST: Parcel = (
    "9999910100100010000",
    "2099",
    [Some(990.0), Some(980.0), Some(0.0), None, Some(950.0)],
);
const SECOND: Parcel = (
    "9999910100100020000",
    "2099",
    [Some(9.0), Some(8.0), Some(7.0), Some(6.0), Some(5.0)],
);
const NEVER_PRICED: Parcel = ("9999910100100030000", "", [None; 5]);

#[tokio::test]
async fn every_part_is_read_and_this_years_price_is_left_to_its_own_table() -> anyhow::Result<()> {
    let (report, mut rows) = export(&[
        ("AL_D150_99_20991231(2).dbf", 20, &[SECOND]),
        ("AL_D150_99_20991231.dbf", 20, &[FIRST, NEVER_PRICED]),
    ])
    .await?;
    assert_eq!((report.input_row_count, report.output_row_count), (3, 2));
    assert_eq!(report.rejected_row_reasons.get("blank_base_year"), Some(&1));
    rows.sort_by_key(|row| row["pnu"].to_string());
    for (column, value) in [
        ("pnu", json!("9999910100100010000")),
        ("base_year", json!(2099)),
        ("price_per_m2_1_year_before", json!(980)),
        ("price_per_m2_2_years_before", json!(0)),
        ("price_per_m2_3_years_before", serde_json::Value::Null),
        ("price_per_m2_4_years_before", json!(950)),
    ] {
        assert_eq!(rows[0][column], value, "{column}");
    }
    assert_eq!(rows[1]["price_per_m2_4_years_before"], 5);
    assert!(
        rows.iter().all(|row| !row.to_string().contains("990")),
        "{rows:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_missing_part_or_another_layout_is_refused() -> anyhow::Result<()> {
    for (members, refusal) in [
        (
            vec![
                ("AL_D150_99_20991231.dbf", 20, &[FIRST][..]),
                ("AL_D150_99_20991231(3).dbf", 20, &[SECOND][..]),
            ],
            "none is AL_D150_99_20991231(2).dbf",
        ),
        (
            vec![("AL_D150_99_20991231.dbf", 21, &[FIRST][..])],
            "21 columns",
        ),
        (
            vec![("AL_D150_99_20991231.dbf", 19, &[FIRST][..])],
            "19 columns",
        ),
    ] {
        let Err(why) = export(&members).await else {
            anyhow::bail!("{refusal}: taken");
        };
        assert!(format!("{why:#}").contains(refusal), "{why:#}");
    }
    Ok(())
}
