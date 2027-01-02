//! The file data stage reads, keys, links and compares as the Spark job did.
//!
//! The cases are the ones the Spark job's own tests held (`test_data_go_kr_file_data.py`, removed
//! with the job), on local tables. Synthetic codes under 99999 only.

use std::{collections::BTreeMap, io::Write as _};

use anyhow::Context as _;
use chrono::TimeZone as _;
use foundation_publisher_core::{acceptance_gates, lakehouse_data_commit::Cells};
use serde_json::json;

use super::read::decode;
use super::{
    changes, check_edition_size, current, edition_id, file_values, keeps_editions, keeps_events,
    keyed, link, read_file, snapshot_of, staged_edition, Changes, FileDataSource, FileEntry,
    PlaceInputs, PlaceLink, PlannedFile, SHRINK_GATE,
};
use crate::{
    dataset_stage::contract,
    duckdb_parquet_stage::{DuckDbParquetStage, PYTHON_VALUES_SQL},
    place_follow::PlacedBy,
    place_identity_stage::PlacePins,
};

fn stage() -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(PYTHON_VALUES_SQL)?;
    Ok((directory, stage))
}

fn entry(slug: &str, entry: serde_json::Value) -> FileEntry {
    FileEntry {
        slug: slug.to_owned(),
        table: format!("silver.{slug}"),
        entry,
    }
}

fn pins() -> PlacePins {
    PlacePins {
        code_current: 0,
        dong_names: 0,
        parcels: 0,
        titles: 0,
        road_addresses: 0,
        administrative_dongs: 0,
        served_snapshot_id: "e1".to_owned(),
    }
}

#[test]
fn a_file_decodes_strictly_or_is_refused() -> anyhow::Result<()> {
    let (bytes, _, _) = encoding_rs::EUC_KR.encode("역이름");
    assert_eq!(decode(&bytes, "cp949")?, "역이름");
    assert!(decode(b"\xff\xff", "cp949").is_err());
    assert_eq!(decode(b"\xef\xbb\xbfa", "utf-8-sig")?, "a");
    assert!(decode(b"\xff", "utf-8").is_err());
    assert!(decode(b"a", "latin-9").is_err());
    Ok(())
}

#[test]
fn a_first_edition_has_no_floor_of_rows() -> anyhow::Result<()> {
    for file in FileDataSource::compiled()?.files {
        file.check_bounds(1, 0)?;
        file.check_bounds(0, 0)?;
    }
    // The list names the tables a gate judges: a verdict on another is refused.
    assert!(check_edition_size("no_such_file", "silver.no_such_file", 1, 0).is_err());
    Ok(())
}

#[test]
fn an_edition_shrunk_past_the_gate_s_share_is_refused() -> anyhow::Result<()> {
    let share = acceptance_gates::threshold(SHRINK_GATE, "shrink_share")?.value;
    let previous = 1_000;
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let least = (previous as f64 * (1.0 - share)).ceil() as u64;
    let table = FileDataSource::compiled()?
        .files
        .into_iter()
        .find(|file| file.slug == "railway_station")
        .context("the contract lists railway_station")?
        .table();
    check_edition_size("railway_station", &table, least, previous)?;
    assert!(check_edition_size("railway_station", &table, least - 1, previous).is_err());
    // A table with no current row judges no shrink.
    check_edition_size("railway_station", &table, least - 1, 0)?;
    // The list names the tables a gate judges: a verdict on another is refused.
    assert!(
        check_edition_size("railway_station", "silver.no_such_table", least, previous).is_err()
    );
    Ok(())
}

fn station() -> FileEntry {
    entry(
        "railway_station",
        json!({
            "format": "csv", "encoding": "cp949", "header": ["역이름", "주소", "비고"],
            "row_key": {"kind": "columns", "columns": ["역이름"]},
            "place_link": {"kind": "address_pnu", "address_column": "주소"},
        }),
    )
}

fn write_cp949(directory: &std::path::Path, text: &str) -> anyhow::Result<std::path::PathBuf> {
    let path = directory.join("edition.csv");
    let (bytes, _, unmappable) = encoding_rs::EUC_KR.encode(text);
    anyhow::ensure!(!unmappable, "the fixture is not cp949 text");
    std::fs::File::create(&path)?.write_all(&bytes)?;
    Ok(path)
}

#[test]
fn a_csv_edition_is_keyed_by_its_provider_key_and_keeps_every_cell() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = station();
    let path = write_cp949(
        directory.path(),
        "역이름,주소,비고\r\n가상역,합성도 가상시 가나동 8,\"줄\n바꿈 \"\"인용\"\"\"\r\n,,\r\n나상역,,\r\n",
    )?;
    // The record of blank cells is read and left out, under its reason, for the table's row account.
    let read = read_file(&stage, &file, &path)?;
    assert_eq!((read.rows, read.blank), (2, 1));
    assert_eq!(
        read.unkept(),
        vec![foundation_publisher_core::lakehouse_data_commit::Unkept {
            code: None,
            reason: foundation_publisher_core::lakehouse_data_commit::Reason::BLANK_LINE,
            rows: 1,
        }]
    );
    keyed(&stage, &file)?;
    let rows: Vec<(String, String, i32)> = stage
        .connection()
        .prepare("SELECT row_key, provider_fields_json, source_line_number FROM file_keyed ORDER BY _row")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        rows,
        [
            (
                "가상역".to_owned(),
                r#"{"역이름":"가상역","주소":"합성도 가상시 가나동 8","비고":"줄\n바꿈 \"인용\""}"#
                    .to_owned(),
                2
            ),
            // The blank row is left out and still counted: the next row is line 4.
            (
                "나상역".to_owned(),
                r#"{"역이름":"나상역","주소":"","비고":""}"#.to_owned(),
                4
            ),
        ]
    );

    let wrong = write_cp949(directory.path(), "역이름,주소\r\n가상역,어디\r\n")?;
    let Err(refused) = read_file(&stage, &file, &wrong) else {
        anyhow::bail!("another header was read");
    };
    assert!(refused.to_string().contains("header"), "{refused}");
    let repeated = write_cp949(
        directory.path(),
        "역이름,주소,비고\r\n가상역,,\r\n가상역,,\r\n",
    )?;
    read_file(&stage, &file, &repeated)?;
    let Err(refused) = keyed(&stage, &file) else {
        anyhow::bail!("a repeated key was kept");
    };
    assert!(refused.to_string().contains("repeats"), "{refused}");
    Ok(())
}

#[test]
fn a_column_an_edition_may_leave_out_reads_as_an_empty_cell() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let mut file = station();
    file.entry["header"] = json!(["입력일", "역이름", "주소", "비고"]);
    file.entry["optional_header"] = json!(["입력일", "비고"]);
    let path = write_cp949(directory.path(), "역이름,주소\r\n가상역,합성도\r\n")?;
    assert_eq!(read_file(&stage, &file, &path)?.rows, 1);
    keyed(&stage, &file)?;
    let fields: String =
        stage
            .connection()
            .query_row("SELECT provider_fields_json FROM file_keyed", [], |row| {
                row.get(0)
            })?;
    assert_eq!(
        fields,
        r#"{"입력일":"","역이름":"가상역","주소":"합성도","비고":""}"#
    );
    // Any other column left out, and a new one, is still another header, named.
    let wrong = write_cp949(directory.path(), "역이름,소재지\r\n가상역,합성도\r\n")?;
    let Err(refused) = read_file(&stage, &file, &wrong) else {
        anyhow::bail!("another header was read");
    };
    let refused = refused.to_string();
    assert!(
        refused.contains("주소") && refused.contains("소재지"),
        "{refused}"
    );
    Ok(())
}

#[test]
fn a_row_without_a_provider_key_is_keyed_by_its_sha256() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = entry(
        "highway_access_point",
        json!({
            "format": "csv", "encoding": "cp949", "header": ["도", "시군구"],
            "row_key": {"kind": "sha256_of_row"},
            "place_link": {"kind": "legal_dong_by_names", "names": ["도", "시군구"]},
        }),
    );
    let path = write_cp949(directory.path(), "도,시군구\n합성도,가상시\n")?;
    read_file(&stage, &file, &path)?;
    keyed(&stage, &file)?;
    let key: String =
        stage
            .connection()
            .query_row("SELECT row_key FROM file_keyed", [], |row| row.get(0))?;
    // hashlib.sha256("합성도\x1f가상시".encode()).hexdigest()
    let expected: String = stage.connection().query_row(
        "SELECT sha256('합성도' || chr(31) || '가상시')",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(key, expected);
    assert_eq!(key.len(), 64);
    Ok(())
}

#[test]
fn a_standard_pass_is_read_in_header_order_and_counted() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = entry(
        "school_location",
        json!({
            "format": "standard_pages", "header": ["SCHOOL_ID", "NM", "N"],
            "row_key": {"kind": "columns", "columns": ["SCHOOL_ID"]},
            "place_link": {"kind": "address_pnu", "address_columns": ["NM"]},
        }),
    );
    let pass = |total: u64| -> anyhow::Result<std::path::PathBuf> {
        let lines = [
            json!({"kind": "columns", "body": json!({"totalCount": total}).to_string()}),
            json!({"kind": "rows", "body": json!([{"NM": "가", "SCHOOL_ID": "S1", "N": 3}, {"SCHOOL_ID": "S2", "NM": null}]).to_string()}),
        ];
        let path = directory.path().join("pass.gz");
        let mut out = flate2::write::GzEncoder::new(
            std::fs::File::create(&path)?,
            flate2::Compression::default(),
        );
        for line in lines {
            writeln!(out, "{line}")?;
        }
        out.finish()?;
        Ok(path)
    };
    assert_eq!(read_file(&stage, &file, &pass(2)?)?.rows, 2);
    let rows: Vec<(i32, String)> = stage
        .connection()
        .prepare("SELECT source_line_number, cells FROM file_rows ORDER BY _row")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        rows,
        [
            (2, r#"["S1","가","3"]"#.to_owned()),
            (3, r#"["S2","",""]"#.to_owned())
        ]
    );
    let Err(refused) = read_file(&stage, &file, &pass(3)?) else {
        anyhow::bail!("a short pass was read");
    };
    assert!(format!("{refused:#}").contains("reports"), "{refused:#}");
    Ok(())
}

type LinkRow = (i64, Option<String>, Option<String>, Option<String>);

/// The reference tables of a tiny synthetic 법정동 list.
fn reference(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
    stage.connection().execute_batch(&format!(
        "CREATE TABLE place_code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999900000', '합성도 가상시', '존재'),
           ('9999910100', '합성도 가상시 가나동', '존재')) t(region_cd, full_name, status);
         {}",
        crate::place_identity_stage::reference_sql()?
    ))?;
    Ok(())
}

#[test]
fn names_link_to_the_legal_dong_they_name_or_say_why_not() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    reference(&stage)?;
    let file = entry(
        "highway_access_point",
        json!({"format": "csv", "header": ["도", "시군구", "읍면동"], "row_key": {"kind": "sha256_of_row"},
               "place_link": {"kind": "legal_dong_by_names", "names": ["도", "시군구", "읍면동"]}}),
    );
    stage.connection().execute_batch(
        r#"CREATE TABLE rows_in AS SELECT * FROM (VALUES
             (1, '{"도":"합성도","시군구":" 가상시 ","읍면동":"가나동"}'),
             (2, '{"도":"합성도","시군구":"","읍면동":""}'),
             (3, '{"도":"없는도","시군구":"가상시","읍면동":""}'),
             (4, '{"도":"합성도","시군구":"다른시","읍면동":""}')) t(_row, provider_fields_json)"#,
    )?;
    let title = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
        crate::place_identity_stage::TITLE_TABLE.as_str(),
    )
    .context("the titles have a contract")?;
    link(
        &stage,
        &file,
        "rows_in",
        Some(PlaceInputs {
            pins: &pins(),
            title_contract: title,
        }),
    )?;
    let rows: Vec<LinkRow> = stage
        .connection()
        .prepare("SELECT _row, legal_dong_code, administrative_dong_code, legal_dong_unresolved_reason FROM file_link ORDER BY _row")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        rows,
        [
            (1, Some("9999910100".to_owned()), None, None),
            (2, None, None, Some("no_address".to_owned())),
            (3, None, None, Some("unparsed".to_owned())),
            (4, None, None, Some("no_legal_dong".to_owned())),
        ]
    );
    Ok(())
}

#[test]
fn an_edition_appends_its_new_and_changed_keys_and_a_marker_per_vanished_key() -> anyhow::Result<()>
{
    let (_directory, stage) = stage()?;
    let file = station();
    let contract = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
        "silver.railway_station",
    )
    .context("the stations have a contract")?;
    let row = |key: &str, fields: &str, pnu: &str, snapshot: &str| {
        format!(
            "('{key}', '{fields}', {pnu}, NULL, NULL, NULL, NULL, 'bronze/old', 2, '{snapshot}', TIMESTAMPTZ '2026-01-01 00:00:00+00', NULL)"
        )
    };
    let columns = "row_key, provider_fields_json, pnu, pnu_basis, pnu_unresolved_reason, register_pnu, legal_dong_code, \
                   source_record_id, source_line_number, source_snapshot_id, ingested_at_utc, row_state";
    stage.connection().execute_batch(&format!(
        "CREATE TABLE file_current AS SELECT * FROM (VALUES {}, {}, {}) t({columns});
         CREATE TABLE file_staged AS SELECT * FROM (VALUES {}, {}, {}) t({columns});",
        row("same", "{}", "NULL", "old"),
        row("moved", "{}", "NULL", "old"),
        row("gone", "{}", "NULL", "old"),
        row("same", "{}", "NULL", "new"),
        row("moved", "{}", "'9999910100100070000'", "new"),
        row("fresh", "{}", "NULL", "new"),
    ))?;
    let at = chrono::Utc
        .with_ymd_and_hms(2026, 2, 1, 0, 0, 0)
        .single()
        .context("a valid instant")?;
    assert_eq!(
        changes(&stage, &file, contract, "new", at)?,
        Changes {
            appended: 3,
            removed: 1
        }
    );
    let rows: Vec<(String, Option<String>, String, String)> = stage
        .connection()
        .prepare("SELECT row_key, row_state, source_snapshot_id, source_record_id FROM file_changes ORDER BY row_key")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        rows,
        [
            (
                "fresh".to_owned(),
                None,
                "new".to_owned(),
                "bronze/old".to_owned()
            ),
            // The marker is the current row with this edition's id; it keeps the file it came from.
            (
                "gone".to_owned(),
                Some("removed".to_owned()),
                "new".to_owned(),
                "bronze/old".to_owned()
            ),
            (
                "moved".to_owned(),
                None,
                "new".to_owned(),
                "bronze/old".to_owned()
            ),
        ]
    );
    Ok(())
}

#[test]
fn the_rows_of_a_file_are_placed_by_what_its_link_reads() -> anyhow::Result<()> {
    let placed_by = |file: &FileEntry| file.placed_by(contract(&file.table())?);
    let source = FileDataSource::compiled()?;
    for (slug, expected) in [
        ("railway_station", Some(PlacedBy::Address)),
        ("standard_land_price", Some(PlacedBy::Lot)),
        ("highway_access_point", Some(PlacedBy::Area)),
        ("household_count", None),
        ("adm_dong_code_linkage", None),
    ] {
        assert_eq!(placed_by(source.file(slug)?)?, expected, "{slug}");
    }
    // An address link of a table of editions: one row that moved appends the edition whole.
    assert_eq!(placed_by(&factory()?)?, Some(PlacedBy::Lot));
    Ok(())
}

#[test]
fn an_edition_id_is_the_bronze_leaf_without_its_extension() {
    let planned = PlannedFile {
        object_key: "bronze/source=datagokr__port/port-12345.csv".to_owned(),
        landing: String::new(),
        slug: "port".to_owned(),
        path: std::path::PathBuf::new(),
        ledger: serde_json::Value::Null,
    };
    assert_eq!(planned.snapshot_id(), "port-12345");
}

#[test]
fn every_file_loads_the_table_the_contract_names() -> anyhow::Result<()> {
    // W121e: S renamed the 행정동 tables, and a table named after its slug was refused on AWS.
    let source = super::FileDataSource::compiled()?;
    assert_eq!(
        source.file("adm_dong_code_linkage")?.table(),
        "silver.administrative_dong_to_legal_dong"
    );
    Ok(())
}

// --- a file whose table keeps the provider's columns typed, in editions -----------

/// The registered factories' file: the one file of its own lane, its columns made by its SQL.
fn factory() -> anyhow::Result<FileEntry> {
    FileDataSource::compiled_for(Some("registered_factory"))?
        .files
        .into_iter()
        .next()
        .context("the job has its file")
}

fn table(name: &str) -> anyhow::Result<&'static lakehouse_domain::LakehouseTableContract> {
    lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(name)
        .with_context(|| format!("{name} has a contract"))
}

/// A zip of `members` (name, text), each written as CP949 with a UTF-8 name.
fn factory_zip(
    directory: &std::path::Path,
    members: &[(&str, &str)],
) -> anyhow::Result<std::path::PathBuf> {
    let path = directory.join("edition.zip");
    let mut archive = zip::ZipWriter::new(std::fs::File::create(&path)?);
    for (name, text) in members {
        archive.start_file(*name, zip::write::SimpleFileOptions::default())?;
        let (bytes, _, lossy) = encoding_rs::EUC_KR.encode(text);
        anyhow::ensure!(!lossy, "{name} is not CP949 text");
        archive.write_all(&bytes)?;
    }
    archive.finish()?;
    Ok(path)
}

const FACTORY_HEADER: &str = "순번,회사명,단지명,생산품,공장주소";

fn planned(path: std::path::PathBuf) -> PlannedFile {
    PlannedFile {
        object_key: "bronze/source=datagokr__registered_factory/registered_factory-abc.zip"
            .to_owned(),
        landing: String::new(),
        slug: "registered_factory".to_owned(),
        path,
        ledger: serde_json::Value::Null,
    }
}

#[test]
fn a_job_s_lane_loads_only_its_files_and_the_lane_of_no_job_none_of_them() -> anyhow::Result<()> {
    let job = FileDataSource::compiled_for(Some("registered_factory"))?;
    let slugs = job
        .files
        .iter()
        .map(|file| file.slug.as_str())
        .collect::<Vec<_>>();
    assert_eq!(slugs, ["registered_factory"]);
    assert_eq!(job.files[0].table(), "silver.registered_factory");
    assert!(FileDataSource::compiled()?
        .file("registered_factory")
        .is_err());
    assert!(FileDataSource::compiled_for(Some("no_such_job")).is_err());
    job.files[0].check_bounds(1, 0)?;
    Ok(())
}

#[test]
fn a_typed_edition_is_its_data_member_its_columns_made_by_the_contract_s_sql() -> anyhow::Result<()>
{
    type Row = (
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        i32,
    );
    let (directory, stage) = stage()?;
    let file = factory()?;
    let text = format!(
        "{FACTORY_HEADER}\r\n1, 합성산업 ,가상단지,\"부품, 금형\", 합성도 가상시 가나동 99-1 \r\n,,,,\r\n둘,가상정밀,,,\r\n3,짧은줄\r\n"
    );
    let path = factory_zip(
        directory.path(),
        &[
            ("안내/항목설명.csv", "항목,설명\r\n"),
            ("전국등록공장현황_20990131.csv", &text),
        ],
    )?;
    assert_eq!(read_file(&stage, &file, &path)?.rows, 3);
    let serials = Cells {
        written: 3,
        unread: 1,
    };
    assert_eq!(
        keyed(&stage, &file)?,
        BTreeMap::from([("serial_no".to_owned(), serials)])
    );
    let rows: Vec<Row> = stage
        .connection()
        .prepare(
            "SELECT serial_no, company_name, complex_name, products, factory_address_raw, source_line_number \
             FROM file_keyed ORDER BY _row",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
        })?
        .collect::<Result<_, _>>()?;
    let text = |value: &str| Some(value.to_owned());
    assert_eq!(
        rows,
        [
            (
                Some(1),
                text("합성산업"),
                text("가상단지"),
                text("부품, 금형"),
                text("합성도 가상시 가나동 99-1"),
                2
            ),
            // The blank row is left out and still counted; a 순번 that is no number is none.
            (None, text("가상정밀"), None, None, None, 4),
            // A short row reads as empty cells.
            (Some(3), text("짧은줄"), None, None, None, 5),
        ]
    );
    let contract = table("silver.registered_factory")?;
    assert!(keeps_editions(contract));
    assert_eq!(edition_id(&file, contract, &planned(path))?, "20990131");
    Ok(())
}

#[test]
fn a_typed_edition_with_another_header_a_longer_row_or_two_dates_is_refused() -> anyhow::Result<()>
{
    let (directory, stage) = stage()?;
    let file = factory()?;
    let contract = table("silver.registered_factory")?;
    let line = format!("{FACTORY_HEADER}\r\n1,합성산업,,,\r\n");
    let two = factory_zip(
        directory.path(),
        &[
            ("현황_20990131.csv", line.as_str()),
            ("현황_20990228.csv", line.as_str()),
        ],
    )?;
    let Err(refused) = edition_id(&file, contract, &planned(two)) else {
        anyhow::bail!("two dates made one edition");
    };
    assert!(refused.to_string().contains("one edition"), "{refused}");
    for (text, message) in [
        ("순번,회사명\r\n1,합성산업\r\n".to_owned(), "header"),
        (
            format!("{FACTORY_HEADER}\r\n1,합성산업,,,,넘침\r\n"),
            "cells",
        ),
    ] {
        let path = factory_zip(directory.path(), &[("현황_20990131.csv", &text)])?;
        let Err(refused) = read_file(&stage, &file, &path) else {
            anyhow::bail!("{message}: the zip was read");
        };
        assert!(format!("{refused:#}").contains(message), "{refused:#}");
    }
    Ok(())
}

#[test]
fn an_edition_of_a_table_of_editions_is_appended_whole_and_read_as_one_row_a_line(
) -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let file = factory()?;
    let contract = table("silver.registered_factory")?;
    let row = |serial: i64, line: i32| {
        format!(
            "({serial}, 'a', NULL, NULL, NULL, NULL, NULL, 'no_address', NULL, NULL, NULL, 'bronze/x', {line}, '20990131', TIMESTAMPTZ '2099-01-31 00:00:00+00')"
        )
    };
    stage.connection().execute_batch(&format!(
        "CREATE TABLE file_staged AS SELECT * FROM (VALUES {}, {}) t(serial_no, company_name, complex_name, products, \
         factory_address_raw, pnu, pnu_basis, pnu_unresolved_reason, register_pnu, pnu_candidate_count, legal_dong_code, \
         source_record_id, source_line_number, source_snapshot_id, ingested_at_utc)",
        row(1, 2),
        row(2, 3)
    ))?;
    let at = chrono::Utc
        .with_ymd_and_hms(2099, 2, 1, 0, 0, 0)
        .single()
        .context("a valid instant")?;
    assert_eq!(
        changes(&stage, &file, contract, "20990131", at)?,
        Changes {
            appended: 2,
            removed: 0
        }
    );
    // A load that holds each line twice is read as one row a line.
    stage.connection().execute_batch(
        "CREATE TABLE held AS SELECT * FROM file_staged UNION ALL SELECT * FROM file_staged",
    )?;
    assert_eq!(current(&stage, &file, contract, "held", "TRUE")?, 2);
    Ok(())
}

// --- a Bronze file of another source contract: the official PNU change record -----

/// The official record's fixture as a zip of its one member; its path and its bytes' SHA-256.
fn history_zip(
    directory: &std::path::Path,
    member: &str,
) -> anyhow::Result<(std::path::PathBuf, String)> {
    let path = directory.join("history.zip");
    {
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&path)?);
        archive.start_file(member, zip::write::SimpleFileOptions::default())?;
        archive.write_all(include_bytes!("fixtures/parcel_number_change_history.txt"))?;
        archive.finish()?;
    }
    let checksum = <sha2::Sha256 as sha2::Digest>::digest(std::fs::read(&path)?)
        .iter()
        .fold(String::new(), |mut hex, byte| {
            use std::fmt::Write as _;
            // Writing to a String cannot fail.
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    Ok((path, checksum))
}

#[test]
fn the_official_pnu_change_record_reads_folds_and_quarantines_as_its_reader_did(
) -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = FileDataSource::compiled_for(Some("parcel_number_change_history"))?
        .files
        .into_iter()
        .next()
        .context("the job has its file")?;
    assert_eq!(file.source_slug(), "vworldkr__parcel_number_change_history");
    assert_eq!(file.place_link()?, PlaceLink::Unlinked);
    let expected: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/parcel_number_change_history.rows.json"
    ))?;
    let member = expected["regions"][0][0].as_str().context("a member")?;
    let region = expected["regions"][0][1].as_str().context("a region")?;
    let (path, checksum) = history_zip(directory.path(), member)?;
    let collected = expected["collected"].as_str().context("a collection day")?;
    let mut planned = PlannedFile {
        object_key: format!(
            "bronze/source=vworldkr__parcel_number_change_history/MK30527-1--sha256-{checksum}.zip"
        ),
        landing: String::new(),
        slug: file.slug.clone(),
        path,
        ledger: json!({"provider_updated_at": "2099-07-10", "collected_at": format!("{collected}T03:00:00+00:00")}),
    };
    file.check_bronze_key(&planned)?;
    read_file(&stage, &file, &planned.path)?;
    file_values(&stage, &file, &planned)?;
    keyed(&stage, &file)?;
    let rows = stage
        .connection()
        .prepare(
            "SELECT json_array(old_pnu, new_pnu, is_dong_level, reason_code, CAST(changed_on AS VARCHAR), \
             changed_on_raw, quarantine_reason, source_sigungu_code, source_line_number, duplicate_count)::VARCHAR, \
             source_file_name, source_region_code, CAST(provider_updated_on AS VARCHAR) \
             FROM file_keyed ORDER BY source_line_number",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let read = rows
        .iter()
        .map(|(row, _, _, _)| serde_json::from_str::<serde_json::Value>(row))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(serde_json::Value::Array(read), expected["rows"]);
    assert!(rows
        .iter()
        .all(|(_, name, code, day)| name == member && code == region && day == "2099-07-10"));
    let contract = table("silver.parcel_number_change_history")?;
    assert!(keeps_events(contract));
    let snapshot = snapshot_of(&stage, &file, contract, &planned)?;
    assert_eq!(snapshot, "MK30527-1@2099-07-10");
    // An event the table holds is not appended again. The file links no place, so it needs no pins:
    // the job that loads it alone pins none.
    link(&stage, &file, "file_keyed", None)?;
    let at = chrono::Utc
        .with_ymd_and_hms(2099, 7, 15, 0, 0, 0)
        .single()
        .context("a valid instant")?;
    staged_edition(&stage, contract, &planned, &snapshot, at)?;
    stage.connection().execute_batch(
        "CREATE TABLE held AS SELECT * FROM file_staged ORDER BY source_line_number LIMIT 1",
    )?;
    current(&stage, &file, contract, "held", "TRUE")?;
    assert_eq!(
        changes(&stage, &file, contract, &snapshot, at)?,
        Changes {
            appended: 8,
            removed: 0
        }
    );
    // A key naming other bytes is refused.
    planned.object_key = planned.object_key.replace(&checksum, &"0".repeat(64));
    assert!(file.check_bronze_key(&planned).is_err());
    assert!(
        regex::Regex::new(file.left_in_bronze().context("the .xlsx")?)?.is_match(
            "bronze/source=vworldkr__parcel_number_change_history/MK30527-20--sha256-00.xlsx"
        )
    );
    Ok(())
}

/// A member with no quoting, in the second encoding its contract names: a line ends where Python's `str.splitlines`
/// ends it, and a row is numbered by its line.
#[test]
fn a_member_with_no_quoting_ends_its_lines_where_python_does() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = entry(
        "split",
        json!({
            "format": "zip",
            "member": {
                "name_pattern": "\\.txt$", "encoding": ["utf-8", "cp949"], "quoting": "none",
                "delimiter": "|", "header": ["번호", "이름"],
            },
        }),
    );
    let (text, _, unmappable) =
        encoding_rs::EUC_KR.encode("번호|이름\r\n1|\"가\r2|나\u{b}\u{1c}3|다\n\n4|라");
    anyhow::ensure!(!unmappable, "the fixture is not cp949 text");
    let path = directory.path().join("edition.zip");
    let mut archive = zip::ZipWriter::new(std::fs::File::create(&path)?);
    archive.start_file("split.txt", zip::write::SimpleFileOptions::default())?;
    archive.write_all(&text)?;
    archive.finish()?;
    assert_eq!(read_file(&stage, &file, &path)?.rows, 4);
    let rows = stage
        .connection()
        .prepare("SELECT source_line_number || ' ' || cells FROM file_rows ORDER BY _row")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        rows,
        [
            r#"2 ["1","\"가"]"#,
            r#"3 ["2","나"]"#,
            r#"5 ["3","다"]"#,
            r#"7 ["4","라"]"#,
        ]
    );
    Ok(())
}

/// The two layouts of the 표준지 known: this year's, and 1996's with another encoding and no lot code. Each row is
/// keyed by its year, which only the ledger says.
#[test]
fn a_standard_land_price_is_keyed_by_its_lot_and_year_in_either_layout() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let source = FileDataSource::compiled()?;
    let entry = source.file("standard_land_price")?;
    let table = contract(&entry.table())?;
    let load = |text: &str, cp949: bool, year: Option<&str>| -> anyhow::Result<Vec<_>> {
        let path = if cp949 {
            write_cp949(directory.path(), text)?
        } else {
            let path = directory.path().join("edition.csv");
            std::fs::write(&path, format!("\u{feff}{text}"))?;
            path
        };
        let planned = PlannedFile {
            object_key: "bronze/source=datagokr__standard_land_price/a--sha256-00.csv".to_owned(),
            landing: String::new(),
            slug: entry.slug.clone(),
            path,
            ledger: json!({"earlier_edition": !cp949, "edition_year": year}),
        };
        assert!(!entry.recorded_without_rows(table, &planned));
        let file = entry.as_laid_out(&planned.path)?;
        read_file(&stage, &file, &planned.path)?;
        file_values(&stage, &file, &planned)?;
        keyed(&stage, &file)?;
        let rows = stage
            .connection()
            .prepare(
                "SELECT replace(row_key, chr(31), '|'), \
                        json_extract_string(provider_fields_json, '$.\"토지대장번호(PNU)\"'), \
                        json_extract_string(provider_fields_json, '$.\"가격기준연도\"'), \
                        json_extract_string(provider_fields_json, '$.\"공시지가\"') \
                 FROM file_keyed ORDER BY _row",
            )?
            .query_map([], |row| {
                Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
            })?
            .collect::<Result<Vec<[String; 4]>, _>>()?;
        Ok(rows)
    };
    let header = entry.header()?;
    let lot = "9999910100100120000";
    let row = header
        .iter()
        .map(|title| match title.as_str() {
            "토지대장번호(PNU)" => lot,
            "공시지가" => "1800",
            _ => "",
        })
        .collect::<Vec<_>>()
        .join(",");
    let current = format!("{}\r\n{row}\r\n", header.join(","));
    assert_eq!(
        load(&current, true, Some("2099"))?,
        [[&format!("{lot}|2099"), lot, "2099", "1800"]]
    );
    let Err(refused) = load(&current, true, None) else {
        anyhow::bail!("an edition of no known year was read");
    };
    assert!(refused.to_string().contains("가격기준연도"), "{refused}");

    let old = "일련번호,시군구,읍면동리,지번구분,본번지,부번지,시도명,시군구명,소재지,지목,면적,용도지역1,\
               용도지역2,이용상황,주위환경,지세명,형상명,도로교통,공시지가,지리적위치1,지리적위치2,방위";
    let rest = "합성도,가상시,가나동,답,1.0,,,답,,평지,정방형,,1900,,,";
    // The same lot on two rows, then one whose number is no number.
    let text = format!(
        "{old}\n7,99999,10100,1,12,0,{rest}\n8,99999,10100,1,12,0,{rest}\n9,99999,10100,9,99가,0,{rest}\n"
    );
    let block = "99999101009099가0000";
    assert_eq!(
        load(&text, false, Some("2096"))?,
        [
            [&format!("{lot}|2096|99999|7"), lot, "2096", "1900"],
            [&format!("{lot}|2096|99999|8"), lot, "2096", "1900"],
            [&format!("{block}|2096|99999|9"), block, "2096", "1900"],
        ]
    );
    let Err(refused) = load("일련번호,처음 보는 칸\n1,2\n", false, Some("2097")) else {
        anyhow::bail!("an unknown layout was read");
    };
    assert!(refused.to_string().contains("처음 보는 칸"), "{refused}");
    Ok(())
}

/// An earlier edition of the shops landed after this quarter's, and its rows would have become the current ones; a
/// year of the 표준지 and a month of the population are their own periods, so an earlier one loads.
#[test]
fn an_earlier_edition_loads_only_beside_the_newer_ones() -> anyhow::Result<()> {
    let source = FileDataSource::compiled()?;
    for (slug, unread) in [
        ("commercial_district", true),
        ("standard_land_price", false),
        ("dong_population", false),
    ] {
        let file = source.file(slug)?;
        let table = contract(&file.table())?;
        let mut planned = PlannedFile {
            object_key: format!("bronze/source=datagokr__{slug}/{slug}--sha256-00.csv"),
            landing: String::new(),
            slug: slug.to_owned(),
            path: std::path::PathBuf::new(),
            ledger: json!({"earlier_edition": true}),
        };
        assert_eq!(
            file.recorded_without_rows(table, &planned),
            unread,
            "{slug}"
        );
        planned.ledger = json!({"earlier_edition": false});
        assert!(!file.recorded_without_rows(table, &planned), "{slug}");
    }
    Ok(())
}

/// The three layouts of one edition's members (20251231): UTF-8, UTF-8 with a cell under no title, and CP949 with one
/// more and an unquoted comma in a company's name. Every row is one line of the file, and no number of a business is
/// in the table.
#[test]
fn an_insurance_edition_reads_its_three_members_as_one_file() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let source = FileDataSource::compiled()?;
    let file = source.file("employment_insurance_workplace")?;
    let table = contract(&file.table())?;
    let header = file.header()?;
    let row = |name: &str, business: &str, code: &str| {
        header
            .iter()
            .map(|title| match title.as_str() {
                "사업장명" => name,
                "사업장주소" => "합성도 가상시 가나로 8",
                "사업자등록번호" => business,
                "사업장관리번호" => "99999999990",
                "고용보험 상시근로자수" => "12",
                "고용보험 업종코드(제11차)" => code,
                // Filled, as in the file: a joined row is told from one of the untitled column by its last cell.
                "고용보험 업종명(제11차)" => "가상업",
                _ => "",
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let titles = header.join(",");
    let one = format!(
        "\u{feff}{titles}\r\n{}\r\n",
        row("가상도금", "9999999999", "25922")
    );
    let two = format!(
        "\u{feff}{titles},\r\n{},\r\n{}\r\n",
        row("나상농장", "999-99-99999", "1159"),
        row("Synthetic Co.,Ltd", "9999999998", "")
    );
    let three = format!("{titles},\r\n{},\r\n", row("다상건설", "", "본사"));
    let (three, _, unmappable) = encoding_rs::EUC_KR.encode(&three);
    anyhow::ensure!(!unmappable, "the fixture is not cp949 text");
    let path = directory.path().join("edition.zip");
    let write = |members: &[&[u8]]| -> anyhow::Result<()> {
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&path)?);
        for (at, bytes) in members.iter().enumerate() {
            archive.start_file(
                format!("현황_20991231({}).csv", at + 1),
                zip::write::SimpleFileOptions::default(),
            )?;
            archive.write_all(bytes)?;
        }
        archive.finish()?;
        Ok(())
    };
    write(&[one.as_bytes(), two.as_bytes(), &three])?;
    assert_eq!(read_file(&stage, file, &path)?.rows, 4);
    keyed(&stage, file)?;
    let rows = stage
        .connection()
        .prepare(
            "SELECT concat_ws('|', source_line_number, company_name, coalesce(industry_code, '-'), \
                    employment_worker_count, coalesce(accident_worker_count, -1), \
                    coalesce(business_first_line, -1)) FROM file_keyed ORDER BY _row",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    assert_eq!(
        rows,
        [
            "2|가상도금|25922|12|-1|2",
            "4|나상농장|01159|12|-1|2",
            "5|Synthetic Co.,Ltd|-|12|-1|5",
            "7|다상건설|-|12|-1|-1",
        ]
    );
    let planned = planned(path.clone());
    assert_eq!(edition_id(file, table, &planned)?, "20991231");
    // A cell under no title is no company's comma when the row has every cell besides.
    let long = format!("{titles},\r\n{},덤,\r\n", row("라상", "", ""));
    write(&[long.as_bytes()])?;
    assert!(read_file(&stage, file, &path).is_err());
    Ok(())
}

/// The editions no load reads yet are named by their bytes, so the plan leaves them out before it fetches them.
#[test]
fn an_edition_known_to_be_no_better_than_the_one_read_stays_in_bronze() -> anyhow::Result<()> {
    let source = FileDataSource::compiled()?;
    for (slug, unread, read) in [
        (
            "employment_insurance_workplace",
            "c40ab7bd00.zip",
            "7d524d0b00.zip",
        ),
        ("railway_station", "1fe7f89500.csv", "7d524d0b00.csv"),
    ] {
        let pattern = source.file(slug)?.left_in_bronze().context(slug)?;
        let left = regex::Regex::new(pattern)?;
        let key = |file: &str| format!("bronze/source=datagokr__{slug}/a--sha256-{file}");
        assert!(left.is_match(&key(unread)), "{slug}");
        assert!(!left.is_match(&key(read)), "{slug}");
    }
    Ok(())
}
