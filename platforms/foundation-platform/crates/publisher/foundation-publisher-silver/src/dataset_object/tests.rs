//! What a folder read from Bronze may say, and the Onbid folders against the rows of the roles they replace.

use std::path::{Path, PathBuf};

use anyhow::Context;
use chrono::DateTime;
use serde_json::{json, Value};

use super::{LandedObject, ObjectDataset, ObjectRows, ROWS};
use crate::{
    dataset_folders::object,
    duckdb_parquet_stage::DuckDbParquetStage,
    onbid_silver_stage::{read_object, OnbidSource, PlannedObject, Role},
};

const DEFINITION: &str =
    include_str!("../../../../../datasets/silver/onbid-item-bid-result/dataset.yaml");
/// The provider's answers with every kind of value it may send, under made-up numbers.
const ANSWERS: &str = include_str!("../onbid_silver_stage/fixtures/item_bid_result.jsonl");
const OBJECT_KEY: &str = "bronze/source=synthetic/onbid-20990102t030405z.gz";
const RUN: &str = "20990102T030405Z";

#[test]
fn a_folder_read_from_bronze_names_one_source_its_fields_and_its_sql() {
    let sql = "SELECT onbid_whole(item), onbid_decimal(item), onbid_kst(item) \
               FROM (SELECT unnest(onbid_items(onbid_answer(http_status, body)), max_depth := 2) FROM answers)";
    let files = [
        ("rows.sql", sql),
        (
            "datasets/functions/onbid_answer.sql",
            include_str!("../../../../../datasets/functions/onbid_answer.sql"),
        ),
        (
            "datasets/functions/onbid_items.sql",
            include_str!("../../../../../datasets/functions/onbid_items.sql"),
        ),
        (
            "datasets/functions/onbid_whole.sql",
            include_str!("../../../../../datasets/functions/onbid_whole.sql"),
        ),
        (
            "datasets/functions/onbid_decimal.sql",
            include_str!("../../../../../datasets/functions/onbid_decimal.sql"),
        ),
        (
            "datasets/functions/onbid_kst.sql",
            include_str!("../../../../../datasets/functions/onbid_kst.sql"),
        ),
        (
            "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
            include_str!(
                "../../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"
            ),
        ),
    ];
    assert!(ObjectDataset::of(DEFINITION, &files).is_ok());
    for (from, to) in [
        ("split: object", "split: whole"),
        ("split: object", "split: object\npins: [gold.place_number]"),
        // The table keeps every round's result: its contract names no removal column.
        ("sql: rows.sql", "sql: rows.sql\nremoved_when: rows.sql"),
        ("key: [cltr_mng_no, pbct_cdtn_no]", "key: [cltr_mng_no]"),
        ("bronze: datagokr__", "table: silver."),
        ("bronze: datagokr__", "table: silver.a\n    bronze: "),
        ("[http_status, body]", "[]"),
        ("[http_status, body]", "[line_number, body]"),
        (
            "contracts:",
            "  others:\n    bronze: another\n    columns: [body]\ncontracts:",
        ),
        ("  answers:", "  lines:"),
    ] {
        assert!(DEFINITION.contains(from), "{from}");
        let changed = DEFINITION.replacen(from, to, 1);
        assert!(ObjectDataset::of(&changed, &files).is_err(), "{to}");
    }
}

fn item(number: &str, more: &Value) -> Value {
    let mut item = json!({"cltrMngNo": number, "pbctCdtnNo": 1});
    if let (Some(item), Some(more)) = (item.as_object_mut(), more.as_object()) {
        item.extend(more.clone());
    }
    item
}

fn answer(status: &Value, body: &Value) -> Value {
    json!({"request": {}, "http_status": status, "body": body.to_string()})
}

fn items(code: &str, items: &Value) -> Value {
    json!({"header": {"resultCode": code}, "body": {"items": {"item": items}}})
}

fn landed(directory: &Path, lines: &str) -> anyhow::Result<PathBuf> {
    let path = directory.join("object.jsonl");
    std::fs::write(&path, lines)?;
    Ok(path)
}

fn read(
    stage: &DuckDbParquetStage,
    folder: &ObjectDataset,
    path: &Path,
) -> anyhow::Result<ObjectRows> {
    folder.read(
        stage.connection(),
        &LandedObject {
            path,
            object_key: OBJECT_KEY,
            source_snapshot_id: RUN,
            ingested_at: DateTime::UNIX_EPOCH,
        },
    )
}

#[test]
fn the_bid_results_are_the_rows_of_the_role_they_replace() -> anyhow::Result<()> {
    let plain = |number| json!([item(number, &json!({}))]);
    let ok = json!(200);
    let result = json!({"resultCode": "00"});
    let answers = [
        json!({"http_status": 200, "body": "<HTML>503</HTML>"}),
        json!({"http_status": 200}),
        json!({"http_status": 200, "body": null}),
        answer(&json!(500), &items("00", &plain("refused"))),
        answer(&json!("200"), &items("00", &plain("a text for a status"))),
        answer(&json!(200.0), &items("00", &plain("a decimal status"))),
        answer(&ok, &items("03", &plain("no data"))),
        answer(&ok, &items("00", &item("one item, no list", &json!({})))),
        answer(&ok, &items("00", &json!([]))),
        answer(
            &ok,
            &json!({"header": {"resultCode": "00"}, "body": {"items": ""}}),
        ),
        answer(
            &ok,
            &json!({"header": {"resultCode": 0}, "body": {"items": {"item": plain("a number code")}}}),
        ),
        answer(
            &ok,
            &json!({"result": result, "body": {"items": {"item": plain("result, no header")}}}),
        ),
        answer(
            &ok,
            &json!({"header": {}, "result": result, "body": {"items": {"item": plain("an empty header")}}}),
        ),
        answer(
            &ok,
            &items(
                "00",
                &json!([item(
                    "values",
                    &json!({"cltrBidBgngDt": "209913012359", "opbdBgngDt": " 209901020930 ",
                        "cltrOpbdDt": "20990230093000", "scfbAmt": "99999999999999999999", "feeRate": "1,234.5"})
                )]),
            ),
        ),
        answer(
            &ok,
            &items("00", &json!([item("twice", &json!({"feeRate": "1"}))])),
        ),
        answer(
            &ok,
            &items("00", &json!([item("twice", &json!({"feeRate": "2"}))])),
        ),
    ];
    let mut lines = ANSWERS.trim_end().to_owned();
    for answer in &answers {
        lines.push_str("\n\n");
        lines.push_str(&answer.to_string());
    }
    same_rows(Role::ItemBidResult, &lines)
}

/// The rows of `role`'s folder over `lines` are the rows of the role.
fn same_rows(role: Role, lines: &str) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let path = landed(stage.directory(), lines)?;
    let source = OnbidSource::compiled()?;
    stage.connection().execute_batch(&source.values_sql())?;
    let folder = object(role.folder().context("a folder")?)?;
    assert_eq!(folder.contract().table_name, role.table());
    assert_eq!(folder.source(), source.source_slug(role)?);
    let before = read_object(
        &stage,
        &source,
        folder.contract(),
        &PlannedObject {
            object_key: OBJECT_KEY.to_owned(),
            role,
            source_snapshot_id: RUN.to_owned(),
            path: path.clone(),
        },
        DateTime::UNIX_EPOCH,
    )?;
    assert!(before.rows > 0, "{} reads no row", role.name());
    let whole = before.complete;
    let rows = before.rows;
    assert_eq!(read(&stage, folder, &path)?, ObjectRows { rows, whole });
    for (of, not_of) in [("onbid_rows", ROWS), (ROWS, "onbid_rows")] {
        let found: i64 = stage.connection().query_row(
            &format!("SELECT count(*) FROM (FROM {of} EXCEPT ALL FROM {not_of})"),
            [],
            |row| row.get(0),
        )?;
        assert_eq!(found, 0, "{}: rows only in {of}", role.name());
    }
    Ok(())
}

/// The open rounds, and whether the object read every one of them: a combination of division and private contract ends at an
/// answer of no data, at an empty page, or once its pages hold the total.
#[test]
fn the_item_list_is_the_rows_of_the_role_and_whole_when_every_combination_ended(
) -> anyhow::Result<()> {
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"
    ))?;
    let divisions = contract["property_division_codes"]
        .as_object()
        .context("the divisions")?;
    let mut asked = Vec::new();
    for division in divisions.keys().filter(|code| !code.starts_with('$')) {
        for private in ["N", "Y"] {
            asked.push(json!({"prptDivCd": division, "pvctTrgtYn": private}));
        }
    }
    let line = |request: &Value, status: i64, body: &Value| json!({"request": request, "http_status": status, "body": body.to_string()});
    let page = |numbers: &[&str], total: &Value| {
        let items: Vec<_> = numbers
            .iter()
            .map(|number| item(number, &json!({"ltnoPnu": "9999999999000010000"})))
            .collect();
        json!({"header": {"resultCode": "00"}, "body": {"items": {"item": items}, "totalCount": total}})
    };
    let none = json!({"header": {"resultCode": "03"}});
    let (last, others) = asked.split_last().context("a combination")?;
    let ended: Vec<_> = others.iter().map(|asked| line(asked, 200, &none)).collect();
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let folder = object("silver/onbid-item-list")?;
    for (pages, whole) in [
        (
            vec![
                (200, page(&["a", "b"], &json!(3))),
                (200, page(&["c"], &json!(3))),
            ],
            true,
        ),
        (vec![(200, page(&["a", "b"], &json!("2")))], true),
        (
            vec![(200, page(&["a"], &json!(9))), (200, page(&[], &json!(9)))],
            true,
        ),
        (vec![(200, page(&["a", "b"], &json!(3)))], false),
        (vec![(200, page(&["a"], &Value::Null))], false),
        (vec![(200, page(&["a"], &json!(2))), (500, none)], false),
    ] {
        let mut lines = ended.clone();
        lines.extend(pages.iter().map(|(status, body)| line(last, *status, body)));
        let lines: Vec<_> = lines.iter().map(Value::to_string).collect();
        let lines = lines.join("\n");
        same_rows(Role::ItemList, &lines)?;
        let path = landed(stage.directory(), &lines)?;
        assert_eq!(read(&stage, folder, &path)?.whole, whole, "{pages:?}");
    }
    same_rows(
        Role::ItemList,
        include_str!("../onbid_silver_stage/fixtures/item_list.jsonl"),
    )
}

#[test]
fn the_bid_information_is_the_rows_of_the_role_it_replaces() -> anyhow::Result<()> {
    same_rows(
        Role::ItemBidInfo,
        include_str!("../onbid_silver_stage/fixtures/item_bid_info.jsonl"),
    )
}

#[test]
fn the_announcements_are_the_rows_of_the_role_they_replace() -> anyhow::Result<()> {
    same_rows(
        Role::Announcement,
        include_str!("../onbid_silver_stage/fixtures/announcement.jsonl"),
    )
}

#[test]
fn the_openings_are_the_rows_of_the_role_they_replace() -> anyhow::Result<()> {
    same_rows(
        Role::AnnouncementBidResult,
        include_str!("../onbid_silver_stage/fixtures/announcement_bid_result.jsonl"),
    )
}

#[test]
fn the_announcement_details_are_the_rows_of_the_role_they_replace() -> anyhow::Result<()> {
    same_rows(
        Role::AnnouncementDetail,
        include_str!("../onbid_silver_stage/fixtures/announcement_detail.jsonl"),
    )
}

#[test]
fn a_row_without_its_key_and_a_line_that_is_no_json_refuse_the_object() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let folder = object("silver/onbid-item-bid-result")?;
    let keyless = answer(&json!(200), &items("00", &json!([{"cltrMngNo": "a"}])));
    for (lines, why) in [
        (keyless.to_string(), "1 lack a part of the key"),
        ("not a line".to_owned(), "over bronze/source=synthetic"),
    ] {
        let path = landed(stage.directory(), &lines)?;
        let refused = read(&stage, folder, &path)
            .err()
            .map(|error| format!("{error:#}"));
        assert!(
            refused.as_ref().is_some_and(|error| error.contains(why)),
            "{refused:?}"
        );
    }
    Ok(())
}
