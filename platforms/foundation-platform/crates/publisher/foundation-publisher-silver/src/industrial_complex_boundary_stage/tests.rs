//! One boundary file's rows on synthetic inputs (made-up codes and ids): the join gives the id and the
//! 시도, a boundary with no complex or no 시도 is counted and dropped, and the refusals.

use std::io::Write as _;

use duckdb::Connection;

use super::*;
use crate::duckdb_parquet_stage::contract_table;

/// The WKB of the empty geometry collection and its SHA-256: any bytes do, the stage reads none.
const WKB_HEX: &str = "010700000000000000";

fn checksum() -> anyhow::Result<String> {
    let connection = Connection::open_in_memory()?;
    Ok(
        connection.query_row(&format!("SELECT sha256(unhex('{WKB_HEX}'))"), [], |row| {
            row.get(0)
        })?,
    )
}

fn line(code: &str, filled: bool) -> anyhow::Result<String> {
    Ok(serde_json::json!({
        "boundary_id": format!("b-{code}"), "complex_id": filled.then_some("x"), "sido_code": null,
        "boundary_kind": "official", "geometry_wkb": null, "geometry_srid": 5186,
        "bbox_min_x": 0.0, "bbox_min_y": 0.0, "bbox_max_x": 2.0, "bbox_max_y": 2.0,
        "centroid_x": 1.0, "centroid_y": 1.0, "area_sqm_calculated": 4.0,
        "geometry_checksum_sha256": checksum()?, "source_record_id": "bronze/source=x/f.zip",
        "source_snapshot_id": "x-f", "valid_from_utc": "2026-12-01T00:00:00Z", "valid_to_utc": null,
        "ingested_at_utc": "2026-12-09T00:00:00Z", "official_complex_code": code,
        "geometry_wkb_hex": WKB_HEX, "geometry_wkb_encoding": "hex",
    })
    .to_string())
}

fn staged(lines: &[String]) -> anyhow::Result<(Connection, anyhow::Result<Staged>)> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("handoff.jsonl");
    let mut file = std::fs::File::create(&path)?;
    for each in lines {
        writeln!(file, "{each}")?;
    }
    drop(file);
    let connection = Connection::open_in_memory()?;
    contract_table(
        &connection,
        contract(COMPLEXES.as_str())?,
        "complexes",
        "SELECT * FROM (VALUES ('c1', 'K-1', '11'), ('c2', 'K-2', NULL)) \
           AS t(complex_id, official_complex_code, sido_code)",
    )?;
    let result = stage_edition(&connection, &path, "complexes");
    Ok((connection, result))
}

#[test]
fn a_boundary_takes_its_complex_s_id_and_sido_and_the_drops_are_counted() -> anyhow::Result<()> {
    let (connection, result) = staged(&[
        line("K-1", false)?,
        line("K-2", false)?,
        line("K-9", false)?,
    ])?;
    assert_eq!(
        result?,
        Staged {
            rows: 1,
            orphans: 1,
            without_sido: 1
        }
    );
    let (id, sido, kind): (String, String, String) = connection.query_row(
        &format!("SELECT complex_id, sido_code, boundary_kind FROM {EDITION_ROWS}"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(
        (id.as_str(), sido.as_str(), kind.as_str()),
        ("c1", "11", "official")
    );
    Ok(())
}

#[test]
fn a_handoff_that_derived_the_id_itself_is_refused() -> anyhow::Result<()> {
    let (_, result) = staged(&[line("K-1", true)?])?;
    assert!(result.is_err());
    Ok(())
}

#[test]
fn a_file_that_draws_one_complex_twice_is_refused() -> anyhow::Result<()> {
    let (_, result) = staged(&[line("K-1", false)?, line("K-1", false)?])?;
    assert!(result.is_err());
    Ok(())
}
