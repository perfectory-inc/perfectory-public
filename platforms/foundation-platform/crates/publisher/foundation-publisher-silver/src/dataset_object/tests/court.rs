//! The court auction folders against the rows the Spark job built from the same synthetic objects.

use std::path::PathBuf;

use anyhow::Context;
use chrono::DateTime;
use serde_json::{json, Value};

use super::{landed, load_reference, read};
use crate::{
    dataset_folders::object,
    dataset_object::{LandedObject, ObjectDataset, CHANGES, ROWS},
    dataset_stage::contract,
    duckdb_parquet_stage::DuckDbParquetStage,
    silver_changes::is_load_column,
    silver_load_pass::PassRows,
};

/// The object and the run the expected rows are stamped with.
const OBJECT_KEY: &str =
    "bronze/source=courtauctiongokr__synthetic/year=2099/month=01/day=02/ca-20990102t030405z.gz";
const RUN: &str = "20990102T030405Z";

/// Each folder with the synthetic object it reads.
const FOLDERS: [(&str, &str); 22] = [
    ("code", "common_codes"),
    ("dividend-notice", "dividend_notices"),
    ("dividend-property", "dividend_notices"),
    ("sale-notice", "sale_notices"),
    ("sale-notice-item", "sale_notices"),
    ("case", "case_detail"),
    ("related-case", "case_detail"),
    ("case-property", "case_detail"),
    ("case-schedule", "case_detail"),
    ("case-party", "case_detail"),
    ("survey", "case_survey"),
    ("survey-property", "case_survey"),
    ("survey-tenant", "case_survey_report"),
    ("appraisal", "case_appraisal"),
    ("case-filing", "case_filings"),
    ("case-delivery", "case_filings"),
    ("item-photo", "item_detail"),
    ("item-spec", "item_detail"),
    ("item-schedule", "item_detail"),
    ("item-property", "item_detail"),
    ("item-annex", "item_detail"),
    ("appraisal-point", "item_detail"),
];

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/dataset_object/fixtures")
        .join(name)
}

fn fixture(name: &str) -> anyhow::Result<String> {
    std::fs::read_to_string(path(name)).with_context(|| name.to_owned())
}

fn staged(
    stage: &DuckDbParquetStage,
    folder: &ObjectDataset,
    name: &str,
) -> anyhow::Result<super::ObjectRows> {
    let path = landed(stage.directory(), &fixture(name)?)?;
    folder.read(
        stage,
        &LandedObject {
            path: &path,
            object_key: OBJECT_KEY,
            source_snapshot_id: RUN,
            ingested_at: DateTime::UNIX_EPOCH,
        },
    )
}

/// `columns` of [`ROWS`] as the expected rows are written: joined by `|`, sorted.
fn texts<'a>(
    stage: &DuckDbParquetStage,
    columns: impl Iterator<Item = &'a str>,
) -> anyhow::Result<Vec<String>> {
    let columns = columns
        .map(|name| format!("coalesce(replace(CAST({name} AS VARCHAR), chr(10), '\\n'), 'NULL')"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut found = stage
        .connection()
        .prepare(&format!("SELECT concat_ws('|', {columns}) FROM {ROWS}"))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    found.sort();
    Ok(found)
}

#[test]
fn the_rows_are_those_the_spark_job_built() -> anyhow::Result<()> {
    for (name, source) in FOLDERS {
        let directory = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(directory.path())?;
        let folder = object(&format!("silver/court-auction-{name}"))?;
        staged(&stage, folder, &format!("court_{source}.jsonl"))
            .with_context(|| name.to_owned())?;
        let columns = folder.contract().columns.iter().map(|column| column.name);
        let found = texts(&stage, columns.filter(|name| *name != "ingested_at_utc"))?;
        let table = folder.contract().table_name.as_str();
        let expected = fixture(&format!("{}.txt", table.trim_start_matches("silver.")))?;
        assert_eq!(found, expected.lines().collect::<Vec<_>>(), "{name}");
    }
    Ok(())
}

/// The two lists give their items in one shape: the parcel by the code only where the table keeps it, then by the lot,
/// then by the road.
#[test]
fn a_listed_item_is_the_spark_jobs_and_stands_on_its_parcel() -> anyhow::Result<()> {
    let expected = fixture("court_item_search_rows.txt")?;
    let (header, expected) = expected.split_once('\n').context("a header")?;
    let header: Vec<_> = header.trim_start_matches("# ").split('|').collect();
    for (name, first) in [
        ("item", "legal_dong_code"),
        ("sale-result", "jibun_address"),
    ] {
        let directory = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(directory.path())?;
        load_reference(&stage)?;
        stage.connection().execute_batch(
            "CREATE TEMP TABLE place_parcels AS SELECT '9999910100100070000' AS pnu;",
        )?;
        let folder = object(&format!("silver/court-auction-{name}"))?;
        staged(&stage, folder, "court_item_search.jsonl").with_context(|| name.to_owned())?;
        let kept: Vec<_> = (0..header.len())
            .filter(|at| {
                let columns = folder.contract().columns;
                columns.iter().any(|column| column.name == header[*at])
            })
            .collect();
        let expected: Vec<_> = expected
            .lines()
            .map(|line| {
                let cells: Vec<_> = line.split('|').collect();
                kept.iter()
                    .map(|at| cells[*at])
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .collect();
        assert_eq!(texts(&stage, kept.iter().map(|at| header[*at]))?, expected);
        let parcel = [
            "case_no",
            "coalesce(pnu, pnu_unresolved_reason)",
            "pnu_basis",
            "pnu_candidate_count",
            "legal_dong_code",
        ];
        assert_eq!(
            texts(&stage, parcel.into_iter())?,
            [
                format!("20990130000001|9999910100100070000|{first}|1|9999910100"),
                "20990130000002|parcel_absent|NULL|NULL|9999910100".to_owned(),
                "20990130000003|9999910100100070000|jibun_address|1|9999910100".to_owned(),
                "20990130000004|road_not_found|NULL|0|NULL".to_owned(),
                "20990130000007|9999910100100070000|road_address|1|NULL".to_owned(),
            ],
            "{name}"
        );
    }
    Ok(())
}

/// The list says the price of the last sale held and that of the coming one: an item in progress is sold at the second, a
/// result is of the first.
#[test]
fn a_listed_item_says_what_its_coming_sale_is_held_under() -> anyhow::Result<()> {
    let row = json!({
        "boCd": "B999999", "saNo": "20990130000001", "maemulSer": "1", "mokmulSer": "1", "maeGiil": "20990315",
        "minmaePrice": "70000000", "notifyMinmaePrice1": "49000000", "maemulUtilCd": "07", "ipchalGbncd": "000332",
        "ipgiganFday": "20990301", "ipgiganTday": "20990308", "mulBigo": "일괄매각",
    });
    let body = json!({"data": {"dlt_srchResult": [row]}}).to_string();
    let line = json!({"request": {}, "http_status": 200, "body": body}).to_string();
    for (name, columns, said) in [
        (
            "item",
            "minimum_bid_price_krw item_usage_code bid_kind_code bid_start_date bid_end_date item_remarks",
            "49000000|07|000332|2099-03-01|2099-03-08|일괄매각",
        ),
        ("sale-result", "minimum_bid_price_krw", "70000000"),
    ] {
        let directory = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(directory.path())?;
        load_reference(&stage)?;
        stage.connection().execute_batch(
            "CREATE TEMP TABLE place_parcels AS SELECT '9999910100100070000' AS pnu;",
        )?;
        let folder = object(&format!("silver/court-auction-{name}"))?;
        let path = landed(stage.directory(), &line)?;
        read(&stage, folder, &path).with_context(|| name.to_owned())?;
        assert_eq!(texts(&stage, columns.split(' '))?, [said], "{name}");
    }
    Ok(())
}

/// Nights that read every condition up to its total, and nights that did not.
#[test]
fn the_items_are_whole_when_every_condition_was_read_to_its_end() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    load_reference(&stage)?;
    stage
        .connection()
        .execute_batch("CREATE TEMP TABLE place_parcels AS SELECT '9999910100100070000' AS pnu;")?;
    let folder = object("silver/court-auction-item")?;
    let nights: Vec<Value> = serde_json::from_str(&fixture("court_item_search_complete.json")?)?;
    for night in nights {
        let lines = night["lines"].as_array().context("lines")?;
        let lines: Vec<_> = lines.iter().map(Value::to_string).collect();
        let path = landed(stage.directory(), &lines.join("\n"))?;
        assert_eq!(
            read(&stage, folder, &path)?.whole,
            night["complete"].as_bool().context("complete")?,
            "{}",
            night["case"]
        );
    }
    Ok(())
}

/// A folder over the table of a case's related cases, a list per case, of lines that hold the columns themselves.
fn lists(key: &str, functions: &[(&str, &'static str)]) -> anyhow::Result<ObjectDataset> {
    let table = contract("silver.court_auction_related_case")?;
    let columns: Vec<_> = table
        .columns
        .iter()
        .filter_map(|column| match column.name {
            "source_line_number" => Some("line_number AS source_line_number".to_owned()),
            "court_office_code" => Some("'B999999' AS court_office_code".to_owned()),
            "case_no" => Some("py_text(a_case) AS case_no".to_owned()),
            "related_seq" => Some("TRY_CAST(place AS INTEGER) AS related_seq".to_owned()),
            name if is_load_column(table, name) => None,
            name => Some(format!("NULL AS {name}")),
        })
        .collect();
    let called = functions.first().map_or_else(String::new, |(name, _)| {
        format!(" WHERE {name}(a_case) IS NOT NULL")
    });
    let sql = format!("SELECT {} FROM lines{called}", columns.join(", "));
    let mut files = vec![("rows.sql", &*String::leak(sql))];
    files.extend(functions);
    let named: Vec<_> = functions
        .iter()
        .map(|(name, _)| format!("  {name}: {name}\n"))
        .collect();
    let named = if named.is_empty() {
        String::new()
    } else {
        format!("functions:\n{}", named.concat())
    };
    ObjectDataset::of(
        &format!(
            "table: silver.court_auction_related_case\nkey: {key}\nsplit: object\nreads:\n  lines:\n    \
             bronze: synthetic\n    columns: [a_case, place]\n{named}sql: rows.sql\n"
        ),
        &files,
    )
}

const LIST_KEY: &str = "[court_office_code, case_no, related_seq]";

#[test]
fn a_list_is_one_lines_and_its_key_holds_what_the_list_is_of() -> anyhow::Result<()> {
    let folder = lists(LIST_KEY, &[])?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    for (rows, why) in [
        ([("a", Some(1)), ("b", Some(1))], None),
        (
            [("a", Some(1)), ("a", Some(2))],
            Some("rows of more than one line"),
        ),
        ([("a", Some(1)), ("a", Some(1))], Some("1 repeat one")),
        (
            [("a", Some(1)), ("b", None)],
            Some("1 lack a part of the key"),
        ),
    ] {
        let lines = rows.map(|(case, place)| json!({"a_case": case, "place": place}).to_string());
        let path = landed(stage.directory(), &lines.join("\n"))?;
        let refused = read(&stage, &folder, &path)
            .err()
            .map(|error| format!("{error:#}"));
        assert!(
            match (&refused, why) {
                (Some(error), Some(why)) => error.contains(why),
                (refused, why) => refused.is_none() && why.is_none(),
            },
            "{rows:?}: {refused:?}"
        );
    }
    for key in [
        "[court_office_code, related_seq]",
        "[court_office_code, case_no, related]",
        "[court_office_code, case_no, source_line_number]",
    ] {
        assert!(lists(key, &[]).is_err(), "{key}");
    }
    Ok(())
}

/// Compared with the newest the pass holds of each list, not with every one it held.
#[test]
fn a_table_of_lists_takes_the_lists_that_changed() -> anyhow::Result<()> {
    let folder = lists(LIST_KEY, &[])?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let pass = PassRows::open(&stage, folder.contract(), None)?;
    // A line gives one row, so a list here is one place long: what changes of it is its place.
    for (run, rows, expected) in [
        ("20990101T000000Z", [("a", 1), ("b", 1)], vec!["a|1", "b|1"]),
        ("20990102T000000Z", [("a", 1), ("b", 1)], vec![]),
        ("20990103T000000Z", [("a", 1), ("b", 2)], vec!["b|2"]),
        ("20990104T000000Z", [("a", 1), ("b", 1)], vec!["b|1"]),
    ] {
        let lines = rows.map(|(case, place)| json!({"a_case": case, "place": place}).to_string());
        let path = landed(stage.directory(), &lines.join("\n"))?;
        let object = LandedObject {
            path: &path,
            object_key: run,
            source_snapshot_id: run,
            ingested_at: DateTime::UNIX_EPOCH,
        };
        let read = folder.read(&stage, &object)?;
        let changes = folder.changes(&stage, &object, &read, pass.current(), false)?;
        let found = stage
            .connection()
            .prepare(&format!(
                "SELECT case_no || '|' || related_seq FROM {CHANGES} ORDER BY 1"
            ))?
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        assert_eq!(found, expected, "{run}");
        assert_eq!(
            (changes.rows, changes.removed),
            (u64::try_from(found.len())?, 0)
        );
        pass.add(&stage, CHANGES)?;
    }
    Ok(())
}

/// `DuckDB` binds what a function calls when it is made, whatever the order the folder names them in.
#[test]
fn a_function_may_call_another_the_folder_names() {
    let calls = "CREATE OR REPLACE TEMP MACRO a_first(v) AS b_second(v) + 1;";
    let called = "CREATE OR REPLACE TEMP MACRO b_second(v) AS length(CAST(v AS VARCHAR));";
    let back = "CREATE OR REPLACE TEMP MACRO b_second(v) AS a_first(v) + 1;";
    let unused = "CREATE OR REPLACE TEMP MACRO c_third(v) AS v;";
    for (functions, taken) in [
        (vec![("a_first", calls), ("b_second", called)], true),
        (vec![("a_first", calls), ("b_second", back)], false),
        (vec![("b_second", called), ("c_third", unused)], false),
    ] {
        assert_eq!(lists(LIST_KEY, &functions).is_ok(), taken, "{functions:?}");
    }
}
