//! The regulation-zone tiles' handoff on AWS (unit `zoning`, root ADR-0373; root ADR-0618 addendum 7):
//! one prefix per layer, each the handoff (`served_handoff`: create-only JSONL parts and a summary)
//! of that layer's current rows in a committed snapshot of `silver.land_use_zone_area`, read
//! through the lane's catalog client. The unit has no served Gold table and no staff edits: the Silver
//! current rows are what the tiles show (root ADR-0373), so a layer's input version is its current rows'
//! count and digest sum at the head, and a layer whose rows did not move keeps its cached archive (root
//! ADR-0618 §3) while a changed one is baked again (root ADR-0316).
//!
//! The feature id is `<layer_code>:<zone_feature_id>:<sigungu_code>`, the host's
//! (`land_use_zone_area_tile_handoff.py`): unique, since the provider ships one area split at a 시군구
//! boundary as two polygons sharing the area number, and its first four characters are the layer, the
//! bake's partition prefix (`tile-bake-containers.contract.json` `partition_by_feature_id_prefix`).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context as _};
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_at, DuckDbParquetStage, LakehouseRead,
};
use serde_json::{json, Map, Value};

use crate::{
    gold_versions_commit::fingerprint_text,
    gold_versions_support::contract,
    polygon_handoff_export::handoff_line,
    served_handoff::{Parts, SUMMARY_SCHEMA},
};

/// The tile unit.
pub(crate) const UNIT: &str = "zoning";
/// The table the tiles show (root ADR-0373: no Gold copy).
pub(crate) const TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_USE_ZONE_AREA.table_name;
const JOB: &str = "zoning_tile_bake";
/// The bake's feature id property for the unit (`units_born_from_a_lakehouse_bake.zoning`).
const FEATURE_ID_PROPERTY: &str = "zone_id";
/// The provider's own words, as the host's handoff gave them.
const TILE_PROPERTIES: [&str; 4] = ["layer_code", "layer_name", "zone_code", "zone_name"];
/// Every layer is reprojected to EPSG:4326 on its way into Silver (root ADR-0362 §4).
const GEOMETRY_SRID: i32 = 4326;
/// What a row's digest covers besides its layer: its key, its tile properties and its geometry.
const DIGESTED: [&str; 6] = [
    "zone_feature_id",
    "sigungu_code",
    "layer_name",
    "zone_code",
    "zone_name",
    "geometry_checksum_sha256",
];
/// How many tied keys a refusal names.
const NAMED_TIES: usize = 5;

/// `text` as a layer code, the partition prefix: four ASCII letters or digits, so it is safe in SQL.
pub(crate) fn layer_code(text: &str) -> anyhow::Result<&str> {
    ensure!(
        text.len() == 4 && text.bytes().all(|byte| byte.is_ascii_alphanumeric()),
        "{text:?} is not a layer code (four letters or digits)"
    );
    Ok(text)
}

/// A zone's feature id.
pub(crate) fn feature_id(layer: &str, zone: &str, sigungu: &str) -> String {
    format!("{layer}:{zone}:{sigungu}")
}

/// A row's digest as a number: the first 64 bits of the SHA-256 of its digested columns as JSON.
fn digest_sql() -> String {
    let fields = DIGESTED
        .iter()
        .map(|column| format!("'{column}': {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("('0x' || left(sha256(to_json({{{fields}}})::VARCHAR), 16))::UBIGINT")
}

fn current_rows(snapshot: i64, columns: &[&str], filter: &str) -> anyhow::Result<String> {
    Ok(contract(TABLE.as_str())?
        .current_row_latest()
        .with_context(|| format!("{TABLE} keeps no versions per key"))?
        .current_rows_sql(
            &table_at(
                TABLE.as_str(),
                lakehouse_infrastructure::SnapshotPin::head(snapshot),
            )?,
            columns,
            filter,
        ))
}

fn stage(work: &Path) -> anyhow::Result<DuckDbParquetStage> {
    std::fs::create_dir_all(work)?;
    DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)
}

/// Each layer's input version at `snapshot`: its current rows' count and digest sum
/// (`rows:<count>;digest_sum:<sum>`), which moves only when one of its zones does. Reads the small
/// columns only, never a geometry.
///
/// # Errors
/// The table cannot be read, or holds a layer code that is not one.
pub(crate) fn layer_versions(
    snapshot: i64,
    work: &Path,
) -> anyhow::Result<BTreeMap<String, String>> {
    let stage = stage(work)?;
    let mut columns = vec!["layer_code"];
    columns.extend(DIGESTED);
    let rows = current_rows(snapshot, &columns, "TRUE")?;
    let mut statement = stage.connection().prepare(&format!(
        "SELECT layer_code, count(*), sum({})::VARCHAR FROM ({rows}) GROUP BY layer_code ORDER BY layer_code",
        digest_sql()
    ))?;
    let mut answers = statement.query([])?;
    let mut versions = BTreeMap::new();
    while let Some(row) = answers.next()? {
        let layer: String = row.get(0)?;
        let count: i64 = row.get(1)?;
        let sum: String = row.get(2)?;
        versions.insert(
            layer_code(&layer)?.to_owned(),
            fingerprint_text((u64::try_from(count)?, sum.parse()?)),
        );
    }
    Ok(versions)
}

/// Writes the handoff of layer `layer`'s current zones at `snapshot` as one part in the new directory
/// `output` and its summary to `summary_path`; returns the summary.
///
/// # Errors
/// The layer code is not one, the table cannot be read, the output exists, the layer has no current
/// zone, two current rows share a key (the host's refusal, 2026-11-03: a tie is not one zone), or a
/// geometry is not in EPSG:4326.
pub(crate) fn export(
    layer: &str,
    snapshot: i64,
    output: &Path,
    summary_path: &Path,
) -> anyhow::Result<Value> {
    let layer = layer_code(layer)?;
    let work: PathBuf = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let stage = stage(&work)?;
    let connection = stage.connection();
    let rows = current_rows(
        snapshot,
        &[
            "layer_code",
            "zone_feature_id",
            "sigungu_code",
            "layer_name",
            "zone_code",
            "zone_name",
            "geometry_wkb",
            "geometry_srid",
        ],
        &format!("layer_code = '{layer}'"),
    )?;
    let (count, foreign): (i64, i64) = connection.query_row(
        &format!(
            "SELECT count(*), count(*) FILTER (WHERE geometry_srid IS DISTINCT FROM {GEOMETRY_SRID}) FROM ({rows})"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        count > 0,
        "layer {layer} holds no current zone at {snapshot}; a bake of nothing would erase the layer"
    );
    ensure!(
        foreign == 0,
        "{foreign} current zones of layer {layer} are not in EPSG:{GEOMETRY_SRID}"
    );
    let mut tied = connection.prepare(&format!(
        "SELECT zone_feature_id, sigungu_code, count(*) FROM ({rows}) GROUP BY zone_feature_id, sigungu_code \
         HAVING count(*) > 1 ORDER BY zone_feature_id, sigungu_code"
    ))?;
    let ties = tied
        .query_map([], |row| {
            Ok(feature_id(
                layer,
                &row.get::<_, String>(0)?,
                &row.get::<_, String>(1)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if !ties.is_empty() {
        bail!(
            "{} keys of layer {layer} have more than one current row, not one zone each (first: {})",
            ties.len(),
            ties.iter().take(NAMED_TIES).cloned().collect::<Vec<_>>().join(", ")
        );
    }
    std::fs::create_dir(output).with_context(|| {
        format!(
            "the zoning bake handoff already exists and is evidence: {}",
            output.display()
        )
    })?;
    let mut parts = Parts::new(output, u64::MAX);
    let mut statement = connection.prepare(&format!(
        "SELECT zone_feature_id, sigungu_code, layer_name, zone_code, zone_name, geometry_wkb FROM ({rows}) \
         ORDER BY zone_feature_id, sigungu_code"
    ))?;
    let mut answers = statement.query([])?;
    let mut written = 0_u64;
    while let Some(row) = answers.next()? {
        let (zone, sigungu): (String, String) = (row.get(0)?, row.get(1)?);
        let mut properties = Map::new();
        properties.insert(TILE_PROPERTIES[0].to_owned(), Value::from(layer));
        for (index, name) in TILE_PROPERTIES.iter().enumerate().skip(1) {
            let value: Option<String> = row.get(index + 1)?;
            properties.insert((*name).to_owned(), Value::from(value.unwrap_or_default()));
        }
        let wkb: Vec<u8> = row.get(5)?;
        parts.push(&handoff_line(
            &feature_id(layer, &zone, &sigungu),
            properties,
            &wkb,
            GEOMETRY_SRID,
            "source",
        ))?;
        written += 1;
    }
    let parts = parts.finish()?;
    ensure!(
        i64::try_from(written)? == count,
        "the handoff holds {written} zones, the layer's current rows {count}"
    );
    let summary = json!({
        "schema_version": SUMMARY_SCHEMA,
        "job": JOB,
        "engine": "duckdb",
        "generated_at_utc": chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "status": "ready",
        "unit": UNIT,
        "feature_id_property": FEATURE_ID_PROPERTY,
        "geometry_srid": GEOMETRY_SRID,
        "canonical_iceberg_snapshot_id": snapshot.to_string(),
        "edits_through_change_seq": 0,
        "served_row_count": written,
        "output_path": output.display().to_string(),
        "silver_iceberg_snapshot_id": snapshot.to_string(),
        "handoff_scope": "full",
        "handoff_parts": parts,
        "table": TABLE,
        "layer": layer,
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
    fn a_layer_code_is_four_letters_or_digits_and_nothing_else() {
        assert_eq!(layer_code("D032").ok(), Some("D032"));
        assert!(layer_code("D03").is_err());
        assert!(layer_code("D0321").is_err());
        assert!(layer_code("D0';").is_err());
    }

    #[test]
    fn a_zone_is_its_layer_its_area_and_its_sigungu_and_the_layer_is_its_prefix() {
        let id = feature_id("D036", "A-1", "99999");
        assert_eq!(id, "D036:A-1:99999");
        assert_eq!(&id[..4], "D036");
    }

    #[test]
    fn a_digest_covers_the_key_the_properties_and_the_geometry_but_no_edition() {
        let sql = digest_sql();
        for column in DIGESTED {
            assert!(sql.contains(&format!("'{column}': {column}")), "{column}");
        }
        assert!(!sql.contains("source_snapshot_id"));
        assert!(!sql.contains("ingested_at_utc"));
    }
}
