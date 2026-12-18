//! The fold lane's own rules on synthetic edits (made-up ids): which edits are new to the ledger, the
//! pin a served commit gives, and the outcome rows a judgment appends.

use std::collections::BTreeMap;

use foundation_publisher_silver::duckdb::Connection;
use lakehouse_infrastructure::IcebergSnapshotSummary;

use super::*;

fn edit(seq: u64, feature: &str, properties: &str) -> EditHandoffRow {
    EditHandoffRow {
        unit: "complex".to_owned(),
        change_seq: seq,
        feature_id: feature.to_owned(),
        op: "upsert".to_owned(),
        geometry_geojson: Some("{}".to_owned()),
        geometry_wkb_hex: Some("01".to_owned()),
        geometry_srid: 5186,
        geometry_checksum_sha256: Some("aa".to_owned()),
        properties_json: properties.to_owned(),
        editor: "staff".to_owned(),
        edited_at: "2099-01-01T00:00:00Z".to_owned(),
        base_release_id: None,
        base_served_snapshot_id: None,
    }
}

#[test]
fn an_edit_the_ledger_holds_is_not_new_and_one_held_otherwise_is_refused() -> anyhow::Result<()> {
    let rows = [edit(1, "c1", "{}"), edit(2, "c2", "{}")];
    let held = BTreeMap::from([(1, fingerprint(&rows[0]))]);
    let new = fresh(&held, &rows)?;
    assert_eq!(
        new.iter().map(|row| row.change_seq).collect::<Vec<_>>(),
        vec![2]
    );
    let changed = [edit(1, "c1", r#"{"official_complex_code":"K-9"}"#)];
    assert!(fresh(&held, &changed).is_err());
    Ok(())
}

fn snapshot(id: i64, pins: Option<&str>) -> IcebergSnapshotSummary {
    let mut summary = BTreeMap::new();
    if let Some(pins) = pins {
        summary.insert("foundation.version-seq".to_owned(), "3".to_owned());
        summary.insert(
            "foundation.source-iceberg-snapshots".to_owned(),
            pins.to_owned(),
        );
        summary.insert(
            "foundation.build-source-sha256".to_owned(),
            "code".to_owned(),
        );
        summary.insert("foundation.current-records".to_owned(), "2".to_owned());
        summary.insert(
            "foundation.content-fingerprint".to_owned(),
            "rows:2;digest_sum:5".to_owned(),
        );
    }
    IcebergSnapshotSummary {
        snapshot_id: id,
        timestamp_ms: None,
        summary,
    }
}

#[test]
fn a_served_snapshot_pins_what_its_build_read_and_an_unknown_one_pins_nothing() -> anyhow::Result<()>
{
    // Newest first: a compaction (30) over the build (20) over an older build (10).
    let history = [
        snapshot(30, None),
        snapshot(20, Some(r#"{"silver.industrial_complex_boundary":"7"}"#)),
        snapshot(10, Some(r#"{"silver.industrial_complex_boundary":"5"}"#)),
    ];
    let pins_of = |snapshot| -> anyhow::Result<Option<i64>> {
        Ok(built_from(&history, snapshot)?
            .and_then(|pins| pins.get("silver.industrial_complex_boundary").copied()))
    };
    assert_eq!(pins_of(30)?, Some(7));
    assert_eq!(pins_of(10)?, Some(5));
    // A Basin-era release's snapshot is in no Lakekeeper history.
    assert_eq!(pins_of(99)?, None);
    Ok(())
}

fn judged(outcomes: &[(i64, Option<&str>)]) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    let values = outcomes
        .iter()
        .map(|(seq, reason)| {
            let reason = reason.map_or_else(|| "NULL".to_owned(), |text| format!("'{text}'"));
            format!("({seq}, 'c{seq}', 'upsert', {reason})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE TABLE edit_outcomes (change_seq BIGINT, feature_id VARCHAR, op VARCHAR, reason VARCHAR); \
         INSERT INTO edit_outcomes VALUES {values};"
    ))?;
    Ok(connection)
}

#[test]
fn with_no_record_only_the_stale_edits_are_appended() -> anyhow::Result<()> {
    let connection = judged(&[(1, None), (2, Some("source_changed"))])?;
    let counts = stage_outcome_changes(&connection, "complex", None, (7, "batch-1", 0), false)?;
    assert_eq!(counts, (1, 1));
    let (seq, reason, silver): (i64, String, String) = connection.query_row(
        "SELECT change_seq, reason, silver_iceberg_snapshot_id FROM outcome_changes",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(
        (seq, reason.as_str(), silver.as_str()),
        (2, "source_changed", "7")
    );
    Ok(())
}

#[test]
fn a_code_change_records_every_edit_s_outcome_and_only_the_moved_ones_as_newly_stale(
) -> anyhow::Result<()> {
    let connection = judged(&[(1, None), (2, Some("source_changed"))])?;
    let counts = stage_outcome_changes(&connection, "complex", None, (7, "batch-1", 0), true)?;
    assert_eq!(counts, (2, 1));
    let rows: i64 =
        connection.query_row("SELECT count(*) FROM outcome_changes", [], |row| row.get(0))?;
    assert_eq!(rows, 2);
    Ok(())
}

#[test]
fn ledger_rows_carry_their_pins_and_the_batch() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let rows = [edit(4, "c4", "{}")];
    let new: Vec<&EditHandoffRow> = rows.iter().collect();
    let pins = BTreeMap::from([(4, (Some("7".to_owned()), None))]);
    stage_ledger_rows(&connection, &new, &pins, "batch-1", 0)?;
    let (silver, checksum, batch, wkb): (String, Option<String>, String, Vec<u8>) = connection.query_row(
        "SELECT base_source_snapshot_id, base_geometry_checksum_sha256, export_batch_id, geometry_wkb \
         FROM ledger_append",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    assert_eq!(
        (silver.as_str(), checksum, batch.as_str(), wkb),
        ("7", None, "batch-1", vec![1_u8])
    );
    Ok(())
}
