//! The parcel rows a pass stages carry their object's lineage, and the Spark job's gates refuse what
//! it refused (root ADR-0148, ADR-0631).

use chrono::{DateTime, Utc};
use collection_domain::VWorldCadastralDedupedFeature;
use lakehouse_application::{
    normalize_vworld_cadastral_silver_parcel_boundary_rows, VWorldCadastralSilverParcelBoundaryRow,
    VWorldCadastralSilverParcelBoundaryRowsInput,
};
use lakehouse_domain::SILVER_PARCEL_BOUNDARIES;
use serde_json::json;

use super::{loaded_regions, refusals, stage_object, OBJECT_ROWS};
use crate::duckdb_parquet_stage::{contract_table, DuckDbParquetStage};

const RECORD: &str = "bronze/source=vworldkr__parcel/synthetic-209901-99999.zip";
const SNAPSHOT: &str = "vworldkr__parcel-209901";
const FIRST: &str = "9999910100100010000";
const SECOND: &str = "9999910100100020000";

fn at(seconds: i64) -> anyhow::Result<DateTime<Utc>> {
    DateTime::from_timestamp(seconds, 0).ok_or_else(|| anyhow::anyhow!("an instant"))
}

/// The converter's rows of a small square each, under the synthetic object and edition.
fn rows(pnus: &[&str]) -> anyhow::Result<Vec<VWorldCadastralSilverParcelBoundaryRow>> {
    let records = pnus
        .iter()
        .map(|pnu| {
            let geometry = json!({
                "type": "Polygon",
                "coordinates": [[[0.0, 0.0], [0.001, 0.0], [0.001, 0.001], [0.0, 0.001], [0.0, 0.0]]]
            });
            let properties = json!({"pnu": pnu, "jibun": "1", "bonbun": "0001", "bubun": "0000"});
            VWorldCadastralDedupedFeature {
                pnu: (*pnu).to_owned(),
                feature: json!({"type": "Feature", "properties": properties, "geometry": geometry}),
                properties,
                geometry,
                occurrence_count: 1,
            }
        })
        .collect::<Vec<_>>();
    Ok(normalize_vworld_cadastral_silver_parcel_boundary_rows(
        &VWorldCadastralSilverParcelBoundaryRowsInput {
            records: &records,
            source_record_id: RECORD,
            source_snapshot_id: SNAPSHOT,
            valid_from_utc: at(4_070_908_800)?,
            ingested_at_utc: at(4_071_006_245)?,
        },
    )?)
}

fn staged(pnus: &[&str]) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let added = stage_object(
        &stage,
        &SILVER_PARCEL_BOUNDARIES,
        &rows(pnus)?,
        (RECORD, SNAPSHOT),
        (at(4_070_908_800)?, at(4_071_006_245)?),
    )?;
    assert_eq!(added, u64::try_from(pnus.len())?);
    Ok((directory, stage))
}

#[test]
fn an_objects_rows_carry_its_lineage_and_pass_the_gates() -> anyhow::Result<()> {
    let (_directory, stage) = staged(&[FIRST, SECOND])?;
    let refused = refusals(&stage, &SILVER_PARCEL_BOUNDARIES, OBJECT_ROWS)?;
    assert!(refused.none(), "{refused:?}");
    assert_eq!(refused.rows, 2);
    // Compared as instants: `epoch` of a TIMESTAMPTZ would load the ICU extension.
    let lineage: (String, String, bool) = stage.connection().query_row(
        &format!(
            "SELECT any_value(source_record_id), any_value(source_snapshot_id),              bool_and(valid_from_utc = to_timestamp(4070908800) AND valid_to_utc IS NULL)              FROM {OBJECT_ROWS}"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(lineage, (RECORD.to_owned(), SNAPSHOT.to_owned(), true));
    Ok(())
}

/// The Spark job refused a batch with two current rows of one PNU, or a checksum that is not the
/// geometry's; so does the pass.
#[test]
fn a_pnu_twice_and_a_checksum_not_of_the_geometry_are_refused() -> anyhow::Result<()> {
    let (_directory, stage) = staged(&[FIRST, FIRST, SECOND])?;
    let refused = refusals(&stage, &SILVER_PARCEL_BOUNDARIES, OBJECT_ROWS)?;
    assert_eq!(refused.duplicate_active_pnu, 1);
    assert!(!refused.none());

    stage.connection().execute_batch(&format!(
        "DELETE FROM {OBJECT_ROWS} WHERE rowid = (SELECT min(rowid) FROM {OBJECT_ROWS}); \
         UPDATE {OBJECT_ROWS} SET geometry_checksum_sha256 = repeat('0', 64) WHERE pnu = '{SECOND}'"
    ))?;
    let refused = refusals(&stage, &SILVER_PARCEL_BOUNDARIES, OBJECT_ROWS)?;
    assert_eq!(
        (refused.duplicate_active_pnu, refused.invalid_checksum),
        (0, 1)
    );
    Ok(())
}

/// What a load owes is read from the table: the 시도 an edition has rows of.
#[test]
fn the_regions_an_edition_holds_are_read_from_the_table() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    contract_table(
        stage.connection(),
        &SILVER_PARCEL_BOUNDARIES,
        "fixture",
        &format!(
            "SELECT * FROM (VALUES ('{SNAPSHOT}', '11'), ('{SNAPSHOT}', '26'), \
             ('vworldkr__parcel-209812', '41')) AS v(source_snapshot_id, sido_code)"
        ),
    )?;
    let held = loaded_regions(&stage, Some("fixture"), SNAPSHOT)?;
    assert_eq!(held.into_iter().collect::<Vec<_>>(), ["11", "26"]);
    assert!(loaded_regions(&stage, None, SNAPSHOT)?.is_empty());
    Ok(())
}
