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
    mountain: &'static str,
    lot: (f64, f64),
    road: &'static str,
    underground: &'static str,
    number: (f64, f64),
) -> Vec<(&'static str, Cell)> {
    vec![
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
    zips: Vec<Vec<u8>>,
    changes: bool,
) -> anyhow::Result<(ExportReport, Vec<BTreeMap<String, Option<String>>>)> {
    let root = std::env::temp_dir().join(format!("juso-road-address-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root)?;
    let mut inputs = Vec::new();
    for (index, zip) in zips.into_iter().enumerate() {
        let path = root.join(format!("{index}.zip"));
        fs::write(&path, zip)?;
        inputs.push(InputSource::LocalPath(path));
    }
    let output = root.join("base.parquet");
    let config = ExportConfig {
        inputs,
        changes,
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
async fn an_addresss_buildings_become_its_one_row_and_the_refused_are_counted() -> anyhow::Result<()>
{
    let base = base_zip(&[
        building("0", (12.0, 3.0), "9999901", "0", (45.0, 0.0)),
        building("0", (12.0, 3.0), "9999901", "0", (45.0, 0.0)),
        // A motorway's building number passes 9999.
        building("1", (7.0, 0.0), "9999901", "1", (12486.0, 1.0)),
        building("0", (8.0, 0.0), "9999902", "0", (9.0, 0.0)),
        building("0", (0.0, 0.0), "9999901", "0", (10.0, 0.0)),
    ])?;
    let (report, rows) = export(vec![base], false).await?;
    assert_eq!((report.input_row_count, report.output_row_count), (5, 2));
    assert_eq!(report.road_count, 2);
    assert_eq!(
        report.rejected_row_reasons,
        BTreeMap::from([
            ("duplicate_key".to_owned(), 1),
            ("no_lot_number".to_owned(), 1),
            ("no_road_name".to_owned(), 1),
        ])
    );
    let text = |row: usize, column: &str| rows[row].get(column).cloned().flatten();
    // Sorted by PNU: the mountain lot (2) after the ordinary one (1).
    assert_eq!(text(0, "pnu").as_deref(), Some("9999910100100120003"));
    assert_eq!(
        text(0, "road_address_management_no").as_deref(),
        Some("99999101999990100004500000")
    );
    assert_eq!(text(0, "sigungu_code").as_deref(), Some("99999"));
    assert_eq!(text(0, "road_code").as_deref(), Some("9999901"));
    assert_eq!(text(0, "road_name").as_deref(), Some("가상로"));
    assert_eq!(text(0, "underground").as_deref(), Some("Boolean(false)"));
    assert_eq!(text(0, "building_main_no").as_deref(), Some("Int(45)"));
    assert_eq!(text(0, "row_state"), None);
    assert_eq!(text(1, "pnu").as_deref(), Some("9999910100200070000"));
    assert_eq!(text(1, "underground").as_deref(), Some("Boolean(true)"));
    assert_eq!(text(1, "building_main_no").as_deref(), Some("Int(12486)"));
    assert_eq!(text(1, "building_sub_no").as_deref(), Some("Int(1)"));
    let columns: std::collections::BTreeSet<&str> = rows[0].keys().map(String::as_str).collect();
    let contract: std::collections::BTreeSet<&str> = SILVER_JUSO_ROAD_ADDRESS
        .columns
        .iter()
        .map(|column| column.name)
        .collect();
    assert_eq!(columns, contract);
    Ok(())
}

#[tokio::test]
async fn an_address_on_two_lots_is_refused() -> anyhow::Result<()> {
    let base = base_zip(&[
        building("0", (12.0, 3.0), "9999901", "0", (45.0, 0.0)),
        building("0", (12.0, 4.0), "9999901", "0", (45.0, 0.0)),
    ])?;
    let refused = export(vec![base], false).await;
    assert!(refused.is_err_and(|error| error.to_string().contains("more than one lot")));
    Ok(())
}

/// A day's zip of `lines` in the provider's CP949, as its one table of addresses.
fn changes_zip(member: &str, lines: &[String]) -> anyhow::Result<Vec<u8>> {
    let text = lines.concat();
    let (bytes, _, lossy) = encoding_rs::EUC_KR.encode(&text);
    ensure!(!lossy, "the synthetic text is not CP949");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(member, SimpleFileOptions::default())?;
    zip.write_all(&bytes)?;
    Ok(zip.finish()?.into_inner())
}

/// The change of the address `number` of `가상로` on the lot `lot` for `reason`.
fn change(number: u32, lot: &str, reason: &str) -> String {
    let mut cells = vec![String::new(); 24];
    for (column, value) in [
        (0, format!("9999910199999010{number:05}00000")),
        (1, "9999910100".to_owned()),
        (6, "0".to_owned()),
        (7, lot.to_owned()),
        (8, "0".to_owned()),
        (9, "999999999901".to_owned()),
        (10, "가상로".to_owned()),
        (11, "0".to_owned()),
        (12, number.to_string()),
        (13, "0".to_owned()),
        (20, reason.to_owned()),
    ] {
        cells[column] = value;
    }
    format!("{}\r\n", cells.join("|"))
}

#[tokio::test]
async fn an_addresss_last_change_is_what_it_is_now() -> anyhow::Result<()> {
    let member = "TH_SGCO_RNADR_MST.TXT";
    let (report, rows) = export(
        vec![
            changes_zip(
                member,
                &[
                    change(1, "11", "31"),
                    change(2, "12", "31"),
                    change(3, "13", "34"),
                ],
            )?,
            // A day of further lots alone changes no address.
            changes_zip("TH_SGCO_RNADR_LNBR.TXT", &["x".to_owned()])?,
            changes_zip(
                member,
                &[
                    change(1, "21", "34"),
                    change(2, "", "63"),
                    change(4, "0", "31"),
                ],
            )?,
        ],
        true,
    )
    .await?;
    let now: Vec<_> = rows
        .iter()
        .map(|row| {
            let text = |column: &str| row.get(column).cloned().flatten();
            let change = text("source_record_id")
                .and_then(|record| record.rsplit_once('#').map(|(_, change)| change.to_owned()));
            (
                text("building_main_no"),
                text("pnu"),
                text("row_state"),
                change,
            )
        })
        .collect();
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        now,
        [
            (
                some("Int(3)"),
                some("9999910100100130000"),
                None,
                some("34")
            ),
            // Its first change names it: it was given new here, then changed.
            (
                some("Int(1)"),
                some("9999910100100210000"),
                None,
                some("31")
            ),
            (
                some("Int(0)"),
                some("99999101999990100000200000"),
                some("removed"),
                some("31")
            ),
            // On no lot now: its row ends too.
            (
                some("Int(0)"),
                some("99999101999990100000400000"),
                some("removed"),
                some("31")
            ),
        ]
    );
    assert_eq!((report.input_row_count, report.output_row_count), (6, 4));
    assert_eq!(
        report.rejected_row_reasons,
        BTreeMap::from([
            ("duplicate_key".to_owned(), 2),
            ("no_lot_number".to_owned(), 1),
        ])
    );
    // Days without a change are read and leave no row; a line of another shape is never passed over.
    let none = export(vec![changes_zip("TH_SGCO_RNADR_LNBR.TXT", &[])?], true).await?;
    assert_eq!(none.0.output_row_count, 0);
    for wrong in [
        change(1, "11", "99"),
        change(1, "x", "31"),
        "99999|1\r\n".to_owned(),
    ] {
        assert!(export(vec![changes_zip(member, &[wrong])?], true)
            .await
            .is_err());
    }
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
