//! The handoff a polygon unit's tile bake reads (`served_handoff`: create-only JSONL parts and a summary),
//! written from the current rows of a committed snapshot of the unit's served versions table:
//! `gold.administrative_boundary` for `admin`, `gold.industrial_complex_boundary` for `complex`. Read through
//! the lane's catalog client. Its summary binds no Silver snapshot (root Only the parcels bake does).

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context};
use foundation_publisher_silver::{
    administrative_boundary_served_stage,
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    industrial_complex_boundary_served_stage,
};
use serde_json::{json, Map, Value};

use crate::{
    gold_versions_support::contract,
    kind_versions_build::kind_builds,
    served_handoff::{Parts, SUMMARY_SCHEMA},
};

/// A polygon unit baked whole, as one prefix.
pub(crate) struct PolygonUnit {
    pub unit: &'static str,
    pub table: &'static str,
    pub id_column: &'static str,
    pub properties: &'static [&'static str],
    pub srid: i32,
    /// The column that says a row is a part of another one (0 or null: whole). A part lies inside its whole, so
    /// tiling both would draw one area twice: the map alone leaves it out, the table keeps it.
    pub part_level: Option<&'static str>,
}

/// The polygon unit named `unit`; `None` for a unit baked by prefix (parcels).
pub(crate) fn polygon_unit(unit: &str) -> Option<PolygonUnit> {
    match unit {
        administrative_boundary_served_stage::UNIT => Some(PolygonUnit {
            unit: administrative_boundary_served_stage::UNIT,
            table: lakehouse_domain::GOLD_ADMINISTRATIVE_BOUNDARY
                .table_name
                .as_str(),
            id_column: "administrative_unit_id",
            properties: &administrative_boundary_served_stage::TILE_PROPERTIES,
            srid: administrative_boundary_served_stage::GEOMETRY_SRID,
            part_level: None,
        }),
        industrial_complex_boundary_served_stage::UNIT => Some(PolygonUnit {
            unit: industrial_complex_boundary_served_stage::UNIT,
            table: lakehouse_domain::GOLD_INDUSTRIAL_COMPLEX_BOUNDARY
                .table_name
                .as_str(),
            id_column: "complex_id",
            properties: &industrial_complex_boundary_served_stage::TILE_PROPERTIES,
            srid: industrial_complex_boundary_served_stage::GEOMETRY_SRID,
            part_level: Some(industrial_complex_boundary_served_stage::LEVEL_COLUMN),
        }),
        _ => None,
    }
}

/// One handoff line (`served_gold_common.bake_handoff_line`): the id, the tile properties as text, the
/// geometry, its CRS and its origin.
pub(crate) fn handoff_line(
    feature_id: &str,
    properties: Map<String, Value>,
    geometry_wkb: &[u8],
    srid: i32,
    origin: &str,
) -> String {
    let hex: String = geometry_wkb
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    json!({
        "feature_id": feature_id,
        "geometry_srid": srid,
        "geometry_wkb_hex": hex,
        "origin": origin,
        "properties": properties,
    })
    .to_string()
}

/// The rows of `source` (`unit`'s versions table) the map draws: the id, the tile properties, then what the
/// handoff and its summary read. The level is judged on the current rows, never before them: an older row of
/// a complex that became a part would come back.
fn tiled_rows(unit: &PolygonUnit, source: &str) -> anyhow::Result<String> {
    let table = unit.table;
    let mut columns = vec![unit.id_column];
    columns.extend(unit.properties.iter().copied());
    columns.extend([
        "geometry_wkb",
        "origin",
        "source_snapshot_id",
        "silver_iceberg_snapshot_id",
        "edits_through_change_seq",
    ]);
    columns.extend(unit.part_level);
    let current = contract(table)?
        .current_row_latest()
        .with_context(|| format!("{table} keeps no versions per key"))?
        .current_rows_sql(source, &columns, "TRUE");
    Ok(match unit.part_level {
        Some(level) => format!("SELECT * FROM ({current}) WHERE coalesce({level}, 0) = 0"),
        None => current,
    })
}

/// Writes the handoff of `unit`'s current rows at `snapshot` as one part in the new directory `output`
/// and its summary to `summary_path`; returns the summary.
///
/// # Errors
/// The table cannot be read, the output exists, the rows carry more than one Silver edition, or the
/// served set is empty.
pub(crate) fn export(
    unit: &PolygonUnit,
    snapshot: i64,
    output: &Path,
    summary_path: &Path,
) -> anyhow::Result<Value> {
    let table = unit.table;
    let build = kind_builds()
        .find(|build| build.table == table)
        .with_context(|| format!("no lane builds {table}"))?;
    let work: PathBuf = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    std::fs::create_dir_all(&work)?;
    let stage = DuckDbParquetStage::open_reading_lakehouse(&work, &LakehouseRead::from_env()?)?;
    let connection = stage.connection();
    let rows = tiled_rows(
        unit,
        &table_at(table, lakehouse_infrastructure::SnapshotPin::head(snapshot))?,
    )?;
    let (count, editions, through, silver): (i64, i64, Option<i64>, Option<String>) = connection
        .query_row(
            &format!(
                "SELECT count(*), count(DISTINCT source_snapshot_id) FILTER (WHERE origin = 'source'), \
                        max(edits_through_change_seq), max(silver_iceberg_snapshot_id) FROM ({rows})"
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
    ensure!(
        count > 0,
        "the served set is empty; a bake of nothing would erase the layer"
    );
    ensure!(
        editions <= 1,
        "{table}'s current rows carry {editions} Silver editions, not one"
    );
    std::fs::create_dir(output).with_context(|| {
        format!(
            "served-boundary bake handoff already exists and is evidence: {}",
            output.display()
        )
    })?;
    let mut parts = Parts::new(output, u64::MAX);
    let mut statement = connection.prepare(&format!(
        "SELECT * FROM ({rows}) ORDER BY {}",
        unit.id_column
    ))?;
    let mut answers = statement.query([])?;
    let mut written = 0_u64;
    while let Some(row) = answers.next()? {
        let feature_id: String = row.get(0)?;
        let mut properties = Map::new();
        for (index, name) in unit.properties.iter().enumerate() {
            let value: Option<String> = row.get(index + 1)?;
            properties.insert((*name).to_owned(), Value::from(value.unwrap_or_default()));
        }
        let at = unit.properties.len() + 1;
        let wkb: Vec<u8> = row.get(at)?;
        let origin: String = row.get(at + 1)?;
        parts.push(&handoff_line(
            &feature_id,
            properties,
            &wkb,
            unit.srid,
            &origin,
        ))?;
        written += 1;
    }
    let parts = parts.finish()?;
    ensure!(
        i64::try_from(written)? == count,
        "the handoff holds {written} rows, the served rows {count}"
    );
    let summary = json!({
        "schema_version": SUMMARY_SCHEMA,
        "job": build.job,
        "engine": "duckdb",
        "generated_at_utc": chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "status": "ready",
        "unit": unit.unit,
        "feature_id_property": unit.id_column,
        "geometry_srid": unit.srid,
        "canonical_iceberg_snapshot_id": snapshot.to_string(),
        "edits_through_change_seq": through.unwrap_or(0),
        "served_row_count": written,
        "output_path": output.display().to_string(),
        "silver_iceberg_snapshot_id": silver,
        "handoff_parts": parts,
        "table": table,
    });
    let mut text = serde_json::to_string_pretty(&summary)?;
    text.push('\n');
    std::fs::write(summary_path, text)
        .with_context(|| format!("cannot write {}", summary_path.display()))?;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_carries_the_tile_properties_as_text_and_the_geometry_as_hex() -> anyhow::Result<()> {
        let mut properties = Map::new();
        properties.insert("official_complex_code".to_owned(), Value::from("K-1"));
        let line: Value =
            serde_json::from_str(&handoff_line("c1", properties, &[1, 171], 5186, "edit"))?;
        assert_eq!(
            line,
            json!({"feature_id": "c1", "geometry_srid": 5186, "geometry_wkb_hex": "01ab",
                   "origin": "edit", "properties": {"official_complex_code": "K-1"}})
        );
        Ok(())
    }

    #[test]
    fn the_map_leaves_out_the_parts_of_a_complex_the_table_keeps() -> anyhow::Result<()> {
        let connection = foundation_publisher_silver::duckdb::Connection::open_in_memory()?;
        // c1 whole, c2 a part, c3 of no known level, c4 a whole one that became a part.
        connection.execute_batch(
            "CREATE TABLE boundaries AS SELECT *, 'K' AS official_complex_code, ''::BLOB AS geometry_wkb, \
               'source' AS origin, 'f' AS source_snapshot_id, '1' AS silver_iceberg_snapshot_id, \
               0 AS edits_through_change_seq, CAST(NULL AS VARCHAR) AS row_state \
             FROM (VALUES ('c1', 0, 1), ('c2', 1, 1), ('c3', NULL, 1), ('c4', 0, 1), ('c4', 2, 2)) \
               v(complex_id, hierarchy_level, version_seq)",
        )?;
        let unit = polygon_unit("complex").context("the complex unit")?;
        let ids: String = connection.query_row(
            &format!(
                "SELECT string_agg(complex_id, ' ' ORDER BY complex_id) FROM ({})",
                tiled_rows(&unit, "boundaries")?
            ),
            [],
            |row| row.get(0),
        )?;
        assert_eq!(ids, "c1 c3");
        Ok(())
    }

    #[test]
    fn the_polygon_units_are_admin_and_complex() {
        assert!(polygon_unit("admin").is_some());
        assert!(polygon_unit("complex").is_some());
        assert!(polygon_unit("parcels").is_none());
    }
}
