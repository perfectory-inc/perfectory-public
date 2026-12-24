//! The closed list of `dataset.yaml`, and each folder's rules over its own made-up inputs.

use serde_json::Value;

use super::DatasetStage;

mod energy;
mod factories;
mod ownership;
mod parcel_land;
mod registers;

pub use parcel_land::{build_all, built, load, EDITION, P1};

const DEFINITION: &str =
    include_str!("../../../../../datasets/by-pnu/register-masters/dataset.yaml");

#[test]
fn a_definition_past_the_closed_list_is_refused() {
    let files = [("document.sql", "SELECT 1")];
    for (from, to) in [
        ("split: sido", "split: sigungu"),
        ("split: sido", "split: sido\nretries: 3"),
        ("key: [pnu]", "key: [mgmt_key]"),
        ("- mgmt_key", "- no_such_column"),
        ("silver.building_register_master", "silver.no_such_table"),
        ("registers:", "Registers; DROP:"),
        ("sql: document.sql", "sql: other.sql"),
    ] {
        assert!(DEFINITION.contains(from), "{from}");
        let changed = DEFINITION.replacen(from, to, 1);
        assert!(DatasetStage::of(&changed, &files).is_err(), "{to}");
    }
    assert!(DatasetStage::of(DEFINITION, &files).is_ok());
}

#[test]
fn sql_that_reads_what_the_definition_does_not_give_is_refused() {
    for (sql, taken) in [
        (
            "WITH newest AS (SELECT * FROM registers) SELECT * FROM newest, unnest([1]) one(n)",
            true,
        ),
        ("SELECT * FROM lakehouse.gold.place_id_registry", false),
        (
            "SELECT * FROM registers WHERE pnu IN (SELECT pnu FROM gold.place_id_registry)",
            false,
        ),
        ("SELECT * FROM served", false),
        ("SELECT * FROM 'other.parquet'", false),
        ("SELECT * FROM iceberg_scan('s3://other')", false),
        ("SELECT 1; SELECT 2 FROM served", false),
        ("DROP TABLE registers", false),
    ] {
        let read = DatasetStage::of(DEFINITION, &[("document.sql", sql)]);
        assert_eq!(read.is_ok(), taken, "{sql}: {read:?}");
    }
}

#[test]
fn a_lookup_is_refused_without_a_key_the_parcels_rows_hold_or_under_a_taken_name() {
    let definition = include_str!("../../../../../datasets/by-pnu/parcel-land/dataset.yaml");
    let files = [
        ("document.sql", "SELECT 1"),
        ("legal_dongs.sql", "SELECT 1"),
        ("zone_anchors.sql", "SELECT 1"),
    ];
    for (from, to) in [
        ("key: zone_code", "key: ucode"),
        ("sql: zone_anchors.sql", "sql: other.sql"),
        ("zone_anchors:\n", "source:\n"),
        (
            "table: gold.place_id_registry",
            "table: gold.place_id_registry\n    columns: [current_code]",
        ),
    ] {
        assert!(definition.contains(from), "{from}");
        assert!(
            DatasetStage::of(&definition.replacen(from, to, 1), &files).is_err(),
            "{to}"
        );
    }
    assert!(DatasetStage::of(definition, &files).is_ok());
}

/// Every field path of a JSON value under `at`, as `a.b` and `a[].b`.
pub fn json_paths(value: &Value, at: &str, paths: &mut std::collections::BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            for (name, inner) in fields {
                let path = format!("{at}.{name}");
                paths.insert(path.clone());
                json_paths(inner, &path, paths);
            }
        }
        Value::Array(items) => {
            for item in items {
                json_paths(item, &format!("{at}[]"), paths);
            }
        }
        _ => {}
    }
}

/// Every property path a JSON Schema declares under `at`, in the same grammar.
pub fn schema_paths(schema: &Value, at: &str, paths: &mut std::collections::BTreeSet<String>) {
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        for (name, inner) in properties {
            let path = format!("{at}.{name}");
            paths.insert(path.clone());
            schema_paths(inner, &path, paths);
        }
    }
    if let Some(items) = schema.get("items") {
        schema_paths(items, &format!("{at}[]"), paths);
    }
}
