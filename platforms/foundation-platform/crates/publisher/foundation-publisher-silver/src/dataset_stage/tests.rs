//! The closed list of `dataset.yaml`, on made-up definitions, and what the engine does with a section's rows.

use anyhow::{bail, Context};
use serde_json::{json, Value};

use super::{contract, DatasetStage};
use crate::{
    dataset_columns::held_by,
    dataset_folders::Dataset,
    duckdb_parquet_stage::{contract_table, open_engine},
    input_source::Source,
    kind_versions_stage::KindVersionsStage,
};

mod places;
mod sections;
mod texts;

/// A section of one input.
const DEFINITION: &str = "\
title: 소유구분
file: daily
reads:
  owners:
    table: silver.land_ownership
    source: 토지소유
    columns: [ownership_kind_name]
value: {type: array, items: {type: string}}
";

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
        ("reads:", "retries: 3\nreads:"),
        ("ownership_kind_name", "no_such_column"),
        ("silver.land_ownership", "silver.no_such_table"),
        ("owners:", "Owners; DROP:"),
        ("reads:", "sql: other.sql\nreads:"),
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
            "WITH newest AS (SELECT * FROM owners) SELECT * FROM newest, unnest([1]) one(n)",
            true,
        ),
        ("SELECT * FROM lakehouse.gold.place_id_registry", false),
        (
            "SELECT * FROM owners WHERE pnu IN (SELECT pnu FROM gold.place_id_registry)",
            false,
        ),
        ("SELECT * FROM served", false),
        ("SELECT * FROM 'other.parquet'", false),
        ("SELECT * FROM iceberg_scan('s3://other')", false),
        ("SELECT 1; SELECT 2 FROM served", false),
        ("DROP TABLE owners", false),
    ] {
        let read = DatasetStage::of(DEFINITION, &[("document.sql", sql)]);
        assert_eq!(read.is_ok(), taken, "{sql}: {read:?}");
    }
}

#[test]
fn a_step_reads_the_columns_it_names_and_the_door_to_another_lot_alone() {
    let definition = "\
title: 이웃한 땅
file: slow
steps:
  links:
    reads:
      sub_parcels:
        table: silver.building_register_sub_parcel
        source: 부속지번 대장
        columns: [pnu, sub_pnu]
    sql: links.sql
    columns: [sub_pnu]
value: {type: array, items: {type: string}}
";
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
    let held = |steps: &str| format!("{definition}documents_of: [{steps}]\n");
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
        ("[pnu, sub_pnu]", "[pnu, no_such_column]"),
        ("sql: links.sql", "sql: other.sql"),
        ("columns: [sub_pnu]", "columns: [sub_pnu + 1]"),
        (
            "steps:",
            "reads:\n  links:\n    table: silver.land_ownership\nsteps:",
        ),
        (
            "steps:",
            "reads:\n  owners:\n    table: silver.land_ownership\n    every_version: true\nsteps:",
        ),
    ] {
        assert!(definition.contains(from), "{from}");
        let changed = definition.replacen(from, to, 1);
        assert!(of(&changed, taken).is_err(), "{to}");
    }
}

#[test]
fn a_lookup_is_refused_without_a_key_the_parcels_rows_hold_or_under_a_taken_name() {
    let definition = "\
title: 용도지역
file: slow
reads:
  zonings:
    table: silver.land_use_plan
    source: 토지이용계획
    columns: [zone_code]
  zone_anchors:
    table: silver.land_use_zone_code
    columns: [ucode, parent_ucode]
    lookup: {key: zone_code, sql: zone_anchors.sql}
  parcels:
    table: gold.place_id_registry
value: {type: array, items: {type: string}}
";
    let files = [
        ("document.sql", "SELECT 1"),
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

/// It is given empty where it names one, and a run says how many rows of it were.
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
    let title = "silver.building_register_title";
    let read = |rule: &str, of: &str, more: &str| {
        let definition = format!(
            "{of}{rule}reads:\n  registers:\n    table: {title}\n    columns: [mgm_bldrgst_pk, dong_name_raw]\n{more}"
        );
        let document = ("document.sql", "SELECT * FROM registers");
        Dataset::of("a/b", &definition, &[document, NAME_RULE[0], NAME_RULE[1]])
    };
    let rule = "contracts:\n  person_name_words: config/person-name-words.contract.json\n\
                functions:\n  names_a_person: datasets/functions/names_a_person.sql\n";
    let section = "title: 동\nfile: slow\nvalue: {type: array}\n";
    let source = "    source: 건축물대장\n";
    let Dataset::Section(stage) = read(rule, section, source)? else {
        bail!("not a section");
    };
    let given = stage.reads[0].columns.iter().map(|(read, _)| read.as_str());
    let emptied = "CASE WHEN NOT names_a_person(m.dong_name_raw) THEN m.dong_name_raw END";
    assert_eq!(given.collect::<Vec<_>>(), ["m.mgm_bldrgst_pk", emptied]);
    let connection = open_engine(None, None)?;
    contract_table(
        &connection,
        contract(title)?,
        &Source::Local.of(title)?,
        "SELECT unnest(['1', '2', '3']) AS mgm_bldrgst_pk, unnest(['홍길순', '홍길순', '101동']) AS dong_name_raw",
    )?;
    stage.prepare(&connection, &Source::Local, "")?;
    assert_eq!(
        json!(stage.emptied(&connection, &Source::Local)?),
        json!({"silver.building_register_title.dong_name_raw": 2})
    );
    let table = "table: gold.search_name\nkey: [name_id]\nsplit: whole\n";
    let lookup = format!("{source}    lookup: {{key: mgm_bldrgst_pk, sql: document.sql}}\n");
    for (rule, of, more) in [
        ("", section, source),
        (rule, table, ""),
        (rule, section, &*lookup),
    ] {
        let refused = read(rule, of, more).err().map(|error| error.to_string());
        assert!(
            refused
                .as_ref()
                .is_some_and(|said| said.contains("may name a person")),
            "{rule}{of}{more}: {refused:?}"
        );
    }
    Ok(())
}

#[test]
fn a_range_is_of_a_column_its_table_has_and_has_an_end() {
    let of = |said: &str| {
        held_by(
            "columns/building-register-title",
            &format!("table: silver.building_register_title\ncolumns:\n  {said}\n"),
        )
    };
    let read = of("height_m: {range: [0, null]}");
    assert!(read.is_ok(), "{read:?}");
    for refused in [
        "height_m: {range: [null, null]}",
        "height_m: {range: [0]}",
        "height_m: {range: [0, null], why: high}",
        "no_such_column: {range: [0, null]}",
        "pnu: {range: [0, null]}",
        "height_m: {range: [0, null]}\nreads:\n  titles: {table: silver.building_register_title}",
    ] {
        assert!(of(refused).is_err(), "{refused}");
    }
}

/// What the folder of a table says of a column holds wherever it is read to be shown: who cannot keep it is refused.
#[test]
fn a_column_with_a_range_is_read_to_show_only_where_it_is_held_to_it() {
    let files = [
        ("document.sql", "SELECT * FROM titles"),
        ("shown.sql", "SELECT * FROM cards"),
        (
            "datasets/functions/number_of.sql",
            include_str!("../../../../../datasets/functions/number_of.sql"),
        ),
    ];
    let title = "table: silver.building_register_title, source: 건축물대장";
    let section =
        |reads: &str| format!("title: 건물\nfile: slow\nvalue: {{type: array}}\n{reads}\n");
    let input = |columns: &str| section(&format!("reads:\n  titles: {{{title}, {columns}}}"));
    let step = |given: &str| {
        section(&format!(
            "steps:\n  titles:\n    reads:\n      cards: {{{title}, columns: [pnu, height_m]}}\n    \
             sql: shown.sql\n    columns: [{given}]"
        ))
    };
    for (definition, refused) in [
        (input("columns: [height_m]"), None),
        (input("as_written: [floor_area_m2]"), None),
        (input("columns: [floor_area_m2]"), Some("set beside another table")),
        (
            input("columns: [height_m], as_written: [height_m]"),
            Some("either to show or as written"),
        ),
        (
            input("columns: [height_m], lookup: {key: height_m, sql: shown.sql}"),
            Some("no column with a range"),
        ),
        (step("height_m, odd"), None),
        (step("height_m"), Some("returns the odd")),
        (
            "table: gold.search_name\nkey: [name_id]\nsplit: whole\nreads:\n  \
             titles: {table: silver.building_register_title, columns: [height_m]}\n"
                .to_owned(),
            Some("no other folder"),
        ),
        // Of a number its source wrote as text, the range calls the function.
        (
            section(
                "reads:\n  titles: {table: silver.building_register_recap_title, source: 총괄표제부, \
                 columns: [floor_area_ratio]}\nfunctions:\n  number_of: datasets/functions/number_of.sql",
            ),
            None,
        ),
    ] {
        let said = Dataset::of("a/b", &definition, &files).err();
        let said = said.map(|error| format!("{error:#}"));
        assert_eq!(said.is_some(), refused.is_some(), "{definition}: {said:?}");
        let said = said.unwrap_or_default();
        assert!(said.contains(refused.unwrap_or_default()), "{definition}: {said}");
    }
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
    let sql = "SELECT * FROM owners, codes";
    let stage = of(&definition, sql, "{\"name\": \"o'clock\"}")?;
    let read: String = duckdb::Connection::open_in_memory()?.query_row(
        &stage.sql.replace(
            &super::section::wholly_ordered(sql)?,
            "SELECT document ->> 'name' FROM codes",
        ),
        [],
        |row| row.get(0),
    )?;
    assert_eq!(read, "o'clock");
    assert!(of(DEFINITION, sql, "{}").is_err(), "a contract no one gave");
    assert!(of(&definition, sql, "not json").is_err());
    for (from, to) in [
        ("config/codes.json", "config/other.json"),
        ("codes:", "owners:"),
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
    let sql = "SELECT * FROM owners WHERE enough(1)";
    let made = "CREATE TEMP MACRO enough(v) AS v >= CAST(@rule@ ->> 'least' AS INTEGER);";
    let stage = of(&given(enough), sql, made);
    assert!(stage.is_ok(), "{stage:?}");
    for (functions, sql, made) in [
        (enough, "SELECT * FROM owners", made),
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
            "SELECT * FROM owners WHERE rule(1)",
            "CREATE TEMP MACRO rule(v) AS v;",
        ),
        (
            "  trim: datasets/functions/enough.sql\n",
            "SELECT * FROM owners WHERE trim('')",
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
