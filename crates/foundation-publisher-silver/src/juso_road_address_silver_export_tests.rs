use std::io::{Cursor, Write as _};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;

/// A zip of `members`, each its lines in the provider's CP949 (no real code or place).
fn zip(members: &[(&str, &[String])]) -> anyhow::Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (member, lines) in members {
        let text = lines.concat();
        let (bytes, _, lossy) = encoding_rs::EUC_KR.encode(&text);
        ensure!(!lossy, "the synthetic text is not CP949");
        zip.start_file(*member, SimpleFileOptions::default())?;
        zip.write_all(&bytes)?;
    }
    Ok(zip.finish()?.into_inner())
}

type Rows = Vec<BTreeMap<String, Option<String>>>;

/// The export of `zips` and, when it converted, its handoff's rows, each column as text. `sido`: a month's zip, which
/// holds these.
async fn export(
    table: &'static Table,
    zips: Vec<Vec<u8>>,
    sido: Option<&str>,
) -> anyhow::Result<(ExportReport, Rows)> {
    export_after(table, 0, zips, sido).await
}

/// [`export`], the first `before` of the days from before the month they are laid on.
async fn export_after(
    table: &'static Table,
    before: usize,
    zips: Vec<Vec<u8>>,
    sido: Option<&str>,
) -> anyhow::Result<(ExportReport, Rows)> {
    let root = std::env::temp_dir().join(format!("juso-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root)?;
    let mut inputs = Vec::new();
    for (index, zip) in zips.into_iter().enumerate() {
        let path = root.join(format!("{index}.zip"));
        fs::write(&path, zip)?;
        inputs.push(InputSource::LocalPath(path));
    }
    let output = root.join("base.parquet");
    let config = ExportConfig {
        table,
        inputs,
        changes: sido.is_none(),
        before,
        sido: sido.map(|codes| codes.split(',').map(str::to_owned).collect()),
        output: OutputSink::LocalPath(output.clone()),
        summary_path: Some(root.join("summary.json")),
        source_snapshot_id: "jusogokr-road-address-korean-full:20991130".to_owned(),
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

/// The line of the address `number` of `가상로` in 시도 `sido`, on the lot `lot`; of a month's file when `reason` is blank.
fn address(sido: &str, number: u32, lot: &str, reason: &str) -> String {
    let mut cells = vec![String::new(); 24];
    for (column, value) in [
        (0, format!("{sido}99910199999010{number:05}00000")),
        (1, format!("{sido}99910100")),
        (6, "0".to_owned()),
        (7, lot.to_owned()),
        (8, "0".to_owned()),
        (9, format!("{sido}9999999901")),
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

/// The line of a further lot of that address: `lot`, on a mountain.
fn further(sido: &str, number: u32, lot: &str, reason: &str) -> String {
    let mut cells = vec![String::new(); 14];
    for (column, value) in [
        (0, format!("{sido}99910199999010{number:05}00000")),
        (1, format!("{sido}99910100")),
        (6, "1".to_owned()),
        (7, lot.to_owned()),
        (8, "2".to_owned()),
        (13, reason.to_owned()),
    ] {
        cells[column] = value;
    }
    format!("{}\r\n", cells.join("|"))
}

fn month() -> anyhow::Result<Vec<u8>> {
    zip(&[
        (
            "rnaddrkor_ga.txt",
            &[
                address("99", 45, "12", ""),
                // A motorway's building number passes 9999.
                address("99", 12486, "7", ""),
                address("99", 10, "0", ""),
            ],
        ),
        ("rnaddrkor_na.txt", &[address("98", 1, "3", "")]),
        (
            "jibun_rnaddrkor_ga.txt",
            &[further("99", 45, "13", ""), further("99", 45, "14", "")],
        ),
        ("jibun_rnaddrkor_na.txt", &[further("98", 1, "4", "")]),
    ])
}

fn text(row: &BTreeMap<String, Option<String>>, column: &str) -> Option<String> {
    row.get(column).cloned().flatten()
}

/// The 시도 of a row's PNU, and its 산 digit and lot numbers.
fn lot(row: &BTreeMap<String, Option<String>>) -> (String, String) {
    let pnu = text(row, "pnu").unwrap_or_default();
    (pnu[..2].to_owned(), pnu[10..].to_owned())
}

fn columns(row: &BTreeMap<String, Option<String>>) -> BTreeSet<&str> {
    row.keys().map(String::as_str).collect()
}

fn contract_columns(table: &Table) -> BTreeSet<&'static str> {
    table.contract.columns.iter().map(|c| c.name).collect()
}

#[tokio::test]
async fn a_months_zip_gives_every_address_and_every_further_lot() -> anyhow::Result<()> {
    let (report, rows) = export(&ROAD_ADDRESS, vec![month()?], Some("98,99")).await?;
    assert_eq!((report.input_row_count, report.output_row_count), (4, 3));
    assert_eq!(
        report.rejected_row_reasons,
        BTreeMap::from([("no_lot_number".to_owned(), 1)])
    );
    // Sorted by PNU.
    let pnus: Vec<_> = rows.iter().map(lot).collect();
    assert_eq!(
        pnus,
        [
            ("98".to_owned(), "100030000".to_owned()),
            ("99".to_owned(), "100070000".to_owned()),
            ("99".to_owned(), "100120000".to_owned())
        ]
    );
    let row = &rows[2];
    assert_eq!(
        text(row, "road_address_management_no").as_deref(),
        Some("99999101999990100004500000")
    );
    assert_eq!(text(row, "sigungu_code").as_deref(), Some("99999"));
    assert_eq!(text(row, "road_code").as_deref(), Some("9999901"));
    assert_eq!(text(row, "road_name").as_deref(), Some("가상로"));
    assert_eq!(text(row, "underground").as_deref(), Some("Boolean(false)"));
    assert_eq!(text(row, "building_main_no").as_deref(), Some("Int(45)"));
    assert_eq!(
        text(&rows[1], "building_main_no").as_deref(),
        Some("Int(12486)")
    );
    assert_eq!(text(row, "row_state"), None);
    assert_eq!(columns(row), contract_columns(&ROAD_ADDRESS));

    let (report, rows) = export(&RELATED_LOT, vec![month()?], Some("98,99")).await?;
    assert_eq!((report.input_row_count, report.output_row_count), (3, 3));
    let lots: Vec<_> = rows
        .iter()
        .map(|row| (text(row, "road_address_management_no"), lot(row)))
        .collect();
    let of = |number: &str, sido: &str, lot: &str| {
        (Some(number.to_owned()), (sido.to_owned(), lot.to_owned()))
    };
    assert_eq!(
        lots,
        [
            of("98999101999990100000100000", "98", "200040002"),
            of("99999101999990100004500000", "99", "200130002"),
            of("99999101999990100004500000", "99", "200140002"),
        ]
    );
    assert_eq!(columns(&rows[0]), contract_columns(&RELATED_LOT));
    Ok(())
}

#[tokio::test]
async fn a_months_zip_without_a_sido_of_its_day_or_a_table_of_one_is_refused() -> anyhow::Result<()>
{
    for day in ["97,98,99", "99"] {
        let refused = export(&ROAD_ADDRESS, vec![month()?], Some(day)).await;
        assert!(refused.is_err_and(|error| error.to_string().contains("those of its month")));
    }
    let one = zip(&[
        ("rnaddrkor_ga.txt", &[address("99", 45, "12", "")]),
        ("rnaddrkor_na.txt", &[address("98", 1, "3", "")]),
        ("jibun_rnaddrkor_ga.txt", &[further("99", 45, "13", "")]),
    ])?;
    assert!(export(&RELATED_LOT, vec![one], Some("99")).await.is_err());
    Ok(())
}

#[tokio::test]
async fn a_further_lot_is_begun_and_ended_by_its_days() -> anyhow::Result<()> {
    let day = |lines: &[String]| zip(&[("AlterD.TH_SGCO_RNADR_LNBR.TXT", lines)]);
    let (report, rows) = export(
        &RELATED_LOT,
        vec![
            day(&[further("99", 1, "11", "31"), further("99", 1, "12", "63")])?,
            // A day on which the table did not change.
            day(&["No Data".to_owned()])?,
            day(&[further("99", 1, "11", "63"), further("99", 2, "11", "31")])?,
        ],
        None,
    )
    .await?;
    let now: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                text(row, "pnu").unwrap_or_default()[11..15].to_owned(),
                text(row, "row_state"),
            )
        })
        .collect();
    let gone = Some(REMOVED.to_owned());
    assert_eq!(
        now,
        [
            ("0011".to_owned(), gone.clone()),
            ("0011".to_owned(), None),
            ("0012".to_owned(), gone),
        ]
    );
    assert_eq!((report.input_row_count, report.output_row_count), (4, 3));
    Ok(())
}

#[tokio::test]
async fn an_addresss_last_change_is_what_it_is_now() -> anyhow::Result<()> {
    let day = |lines: &[String]| zip(&[("TH_SGCO_RNADR_MST.TXT", lines)]);
    let (report, rows) = export(
        &ROAD_ADDRESS,
        vec![
            day(&[
                address("99", 1, "11", "31"),
                address("99", 2, "12", "31"),
                address("99", 3, "13", "34"),
            ])?,
            // A day of further lots alone changes no address.
            zip(&[("TH_SGCO_RNADR_LNBR.TXT", &["x".to_owned()])])?,
            day(&["No Data".to_owned()])?,
            day(&[
                address("99", 1, "21", "34"),
                address("99", 2, "", "63"),
                address("99", 4, "0", "31"),
            ])?,
        ],
        None,
    )
    .await?;
    let now: Vec<_> = rows
        .iter()
        .map(|row| {
            let text = |column: &str| row.get(column).cloned().flatten();
            let change = text("source_record_id")
                .and_then(|record| record.rsplit_once('#').map(|(_, change)| change.to_owned()));
            (
                text("road_address_management_no"),
                text("pnu"),
                text("row_state"),
                change,
            )
        })
        .collect();
    let some = |text: &str| Some(text.to_owned());
    let number = |line: u8| Some(format!("9999910199999010{line:05}00000"));
    assert_eq!(
        now,
        [
            (number(2), some("-"), some("removed"), some("31")),
            // On no lot now: its row ends too.
            (number(4), some("-"), some("removed"), some("31")),
            (number(3), some("9999910100100130000"), None, some("34")),
            // Its first change names it: it was given new here, then changed.
            (number(1), some("9999910100100210000"), None, some("31")),
        ]
    );
    assert_eq!((report.input_row_count, report.output_row_count), (6, 4));
    assert_eq!(
        report.rejected_row_reasons,
        BTreeMap::from([
            ("duplicate_key".to_owned(), 2),
            // The ended address's line names no lot it last stood on.
            ("invalid_lot_number".to_owned(), 1),
            ("no_lot_number".to_owned(), 1),
        ])
    );
    // Days without a change are read and leave no row; a line of another shape is never passed over.
    let none = export(&ROAD_ADDRESS, vec![day(&[])?], None).await?;
    assert_eq!(none.0.output_row_count, 0);
    for wrong in [
        address("99", 1, "11", "99"),
        address("99", 1, "x", "31"),
        "99999|1\r\n".to_owned(),
    ] {
        assert!(export(&ROAD_ADDRESS, vec![day(&[wrong])?], None)
            .await
            .is_err());
    }
    Ok(())
}

/// An ended address says what it last was beside its ending, and a day from before the month says that alone.
#[tokio::test]
async fn an_ended_address_says_its_last_lot_and_an_older_day_nothing_else() -> anyhow::Result<()> {
    let day = |lines: &[String]| zip(&[("TH_SGCO_RNADR_MST.TXT", lines)]);
    let (report, rows) = export_after(
        &ROAD_ADDRESS,
        2,
        vec![
            day(&[address("99", 1, "11", "63"), address("99", 2, "12", "31")])?,
            day(&[address("99", 1, "13", "63"), address("99", 3, "0", "63")])?,
            day(&[address("99", 4, "14", "63"), address("99", 5, "15", "34")])?,
        ],
        None,
    )
    .await?;
    let mut now: Vec<_> = rows
        .iter()
        .map(|row| {
            let number = text(row, "road_address_management_no").unwrap_or_default();
            let pnu = text(row, "pnu").unwrap_or_default();
            let state = text(row, "row_state").unwrap_or_default();
            format!(
                "{} {} {state}",
                &number[20..21],
                pnu.get(11..15).unwrap_or("-")
            )
        })
        .collect();
    now.sort();
    assert_eq!(
        now,
        ["1 0013 ended", "4 - removed", "4 0014 ended", "5 0015 "]
    );
    assert_eq!((report.input_row_count, report.output_row_count), (6, 4));
    assert_eq!(
        report.rejected_row_reasons,
        BTreeMap::from([("duplicate_key".to_owned(), 1), (NO_LOT.to_owned(), 1)])
    );
    // A reason of its own ends nothing on an older day; every line and zip that cannot be read is told at once.
    let told = export_after(
        &ROAD_ADDRESS,
        3,
        vec![
            day(&["99999|1\r\n".to_owned(), address("99", 1, "11", "70")])?,
            b"no zip".to_vec(),
            day(&[address("99", 1, "11", "x")])?,
        ],
        None,
    )
    .await
    .err()
    .context("lines that cannot be read were taken")?;
    let told = format!("{told:#}");
    assert!(told.starts_with("3 zips or lines cannot be read"), "{told}");
    for part in ["0.zip: line 1,", "1.zip: ", "2.zip: line 3,"] {
        assert!(told.contains(part), "{part} is not in: {told}");
    }
    Ok(())
}
