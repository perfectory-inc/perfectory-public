//! What a folder read from Bronze may say, and what the engine does with its rows.

use std::path::{Path, PathBuf};

use anyhow::Context;
use chrono::DateTime;
use serde_json::{json, Value};

mod court;
mod onbid;

use super::{LandedObject, ObjectDataset, ObjectRows, CHANGES, ROWS};
use crate::{
    dataset_folders::object,
    duckdb_parquet_stage::{contract_table, DuckDbParquetStage, PYTHON_VALUES_SQL},
    place_identity_stage,
    silver_load_pass::PassRows,
};

const DEFINITION: &str =
    include_str!("../../../../../datasets/silver/onbid-item-bid-result/dataset.yaml");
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
        ("split: object", "split: object\ndocuments_of: [answers]"),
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
        // The table names no parcel.
        ("sql: rows.sql", "sql: rows.sql\nparcel: rows.sql"),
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
    folder.read(stage, &of_run(path))
}

const fn of_run(path: &Path) -> LandedObject<'_> {
    LandedObject {
        path,
        object_key: OBJECT_KEY,
        source_snapshot_id: RUN,
        ingested_at: DateTime::UNIX_EPOCH,
    }
}

/// The place-identity reference of the made-up 합성도 (99) with one 법정동 (합성도 가상시 가나동, 9999910100), and the one
/// building on its road.
fn load_reference(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
    let reference = place_identity_stage::reference_sql()?;
    stage.connection().execute_batch(&format!(
        "{PYTHON_VALUES_SQL}
         CREATE TABLE place_code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
         effective_date VARCHAR, source VARCHAR);
         CREATE TABLE place_dong_names AS SELECT * FROM (VALUES
           ('9900000000', '합성도', '존재'), ('9999910100', '합성도 가상시 가나동', '존재')) t(region_cd, full_name, status);
         {reference}
         CREATE TEMP TABLE place_titles AS SELECT * FROM (VALUES ('9999910100100070000', '합성도 가상시 가나대로 3', true)) \
           t(pnu, road_address_raw, served);
         CREATE TEMP TABLE place_official (pnu VARCHAR, served BOOLEAN, road_name VARCHAR, road_main_no INTEGER, road_sub_no INTEGER, ended BOOLEAN);"
    ))?;
    Ok(())
}

/// Asks for the parcels `path`'s rows tell of, as a load does before it reads its objects: every parcel they ask about is
/// served but one.
fn load_places(
    stage: &DuckDbParquetStage,
    folder: &ObjectDataset,
    path: &Path,
) -> anyhow::Result<()> {
    load_reference(stage)?;
    ObjectDataset::ask(stage, &[(folder, of_run(path))])?;
    stage.connection().execute_batch(
        "CREATE TEMP TABLE place_parcels AS SELECT pnu FROM place_asked WHERE pnu <> '9999910100100090000';",
    )?;
    Ok(())
}

/// The parcel of each of [`ROWS`], by its item, as text: the PNU, how it was found and why it was not.
fn parcels(stage: &DuckDbParquetStage) -> anyhow::Result<Vec<String>> {
    Ok(stage
        .connection()
        .prepare(&format!(
            "SELECT concat_ws(' ', cltr_mng_no, coalesce(pnu, '-'), coalesce(pnu_basis, pnu_unresolved_reason)) \
             FROM {ROWS} ORDER BY cltr_mng_no"
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

/// `columns` of [`ROWS`] as the expected rows are written: each as text on one line, `NULL` for none, a time as UTC to the
/// microsecond, joined by `|`, sorted.
fn texts(
    stage: &DuckDbParquetStage,
    columns: impl IntoIterator<Item = impl AsRef<str>>,
) -> anyhow::Result<Vec<String>> {
    let columns = columns
        .into_iter()
        .map(|name| {
            let name = name.as_ref();
            format!(
                "coalesce(CASE WHEN typeof({name}) = 'TIMESTAMP WITH TIME ZONE' \
                 THEN strftime(make_timestamp(epoch_us(TRY_CAST({name} AS TIMESTAMPTZ))), '%Y-%m-%d %H:%M:%S.%f') \
                 ELSE replace(CAST({name} AS VARCHAR), chr(10), '\\n') END, 'NULL')"
            )
        })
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

/// [`placed_folder`] of a list that is always whole, with more lines of its definition.
fn placed_list(defined: &str) -> anyhow::Result<ObjectDataset> {
    placed(
        "",
        "SELECT cltr_mng_no, pbct_cdtn_no, [org_name] AS addresses FROM rows",
        &format!("removed_when: whole.sql\n{defined}"),
    )
}

/// A definition of the item list over lines that hold the columns themselves, whose road and lot stand in two of the
/// table's, with the SQL's columns `more` and `parcel`, the statement that tells of a row's parcel.
fn placed_folder(more: &str, parcel: &str) -> anyhow::Result<ObjectDataset> {
    placed(more, parcel, "")
}

/// [`placed_folder`] with more lines of its definition.
fn placed(more: &str, parcel: &str, defined: &str) -> anyhow::Result<ObjectDataset> {
    let table = &lakehouse_domain::SILVER_ONBID_REAL_ESTATE_ITEM;
    let columns: Vec<_> = table
        .columns
        .iter()
        .filter_map(|column| match column.name {
            "source_line_number" => Some("line_number AS source_line_number".to_owned()),
            "cltr_mng_no" => Some("py_text(name) AS cltr_mng_no".to_owned()),
            "pbct_cdtn_no" => Some("1 AS pbct_cdtn_no".to_owned()),
            "item_name" => Some("py_text(road) AS item_name".to_owned()),
            "org_name" => Some("py_text(lot) AS org_name".to_owned()),
            "pnu" | "pnu_basis" | "pnu_unresolved_reason" | "register_pnu" => None,
            name if crate::silver_changes::is_load_column(table, name) => None,
            name => Some(format!("NULL AS {name}")),
        })
        .collect();
    let sql = format!("SELECT {}{more} FROM lines", columns.join(", "));
    ObjectDataset::of(
        &format!(
            "table: silver.onbid_real_estate_item\nkey: [cltr_mng_no, pbct_cdtn_no]\nsplit: object\nreads:\n  lines:\n    \
             bronze: synthetic\n    columns: [name, road, lot]\nsql: rows.sql\nparcel: parcel.sql\n{defined}"
        ),
        &[
            ("rows.sql", String::leak(sql)),
            ("parcel.sql", String::leak(parcel.to_owned())),
            ("whole.sql", "SELECT true AS whole"),
        ],
    )
}

/// A source that gives no code: its addresses in the order the folder tells them, and the address's own reason.
#[test]
fn a_folder_tells_of_each_row_what_its_parcel_is_found_by_and_the_engine_finds_it(
) -> anyhow::Result<()> {
    let told = "SELECT cltr_mng_no, pbct_cdtn_no, [item_name, org_name] AS addresses FROM rows";
    let folder = placed_folder("", told)?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let lines = [
        json!({"name": "a", "road": "합성도 가상시 가나대로 3", "lot": ""}),
        json!({"name": "b", "road": "회원권", "lot": "합성도 가상시 가나동 8"}),
        json!({"name": "c", "road": "회원권", "lot": null}),
        json!({"name": "d", "road": null, "lot": null}),
    ]
    .map(|line| line.to_string())
    .join("\n");
    let path = landed(stage.directory(), &lines)?;
    load_places(&stage, &folder, &path)?;
    let expected = [
        "a 9999910100100070000 road_address",
        "b 9999910100100080000 jibun_address",
        "c - unparsed",
        "d - no_address",
    ];
    read(&stage, &folder, &path)?;
    assert_eq!(parcels(&stage)?, expected);
    // Rows may tell of as many addresses as they have, and of none.
    let fewer = placed_folder(
        "",
        "SELECT cltr_mng_no, pbct_cdtn_no, list_filter([item_name, org_name], lambda told: told <> '') AS addresses FROM rows",
    )?;
    read(&stage, &fewer, &path)?;
    assert_eq!(parcels(&stage)?, expected);
    // The SQL returns the parcel for the engine, or a column the table has not.
    for more in [", NULL AS pnu", ", NULL AS pnu_basis", ", 1 AS other"] {
        assert!(
            read(&stage, &placed_folder(more, told)?, &path).is_err(),
            "{more}"
        );
    }
    // A row told of twice or not at all, no addresses, another column, and what is not the row's to tell.
    for parcel in [
        format!("{told} UNION ALL {told}"),
        format!("{told} WHERE cltr_mng_no <> 'a'"),
        "SELECT cltr_mng_no, pbct_cdtn_no, item_name AS code FROM rows".to_owned(),
        "SELECT cltr_mng_no, pbct_cdtn_no, pnu, [item_name] AS addresses FROM rows".to_owned(),
        "SELECT cltr_mng_no, [item_name] AS addresses FROM rows".to_owned(),
    ] {
        assert!(
            read(&stage, &placed_folder("", &parcel)?, &path).is_err(),
            "{parcel}"
        );
    }
    assert!(placed_folder(
        "",
        "SELECT cltr_mng_no, pbct_cdtn_no, [road] AS addresses FROM lines"
    )
    .is_err());
    Ok(())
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

/// The object at `path` as the run `run` collected it.
const fn night<'a>(run: &'a str, key: &'a str, path: &'a Path) -> LandedObject<'a> {
    LandedObject {
        path,
        object_key: key,
        source_snapshot_id: run,
        ingested_at: DateTime::UNIX_EPOCH,
    }
}

/// The items of [`CHANGES`], and what each that is marked is marked.
fn changed(stage: &DuckDbParquetStage) -> anyhow::Result<Vec<String>> {
    Ok(stage
        .connection()
        .prepare(&format!(
            "SELECT concat_ws(' ', cltr_mng_no, row_state) FROM {CHANGES} ORDER BY 1"
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

/// What each object of a list adds to what those before it left, one pass over them all: an object's items, `!` after one
/// its source says is over.
fn told(folder: &ObjectDataset, objects: &[(&str, &[&str])]) -> anyhow::Result<Vec<Vec<String>>> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let pass = PassRows::open(&stage, folder.contract(), None)?;
    let mut told = Vec::new();
    for (run, items) in objects {
        let lines: Vec<_> = items
            .iter()
            .map(|item| {
                let over = item.ends_with('!').then_some("over");
                json!({"name": item.trim_end_matches('!'), "road": over}).to_string()
            })
            .collect();
        let path = stage.directory().join(run);
        std::fs::write(&path, lines.join("\n"))?;
        if told.is_empty() {
            load_places(&stage, folder, &path)?;
        }
        let object = night(run, run, &path);
        let read = folder.read(&stage, &object)?;
        let found = folder.changes(&stage, &object, &read, pass.current(), false)?;
        let rows = changed(&stage)?;
        assert_eq!(found.rows, u64::try_from(rows.len())?);
        let removed = rows.iter().filter(|row| row.ends_with(" removed"));
        assert_eq!(found.removed, u64::try_from(removed.count())?);
        pass.add(&stage, CHANGES)?;
        told.push(rows);
    }
    Ok(told)
}

/// A list moves while its pages are read: 1,551 of the 3,597 sales one list had left out were back within a day
/// (2026-12-23). The first list without an item says it was missed, the next closes it; one that holds it again, whole or
/// not, starts the count anew, and a list read again counts once.
#[test]
fn an_item_is_closed_by_the_second_list_in_a_row_without_it() -> anyhow::Result<()> {
    let list = placed_list("")?;
    let (first, second, third, fourth) = ("20990101", "20990102", "20990103", "20990104");
    assert_eq!(
        told(
            &list,
            &[
                (first, &["a", "b"]),
                (second, &["b"]),
                (second, &["b"]),
                (third, &["b"]),
                (fourth, &["b"]),
            ]
        )?,
        [
            vec!["a", "b"],
            vec!["a missed"],
            vec![],
            vec!["a removed"],
            vec![]
        ]
    );
    assert_eq!(
        told(
            &list,
            &[
                (first, &["a", "b"]),
                (second, &["b"]),
                (third, &["a", "b"]),
                (fourth, &["b"]),
            ]
        )?,
        [
            vec!["a", "b"],
            vec!["a missed"],
            vec!["a"],
            vec!["a missed"]
        ]
    );
    // An older list that comes late says nothing of an item a newer one told of.
    assert_eq!(
        told(&list, &[(second, &["a", "b"]), (first, &["b"])])?[1],
        Vec::<String>::new()
    );
    Ok(())
}

/// Where the last row of an item says its source is done with it, one list is enough.
#[test]
fn an_item_its_source_says_is_over_is_closed_by_the_first_list_without_it() -> anyhow::Result<()> {
    let over =
        "closed_at_once_when: item_name = 'over' AND compared_at < '2099-01-01'::TIMESTAMPTZ\n";
    assert_eq!(
        told(
            &placed_list(over)?,
            &[("20990101", &["a!", "b", "c"]), ("20990102", &["c"])]
        )?,
        [vec!["a", "b", "c"], vec!["a removed", "b missed"]]
    );
    for refused in [
        "closed_at_once_when: ' '\n",
        "closed_at_once_when: EXISTS (FROM other)\n",
    ] {
        assert!(placed_list(refused).is_err(), "{refused}");
    }
    let parcel = "SELECT cltr_mng_no, pbct_cdtn_no, [org_name] AS addresses FROM rows";
    assert!(
        placed("", parcel, over).is_err(),
        "no object is the whole list"
    );
    Ok(())
}

/// One whole list no longer holds an item, the next list of the same pass holds it again. Against the head and the rows
/// the first list added, the second appends it again; against the head alone it would read as unchanged and stay marked.
#[test]
fn an_item_listed_again_after_it_left_in_one_pass_is_appended() -> anyhow::Result<()> {
    let folder = placed_list("")?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let file = |name: &str, numbers: &[&str]| -> anyhow::Result<PathBuf> {
        let lines: Vec<_> = numbers
            .iter()
            .map(|number| json!({"name": number}).to_string())
            .collect();
        let path = stage.directory().join(name);
        std::fs::write(&path, lines.join("\n"))?;
        Ok(path)
    };
    let before = file("before", &["a"])?;
    let (left, back) = (file("left", &["b"])?, file("back", &["a", "b"])?);
    load_places(&stage, &folder, &before)?;
    folder.read(&stage, &night("20990101T000000Z", "before", &before))?;
    contract_table(
        stage.connection(),
        folder.contract(),
        "head_rows",
        &format!("FROM {ROWS}"),
    )?;
    let pass = PassRows::open(&stage, folder.contract(), Some("head_rows"))?;

    let object = night("20990102T000000Z", "left", &left);
    let read = folder.read(&stage, &object)?;
    let found = folder.changes(&stage, &object, &read, pass.current(), false)?;
    assert_eq!((found.rows, found.removed), (2, 0));
    assert_eq!(changed(&stage)?, ["a missed", "b"]);
    pass.add(&stage, CHANGES)?;

    let object = night("20990103T000000Z", "back", &back);
    let read = folder.read(&stage, &object)?;
    let found = folder.changes(&stage, &object, &read, pass.current(), false)?;
    assert_eq!((found.rows, found.removed), (1, 0));
    assert_eq!(changed(&stage)?, ["a"]);
    folder.changes(&stage, &object, &read, "head_rows", false)?;
    assert_eq!(
        changed(&stage)?,
        ["b"],
        "against the head alone the item that came back is lost"
    );
    Ok(())
}

/// An object read again appends nothing, and one read again under a new code version nothing the table holds a newer
/// answer of.
#[test]
fn an_object_read_again_changes_nothing() -> anyhow::Result<()> {
    let folder = object("silver/onbid-item-bid-result")?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let of = |name: &str, rate: &str| -> anyhow::Result<PathBuf> {
        let path = stage.directory().join(name);
        let rounds = json!([item("a", &json!({"feeRate": rate})), item("b", &json!({}))]);
        std::fs::write(
            &path,
            answer(&json!(200), &items("00", &rounds)).to_string(),
        )?;
        Ok(path)
    };
    let (old, new) = (of("old", "1")?, of("new", "2")?);
    let pass = PassRows::open(&stage, folder.contract(), None)?;
    let count = |run: &str, path: &Path, rederived: bool| -> anyhow::Result<u64> {
        let object = night(run, run, path);
        let read = folder.read(&stage, &object)?;
        let found = folder.changes(&stage, &object, &read, pass.current(), rederived)?;
        pass.add(&stage, CHANGES)?;
        Ok(found.rows)
    };
    assert_eq!(count("20990101T000000Z", &old, false)?, 2);
    assert_eq!(count("20990101T000000Z", &old, false)?, 0);
    assert_eq!(count("20990102T000000Z", &new, false)?, 1);
    assert_eq!(
        count("20990101T000000Z", &old, true)?,
        0,
        "the newer stands"
    );
    Ok(())
}

/// The items of [`CHANGES`] and where each stands now.
fn moved(stage: &DuckDbParquetStage) -> anyhow::Result<Vec<String>> {
    Ok(stage
        .connection()
        .prepare(&format!(
            "SELECT concat_ws(' ', cltr_mng_no, pnu, pnu_basis) FROM {CHANGES} ORDER BY 1"
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

/// 합성도 가상시 다라동 (9999910200) became 가나동 (9999910100). Every current row is asked about, only those that stand
/// elsewhere now are appended, and of them nothing but the parcel and the load's instant differs.
#[test]
fn the_rows_that_stand_elsewhere_are_appended_with_only_their_parcel_changed() -> anyhow::Result<()>
{
    let folder = placed(
        "",
        "SELECT cltr_mng_no, pbct_cdtn_no, ltno_pnu_raw AS code, [item_name] AS addresses FROM rows",
        "removed_when: whole.sql\n",
    )?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let connection = stage.connection();
    load_reference(&stage)?;
    connection.execute_batch(&format!(
        "INSERT INTO place_code_changes VALUES \
           ('pair', '9999910200', '9999910100', 'eupmyeondong', '2099-01-01', 'derived:x');
         {}",
        place_identity_stage::reference_sql()?
    ))?;
    contract_table(
        connection,
        folder.contract(),
        "head_rows",
        "SELECT *, 1 AS pbct_cdtn_no, 7 AS source_line_number, '20990101T000000Z' AS source_snapshot_id, \
                'the object of ' || cltr_mng_no AS source_record_id, to_timestamp(0) AS ingested_at_utc \
         FROM (VALUES \
           ('a', '9999910200100070000', '합성', '9999910200100070000', 'legal_dong_code', NULL, NULL), \
           ('b', NULL, '합성도 가상시 가나동 8', NULL, NULL, 'parcel_absent', NULL), \
           ('c', '9999910100100070000', '합성', '9999920100100010000', 'legal_dong_code', NULL, NULL), \
           ('d', NULL, '회원권', NULL, NULL, 'no_source_code', NULL), \
           ('e', NULL, '합성도 가상시 가나동 8', NULL, NULL, NULL, 'removed') \
         ) t(cltr_mng_no, ltno_pnu_raw, item_name, pnu, pnu_basis, pnu_unresolved_reason, row_state)",
    )?;
    let at = DateTime::from_timestamp(86_400, 0).context("an instant")?;
    assert_eq!(folder.ask_again(&stage, "head_rows", at)?, 4);
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE place_parcels AS \
         SELECT pnu FROM place_asked WHERE starts_with(pnu, '9999910100');",
    )?;
    assert_eq!(folder.moved(&stage, "head_rows")?, 3);
    let expected = [
        "a 9999910100100070000 legal_dong_code_superseded",
        "b 9999910100100080000 jibun_address",
        "c 9999910100100070000 legal_dong_code",
    ];
    assert_eq!(moved(&stage)?, expected);
    let (other, stamped): (i64, i64) = connection.query_row(
        &format!(
            "SELECT (SELECT count(*) FROM (SELECT * EXCLUDE (pnu, pnu_basis, pnu_unresolved_reason, ingested_at_utc) FROM {CHANGES} \
                                           EXCEPT ALL \
                                           SELECT * EXCLUDE (pnu, pnu_basis, pnu_unresolved_reason, ingested_at_utc) FROM head_rows)), \
                    (SELECT count(*) FROM {CHANGES} WHERE ingested_at_utc = to_timestamp(86400))"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((other, stamped), (0, 3));

    // The edition no longer holds the parcel `a` stood on, and still holds the one `c` lost.
    connection.execute_batch(&format!(
        "UPDATE {CHANGES} SET pnu = NULL, pnu_basis = NULL, pnu_unresolved_reason = 'parcel_absent' \
         WHERE cltr_mng_no IN ('a', 'c');
         CREATE TEMP TABLE place_served_read AS SELECT '9999920100100010000' AS pnu;
         INSERT INTO {CHANGES} BY NAME SELECT * REPLACE ('f' AS cltr_mng_no) FROM {CHANGES} WHERE cltr_mng_no = 'b';
         INSERT INTO {CHANGES} BY NAME SELECT * REPLACE ('removed' AS row_state) FROM {CHANGES} WHERE cltr_mng_no = 'b';"
    ))?;
    let told: Vec<_> = folder
        .parcel_changes(&stage)?
        .into_iter()
        .map(|change| {
            let (from, to) = (
                change.from.unwrap_or_default(),
                change.to.unwrap_or_default(),
            );
            format!(
                "{} {from} {to} {} {}",
                change.parcel, change.held, change.rows
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            "found parcel_absent jibun_address false 1",
            "lost legal_dong_code parcel_absent false 1",
            "lost legal_dong_code parcel_absent true 1",
            "new  jibun_address false 1",
        ]
    );
    Ok(())
}
