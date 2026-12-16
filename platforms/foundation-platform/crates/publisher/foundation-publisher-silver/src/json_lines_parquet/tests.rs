use std::fs;

use duckdb::Connection;
use lakehouse_domain::SILVER_BUILDING_REGISTER_FLOORS;
use serde_json::json;

use super::JsonLinesParquet;
use crate::duckdb_parquet_stage::sql_path;

/// One floor row as the export's JSON Lines spell it; `row_state` is a table column no row holds.
fn line(number: u32) -> String {
    json!({
        "floor_row_id": format!("floor-{number:03}"),
        "mgm_bldrgst_pk": "99999-0001",
        "floor_type_code_raw": "20",
        "floor_type_name_raw": "지상",
        "floor_number_raw": number.to_string(),
        "floor_label_raw": null,
        "floor_kind": "above",
        "floor_number": number,
        "floor_index": number,
        "floor_display_ko": format!("{number}층"),
        "normalization_status": "accepted",
        "normalization_reason": "accepted_numeric_floor",
        "source_record_id": "bronze/source=synthetic/OPN209912310000000013.zip",
        "source_snapshot_id": "synthetic-209912",
        "bronze_object_key": "bronze/source=synthetic/OPN209912310000000013.zip",
        "source_line_number": number,
        "valid_from_utc": "2099-12-01T00:00:00Z",
        "valid_to_utc": null,
        "ingested_at_utc": "2099-12-02T03:04:05.678901234Z",
        "row_checksum_sha256": "0".repeat(64),
        "not_a_column": 1,
    })
    .to_string()
}

/// A row as the tests read it back: key, number, instant, optional text.
type Row = (String, i32, String, Option<String>);

fn rows(path: &std::path::Path) -> anyhow::Result<Vec<Row>> {
    let connection = Connection::open_in_memory()?;
    let mut statement = connection.prepare(&format!(
        "SELECT floor_row_id, floor_number, CAST(epoch(ingested_at_utc) AS BIGINT)::VARCHAR, row_state \
         FROM read_parquet('{}') ORDER BY file_row_number",
        sql_path(path)?
    ))?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn column_type(path: &std::path::Path, column: &str) -> anyhow::Result<String> {
    let connection = Connection::open_in_memory()?;
    Ok(connection.query_row(
        &format!(
            "SELECT column_type FROM (DESCRIBE SELECT * FROM read_parquet('{}')) WHERE column_name = ?",
            sql_path(path)?
        ),
        [column],
        |row| row.get(0),
    )?)
}

#[test]
fn chunks_keep_the_lines_in_order_with_the_tables_columns_and_types() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let output = root.path().join("floors");
    fs::create_dir_all(&output)?;
    fs::write(output.join("part-000009.parquet"), b"stale")?;
    let mut writer =
        JsonLinesParquet::new(&SILVER_BUILDING_REGISTER_FLOORS, output.clone(), Some(2))?;
    for number in 1..=5 {
        writer.write_line(&line(number))?;
    }
    writer.flush()?;
    drop(writer);

    let mut names = fs::read_dir(&output)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    names.sort();
    assert_eq!(
        names,
        [
            "part-000001.parquet",
            "part-000002.parquet",
            "part-000003.parquet"
        ]
    );
    let mut read = Vec::new();
    for name in &names {
        read.extend(rows(&output.join(name))?);
    }
    let expected = (1..=5)
        .map(|number| {
            (
                format!("floor-{number:03}"),
                number,
                "4099863845".to_owned(),
                None,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        read, expected,
        "every line, in order, the instant to its second"
    );
    let first = output.join("part-000001.parquet");
    assert_eq!(column_type(&first, "floor_number")?, "INTEGER");
    assert_eq!(column_type(&first, "source_line_number")?, "BIGINT");
    assert_eq!(
        column_type(&first, "valid_from_utc")?,
        "TIMESTAMP WITH TIME ZONE"
    );
    let columns: Vec<String> = Connection::open_in_memory()?
        .prepare(&format!(
            "DESCRIBE SELECT * FROM read_parquet('{}')",
            sql_path(&first)?
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let contract: Vec<&str> = SILVER_BUILDING_REGISTER_FLOORS
        .columns
        .iter()
        .map(|column| column.name)
        .collect();
    assert_eq!(columns, contract, "the table's columns, nothing else");
    assert_eq!(
        fs::read_dir(root.path())?.count(),
        1,
        "the staged lines and the spill go with the writer"
    );
    Ok(())
}

#[test]
fn no_lines_write_no_file() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    for (name, chunk_rows) in [("single.parquet", None), ("chunks", Some(2))] {
        let output = root.path().join(name);
        let mut writer =
            JsonLinesParquet::new(&SILVER_BUILDING_REGISTER_FLOORS, output.clone(), chunk_rows)?;
        writer.flush()?;
        drop(writer);
        match chunk_rows {
            None => assert!(!output.exists()),
            Some(_) => assert_eq!(fs::read_dir(&output)?.count(), 0),
        }
    }
    Ok(())
}

#[test]
fn a_single_file_is_written_once_and_zero_chunk_rows_is_refused() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let output = root.path().join("single.parquet");
    let mut writer = JsonLinesParquet::new(&SILVER_BUILDING_REGISTER_FLOORS, output.clone(), None)?;
    writer.write_line(&line(1))?;
    writer.flush()?;
    assert_eq!(rows(&output)?.len(), 1);
    assert!(
        writer.write_line(&line(2)).is_err(),
        "a second file would replace the first"
    );
    assert!(JsonLinesParquet::new(
        &SILVER_BUILDING_REGISTER_FLOORS,
        root.path().join("zero"),
        Some(0)
    )
    .is_err());
    Ok(())
}

#[test]
fn a_line_that_does_not_cast_fails_the_writer() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let mut writer = JsonLinesParquet::new(
        &SILVER_BUILDING_REGISTER_FLOORS,
        root.path().join("bad.parquet"),
        None,
    )?;
    writer.write_line(&line(1).replace("\"2099-12-01T00:00:00Z\"", "\"yesterday\""))?;
    assert!(writer.flush().is_err());
    assert!(writer.flush().is_err(), "a failed writer stays failed");
    assert!(!root.path().join("bad.parquet").exists());
    Ok(())
}
