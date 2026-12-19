use std::io::{Cursor, Write as _};

use shapefile::dbase::{self, encoding::EncodingRs, FieldName, FieldValue};
use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;

/// A cell of a synthetic DBF: text, or a whole number as the base's N fields hold it.
enum Cell {
    Text(&'static str),
    Number(f64),
}

/// A DBF of `rows`, each the same columns in the same order (no real code or place).
fn dbf(rows: &[Vec<(&'static str, Cell)>]) -> anyhow::Result<Vec<u8>> {
    let mut table = dbase::TableWriterBuilder::with_encoding(EncodingRs::from(encoding_rs::EUC_KR));
    for (name, cell) in &rows[0] {
        let name = FieldName::try_from(*name).map_err(|e| anyhow::anyhow!(e))?;
        table = match cell {
            Cell::Text(_) => table.add_character_field(name, 80),
            Cell::Number(_) => table.add_numeric_field(name, 5, 0),
        };
    }
    let mut bytes = Cursor::new(Vec::new());
    {
        let mut writer = table.build_with_dest(&mut bytes);
        for row in rows {
            let mut record = dbase::Record::default();
            for (name, cell) in row {
                let value = match cell {
                    Cell::Text(text) => FieldValue::Character(Some((*text).to_owned())),
                    Cell::Number(number) => FieldValue::Numeric(Some(*number)),
                };
                record.insert((*name).to_owned(), value);
            }
            writer.write_record(&record)?;
        }
    }
    Ok(bytes.into_inner())
}

fn building(
    id: &'static str,
    mountain: &'static str,
    lot: (f64, f64),
    road: &'static str,
    underground: &'static str,
    number: (f64, f64),
) -> Vec<(&'static str, Cell)> {
    vec![
        ("BD_MGT_SN", Cell::Text(id)),
        ("SIG_CD", Cell::Text("99999")),
        ("EMD_CD", Cell::Text("101")),
        ("LI_CD", Cell::Text("00")),
        ("MNTN_YN", Cell::Text(mountain)),
        ("LNBR_MNNM", Cell::Number(lot.0)),
        ("LNBR_SLNO", Cell::Number(lot.1)),
        ("RN_CD", Cell::Text(road)),
        ("BULD_SE_CD", Cell::Text(underground)),
        ("BULD_MNNM", Cell::Number(number.0)),
        ("BULD_SLNO", Cell::Number(number.1)),
    ]
}

fn road(code: &'static str, name: &'static str) -> Vec<(&'static str, Cell)> {
    vec![
        ("SIG_CD", Cell::Text("99999")),
        ("RN_CD", Cell::Text(code)),
        ("RN", Cell::Text(name)),
    ]
}

/// A 시도 zip as the provider ships it: one folder with the two layers (the `.shp` is not read).
fn base_zip(buildings: &[Vec<(&'static str, Cell)>]) -> anyhow::Result<Vec<u8>> {
    let roads = [road("9999901", "가상로"), road("9999901", "가상로")];
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("GRS80_UTMK.prj", Vec::new()),
        ("99000/TL_SPBD_BULD.shp", Vec::new()),
        ("99000/TL_SPBD_BULD.dbf", dbf(buildings)?),
        ("99000/TL_SPRD_MANAGE.dbf", dbf(&roads)?),
    ] {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(&bytes)?;
    }
    Ok(zip.finish()?.into_inner())
}

/// The export of `zip` and, when it converted, its handoff's rows, each column as text.
async fn export(
    zip: Vec<u8>,
) -> anyhow::Result<(ExportReport, Vec<BTreeMap<String, Option<String>>>)> {
    let root = std::env::temp_dir().join(format!("juso-road-address-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root)?;
    let input = root.join("base.zip");
    fs::write(&input, zip)?;
    let output = root.join("base.parquet");
    let config = ExportConfig {
        input: InputSource::LocalPath(input),
        output: OutputSink::LocalPath(output.clone()),
        summary_path: Some(root.join("summary.json")),
        source_snapshot_id: "jusogokr-electronic-map-base:209912".to_owned(),
    };
    let result = export_handoff(&config, None).await;
    let mut rows = Vec::new();
    if result.is_ok() {
        let connection = duckdb::Connection::open_in_memory()?;
        let mut statement = connection.prepare(&format!(
            "SELECT * FROM read_parquet('{}')",
            sql_path(&output)?
        ))?;
        let mut found = statement.query([])?;
        let names: Vec<String> = found
            .as_ref()
            .context("a query has columns")?
            .column_names();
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
    }
    fs::remove_dir_all(&root)?;
    Ok((result?, rows))
}

#[tokio::test]
async fn buildings_become_parcel_road_addresses_and_the_refused_are_counted() -> anyhow::Result<()>
{
    let (report, rows) = export(base_zip(&[
        building("B1", "0", (12.0, 3.0), "9999901", "0", (45.0, 0.0)),
        building("B2", "1", (7.0, 0.0), "9999901", "1", (45.0, 1.0)),
        building("B3", "0", (8.0, 0.0), "9999902", "0", (9.0, 0.0)),
        building("", "0", (9.0, 0.0), "9999901", "0", (10.0, 0.0)),
    ])?)
    .await?;
    assert_eq!((report.input_row_count, report.output_row_count), (4, 2));
    assert_eq!(report.road_count, 2);
    assert_eq!(
        report.rejected_row_reasons,
        BTreeMap::from([
            ("blank_building_management_no".to_owned(), 1),
            ("no_road_name".to_owned(), 1),
        ])
    );
    let text = |row: usize, column: &str| rows[row].get(column).cloned().flatten();
    // Sorted by PNU: the mountain lot (2) after the ordinary one (1).
    assert_eq!(text(0, "pnu").as_deref(), Some("9999910100100120003"));
    assert_eq!(text(0, "road_name").as_deref(), Some("가상로"));
    assert_eq!(text(0, "underground").as_deref(), Some("Boolean(false)"));
    assert_eq!(text(0, "building_main_no").as_deref(), Some("Int(45)"));
    assert_eq!(text(1, "pnu").as_deref(), Some("9999910100200070000"));
    assert_eq!(text(1, "underground").as_deref(), Some("Boolean(true)"));
    assert_eq!(text(1, "building_sub_no").as_deref(), Some("Int(1)"));
    let columns: std::collections::BTreeSet<&str> = rows[0].keys().map(String::as_str).collect();
    let contract: std::collections::BTreeSet<&str> = SILVER_JUSO_ROAD_ADDRESS
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| {
            crate::silver_changes::removal_column(&SILVER_JUSO_ROAD_ADDRESS) != Some(*name)
        })
        .collect();
    assert_eq!(columns, contract);
    Ok(())
}

#[tokio::test]
async fn a_repeated_building_is_refused() -> anyhow::Result<()> {
    let repeated = export(base_zip(&[
        building("B1", "0", (12.0, 3.0), "9999901", "0", (45.0, 0.0)),
        building("B1", "0", (12.0, 4.0), "9999901", "0", (46.0, 0.0)),
    ])?)
    .await;
    assert!(repeated.is_err_and(|error| error.to_string().contains("repeat")));
    Ok(())
}

#[test]
fn only_a_sido_folders_building_layer_is_converted() {
    assert!(converts_member("11000/TL_SPBD_BULD.shp"));
    assert!(!converts_member("11000/TL_SPBD_BULD.dbf"));
    assert!(!converts_member("11000/TL_SPRD_MANAGE.shp"));
    assert!(!converts_member("TL_SPBD_BULD.shp"));
    assert!(!converts_member("1100/TL_SPBD_BULD.shp"));
}
