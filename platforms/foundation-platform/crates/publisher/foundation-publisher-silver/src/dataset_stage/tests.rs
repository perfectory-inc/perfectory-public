//! The closed list of `dataset.yaml`, and each folder's rules over its own made-up inputs.

use anyhow::{bail, Context};
use foundation_publisher_core::schema_registry::lane_document_schema;
use serde_json::Value;

use super::{contract, DatasetStage};
use crate::dataset_folders::Dataset;

mod auctions;
mod building_permits;
mod building_profile;
mod demolitions;
mod energy;
mod factories;
mod ownership;
mod parcel_land;
mod registers;
mod sections;
mod sub_parcels;
mod unit_price;

const DEFINITION: &str =
    include_str!("../../../../../datasets/by-pnu/register-masters/dataset.yaml");

/// The files a folder names to be given a column empty where it names a person.
const NAME_RULE: [(&str, &str); 2] = [
    (
        "datasets/functions/names_a_person.sql",
        include_str!("../../../../../datasets/functions/names_a_person.sql"),
    ),
    (
        "config/person-name-words.contract.json",
        include_str!("../../../../../config/person-name-words.contract.json"),
    ),
];

#[test]
fn a_definition_past_the_closed_list_is_refused() {
    let files = [("document.sql", "SELECT 1")];
    for (from, to) in [
        ("split: sido", "split: sigungu"),
        ("split: sido", "split: sido\nretries: 3"),
        ("key: [place_id]", "key: [mgmt_key]"),
        ("key: [place_id]", "key: [pnu]"),
        ("key: [place_id]", "key: [place_id, mgmt_key]"),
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
fn a_step_reads_the_columns_it_names_and_the_door_to_another_lot_alone() {
    let definition = include_str!("../../../../../datasets/by-pnu/sub-parcels/dataset.yaml");
    let of = |definition: &str, step: &'static str| {
        DatasetStage::of(
            definition,
            &[("document.sql", "SELECT * FROM links"), ("links.sql", step)],
        )
    };
    let taken = "SELECT * FROM sub_parcels LEFT JOIN door ON door.pnu = sub_pnu";
    assert!(of(definition, taken).is_ok());
    for refused in [
        "SELECT * FROM sub_parcels LEFT JOIN place_ids USING (pnu)",
        "SELECT * FROM links",
        "SELECT * FROM served",
    ] {
        assert!(of(definition, refused).is_err(), "{refused}");
    }
    let held = |steps: &str| {
        definition.replacen(
            "sql: document.sql",
            &format!("sql: document.sql\ndocuments_of: [{steps}]"),
            1,
        )
    };
    assert!(of(&held("links"), taken).is_ok());
    assert!(
        of(&held("links, sub_parcels"), taken).is_err(),
        "the documents are held to steps, never to an input"
    );
    let document = "SELECT * FROM links LEFT JOIN door USING (pnu)";
    assert!(
        DatasetStage::of(
            definition,
            &[("document.sql", document), ("links.sql", taken)]
        )
        .is_err(),
        "the document's SQL reads no lot's other number"
    );
    for (from, to) in [
        ("  links:", "  door:"),
        ("      sub_parcels:", "      source:"),
        ("- sub_pnu", "- no_such_column"),
        ("sql: links.sql", "sql: other.sql"),
        ("columns: [direction", "columns: [direction + 1"),
        (
            "sql: document.sql",
            "sql: document.sql\nreads:\n  links:\n    table: silver.land_ownership",
        ),
        (
            "sql: document.sql",
            "sql: document.sql\nreads:\n  owners:\n    table: silver.land_ownership\n    every_version: true",
        ),
    ] {
        assert!(definition.contains(from), "{from}");
        let changed = definition.replacen(from, to, 1);
        assert!(of(&changed, taken).is_err(), "{to}");
    }
}

#[test]
fn a_lookup_is_refused_without_a_key_the_parcels_rows_hold_or_under_a_taken_name() {
    let definition = include_str!("../../../../../datasets/by-pnu/parcel-land/dataset.yaml");
    let files = [
        ("document.sql", "SELECT 1"),
        ("legal_dongs.sql", "SELECT 1"),
        ("road_addresses.sql", "SELECT 1"),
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

#[test]
fn a_column_that_may_name_a_person_is_read_only_where_it_is_emptied() -> anyhow::Result<()> {
    // A column no table has would empty nothing.
    let words: Value = serde_json::from_str(NAME_RULE[1].1)?;
    for (table, columns) in words["columns"].as_object().context("the tables")? {
        for column in columns.as_array().context("their columns")? {
            let mut held = contract(table)?.columns.iter();
            assert!(held.any(|own| column == own.name), "{table}: {column}");
        }
    }
    let read = |rule: &str, split: &str, lookup: &str| {
        let definition = format!(
            "table: gold.parcel_register_master\nkey: [place_id]\nsplit: {split}\n{rule}reads:\n  registers:\n    \
             table: silver.building_register_title\n    columns: [mgm_bldrgst_pk, dong_name_raw]\n{lookup}\
             sql: document.sql"
        );
        let document = ("document.sql", "SELECT * FROM registers");
        Dataset::of(&definition, &[document, NAME_RULE[0], NAME_RULE[1]])
    };
    let rule = "contracts:\n  person_name_words: config/person-name-words.contract.json\n\
                functions:\n  names_a_person: datasets/functions/names_a_person.sql\n";
    let Dataset::Sido(stage) = read(rule, "sido", "")? else {
        bail!("not split by 시도");
    };
    let given = stage.reads[0].columns.iter().map(|(read, _)| read.as_str());
    let emptied = "CASE WHEN NOT names_a_person(m.dong_name_raw) THEN m.dong_name_raw END";
    assert_eq!(given.collect::<Vec<_>>(), ["m.mgm_bldrgst_pk", emptied]);
    let lookup = "    lookup: {key: mgm_bldrgst_pk, sql: document.sql}\n";
    for (rule, split, lookup) in [
        ("", "sido", ""),
        (rule, "whole", ""),
        (rule, "sido", lookup),
    ] {
        let refused = read(rule, split, lookup)
            .err()
            .map(|error| error.to_string());
        assert!(
            refused
                .as_ref()
                .is_some_and(|said| said.contains("may name a person")),
            "{rule}{split}{lookup}: {refused:?}"
        );
    }
    Ok(())
}

#[test]
fn a_contract_file_is_read_under_its_name_and_refused_when_it_is_no_json_or_missing(
) -> anyhow::Result<()> {
    let definition = DEFINITION.replacen(
        "reads:",
        "contracts:\n  codes: config/codes.json\nreads:",
        1,
    );
    let of = |definition: &str, sql: &'static str, held: &'static str| {
        DatasetStage::of(
            definition,
            &[("document.sql", sql), ("config/codes.json", held)],
        )
    };
    let sql = "SELECT * FROM registers, codes";
    let stage = of(&definition, sql, "{\"name\": \"o'clock\"}")?;
    let read: String = duckdb::Connection::open_in_memory()?.query_row(
        &stage
            .sql
            .replace(sql, "SELECT document ->> 'name' FROM codes"),
        [],
        |row| row.get(0),
    )?;
    assert_eq!(read, "o'clock");
    assert!(of(DEFINITION, sql, "{}").is_err(), "a contract no one gave");
    assert!(of(&definition, sql, "not json").is_err());
    for (from, to) in [
        ("config/codes.json", "config/other.json"),
        ("codes:", "registers:"),
        ("codes:", "door:"),
    ] {
        assert!(
            of(&definition.replacen(from, to, 1), sql, "{}").is_err(),
            "{to}"
        );
    }
    Ok(())
}

#[test]
fn a_function_file_makes_the_one_function_it_is_named_and_the_sql_calls_it() {
    let given = |functions: &str| {
        DEFINITION.replacen(
            "reads:",
            &format!("contracts:\n  rule: config/rule.json\nfunctions:\n{functions}reads:"),
            1,
        )
    };
    let of = |definition: &str, sql: &'static str, made: &'static str| {
        DatasetStage::of(
            definition,
            &[
                ("document.sql", sql),
                ("config/rule.json", "{\"least\": 3}"),
                ("datasets/functions/enough.sql", made),
            ],
        )
    };
    let enough = "  enough: datasets/functions/enough.sql\n";
    let sql = "SELECT * FROM registers WHERE enough(1)";
    let made = "CREATE TEMP MACRO enough(v) AS v >= CAST(@rule@ ->> 'least' AS INTEGER);";
    let stage = of(&given(enough), sql, made);
    assert!(stage.is_ok(), "{stage:?}");
    for (functions, sql, made) in [
        (enough, "SELECT * FROM registers", made),
        (enough, sql, "SELECT 1;"),
        (enough, sql, "CREATE TEMP MACRO other(v) AS v;"),
        (
            enough,
            sql,
            "CREATE TEMP MACRO enough(v) AS v; CREATE TEMP MACRO other(v) AS v;",
        ),
        (
            enough,
            sql,
            "CREATE TEMP MACRO enough(v) AS v >= @no_such@;",
        ),
        ("  enough: datasets/functions/other.sql\n", sql, made),
        (
            "  rule: datasets/functions/enough.sql\n",
            "SELECT * FROM registers WHERE rule(1)",
            "CREATE TEMP MACRO rule(v) AS v;",
        ),
        (
            "  trim: datasets/functions/enough.sql\n",
            "SELECT * FROM registers WHERE trim('')",
            "CREATE OR REPLACE TEMP MACRO trim(v) AS v;",
        ),
    ] {
        assert!(
            of(&given(functions), sql, made).is_err(),
            "{functions}{sql}: {made}"
        );
    }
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

/// Every field path `section` has in the registered schema of `lane`'s documents, at its subject's current revision.
pub fn registered_paths(
    lane: &str,
    section: &str,
) -> anyhow::Result<std::collections::BTreeSet<String>> {
    let schema = lane_document_schema(lane)
        .with_context(|| format!("the registry lists no document of the {lane} lane"))?;
    let schema: Value = serde_json::from_str(schema)?;
    let mut paths = std::collections::BTreeSet::new();
    schema_paths(&schema["properties"][section], section, &mut paths);
    Ok(paths)
}

/// Every property path a JSON Schema declares under `at`, in the same grammar.
fn schema_paths(schema: &Value, at: &str, paths: &mut std::collections::BTreeSet<String>) {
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
