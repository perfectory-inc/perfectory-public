//! What a folder read from Bronze may say, and the Onbid folders against the rows of the roles they replace.

use std::path::{Path, PathBuf};

use anyhow::Context;
use chrono::DateTime;
use serde_json::{json, Value};

mod court;

use super::{collected_day, LandedObject, ObjectDataset, ObjectRows, ROWS};
use crate::{
    dataset_folders::{listed_tables, object},
    duckdb_parquet_stage::{DuckDbParquetStage, PYTHON_VALUES_SQL},
    onbid_silver_stage::{read_object, OnbidSource, PlannedObject, Role},
    place_identity_stage,
};

const DEFINITION: &str =
    include_str!("../../../../../datasets/silver/onbid-item-bid-result/dataset.yaml");
/// The provider's answers with every kind of value it may send, under made-up numbers.
const ANSWERS: &str = include_str!("../onbid_silver_stage/fixtures/item_bid_result.jsonl");
const OBJECT_KEY: &str = "bronze/source=synthetic/onbid-20990102t030405z.gz";
const RUN: &str = "20990102T030405Z";

#[test]
fn the_lists_of_both_auctions_say_when_they_were_collected() -> anyhow::Result<()> {
    let mut tables = listed_tables()?;
    tables.sort_unstable();
    assert_eq!(
        tables,
        ["silver.court_auction_item", "silver.onbid_real_estate_item"]
    );
    for path in ["silver/court-auction-item", "silver/onbid-item-list"] {
        let latest = object(path)?.contract().current_row_latest();
        let order = latest
            .context("the table keeps no newest row")?
            .newest_first;
        assert_eq!(order.first(), Some(&"source_snapshot_id"), "{path}");
    }
    Ok(())
}

#[test]
fn a_night_s_collection_is_of_the_korean_day() -> anyhow::Result<()> {
    let connection = duckdb::Connection::open_in_memory()?;
    let day = |instants: &str| -> anyhow::Result<Option<String>> {
        let rows = format!("(SELECT unnest({instants}::VARCHAR[]) AS source_snapshot_id)");
        Ok(collected_day(&connection, &rows)?.map(|day| day.to_string()))
    };
    assert_eq!(
        day("['20990102T150000Z', '20990102T145959Z']")?,
        Some("2099-01-03".to_owned())
    );
    assert_eq!(day("['20990102T145959Z']")?, Some("2099-01-02".to_owned()));
    assert_eq!(day("[]")?, None);
    Ok(())
}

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
    folder.read(
        stage,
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
    same_rows(Role::ItemBidResult, &lines)?;
    Ok(())
}

/// The rows of `role`'s folder over `lines` are the rows of the role.
/// Whether the object was read to its end, as the folder and the role both say.
fn same_rows(role: Role, lines: &str) -> anyhow::Result<bool> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let path = landed(stage.directory(), lines)?;
    let source = OnbidSource::compiled()?;
    stage.connection().execute_batch(&source.values_sql())?;
    let folder = object(role.folder())?;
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
    let own = match role {
        Role::ItemList => {
            load_places(&stage)?;
            "onbid_staged"
        }
        // The role keeps a file once per round it was asked through; the later line is the current one.
        Role::ItemPhoto => {
            "(FROM onbid_rows QUALIFY row_number() OVER (PARTITION BY cltr_mng_no, sha256 ORDER BY source_line_number DESC) = 1)"
        }
        _ => "onbid_rows",
    };
    let (rows, lines_with_rows): (i64, i64) = stage.connection().query_row(
        &format!("SELECT count(*), count(DISTINCT source_line_number) FROM {own}"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let expected = ObjectRows {
        lines: u64::try_from(lines.lines().filter(|line| !line.trim().is_empty()).count())?,
        lines_with_rows: u64::try_from(lines_with_rows)?,
        rows: u64::try_from(rows)?,
        whole: before.complete,
    };
    assert_eq!(read(&stage, folder, &path)?, expected);
    for (of, not_of) in [(own, ROWS), (ROWS, own)] {
        let found: i64 = stage.connection().query_row(
            &format!("SELECT count(*) FROM (FROM {of} EXCEPT ALL FROM {not_of})"),
            [],
            |row| row.get(0),
        )?;
        assert_eq!(found, 0, "{}: rows only in {of}", role.name());
    }
    Ok(before.complete)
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
         CREATE TEMP TABLE place_official (pnu VARCHAR, served BOOLEAN, road_name VARCHAR, road_main_no INTEGER, road_sub_no INTEGER);"
    ))?;
    Ok(())
}

/// The parcels the rows of `onbid_rows` go on, as the load puts them (`onbid_staged`): every parcel they ask about is
/// served but one.
fn load_places(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
    load_reference(stage)?;
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE TEMP TABLE place_rows AS SELECT row_number() OVER () AS _row, pnu, item_name AS address, \
           cltr_mng_no, pbct_cdtn_no FROM onbid_rows;",
    )?;
    place_identity_stage::offers(stage)?;
    connection.execute_batch(
        "CREATE TEMP TABLE place_parcels AS SELECT pnu FROM place_asked WHERE pnu <> '9999910100100090000';",
    )?;
    place_identity_stage::place(stage)?;
    connection.execute_batch(
        "CREATE TEMP TABLE onbid_staged AS \
         SELECT r.* REPLACE (p.pnu AS pnu, p.pnu_basis AS pnu_basis, p.pnu_unresolved_reason AS pnu_unresolved_reason, p.register_pnu AS register_pnu) \
         FROM onbid_rows r JOIN place_rows x USING (cltr_mng_no, pbct_cdtn_no) JOIN place_result p ON p._row = x._row;",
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

/// The code the provider gives, then the address its item name begins with.
#[test]
fn the_items_stand_on_the_parcels_the_load_puts_them_on() -> anyhow::Result<()> {
    let of = |number: &str, code: Option<&str>, name: &str| {
        item(number, &json!({"ltnoPnu": code, "onbidCltrNm": name}))
    };
    // The provider spells a lot on plain land with a 0 where a PNU has a 1.
    let listed = json!([
        of("a", Some("9999910100000070000"), "합성도 가상시 가나동 8"),
        of(
            "b",
            Some("9999910100000090000"),
            "합성도 가상시 가나동 8, 101호"
        ),
        of("c", None, "합성도 가상시 가나대로 3 상가"),
        of("d", None, "합성도 가상시 다라동 1"),
        of("e", None, "콘도 회원권"),
        of("f", Some("9999910100000090000"), "콘도 회원권"),
    ]);
    let lines = answer(&json!(200), &items("00", &listed)).to_string();
    same_rows(Role::ItemList, &lines)?;

    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let path = landed(stage.directory(), &lines)?;
    let source = OnbidSource::compiled()?;
    stage.connection().execute_batch(&source.values_sql())?;
    let folder = object("silver/onbid-item-list")?;
    read_object(
        &stage,
        &source,
        folder.contract(),
        &PlannedObject {
            object_key: OBJECT_KEY.to_owned(),
            role: Role::ItemList,
            source_snapshot_id: RUN.to_owned(),
            path: path.clone(),
        },
        DateTime::UNIX_EPOCH,
    )?;
    load_places(&stage)?;
    read(&stage, folder, &path)?;
    assert_eq!(
        parcels(&stage)?,
        [
            "a 9999910100100070000 legal_dong_code",
            "b 9999910100100080000 jibun_address",
            "c 9999910100100070000 road_address",
            "d - no_legal_dong",
            "e - no_source_code",
            "f - parcel_absent",
        ]
    );
    Ok(())
}

/// A definition of the item list over lines that hold the columns themselves, whose road and lot stand in two of the
/// table's, with the SQL's columns `more` and `parcel`, the statement that tells of a row's parcel.
fn placed_folder(more: &str, parcel: &str) -> anyhow::Result<ObjectDataset> {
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
        "table: silver.onbid_real_estate_item\nkey: [cltr_mng_no, pbct_cdtn_no]\nsplit: object\nreads:\n  lines:\n    \
         bronze: synthetic\n    columns: [name, road, lot]\nsql: rows.sql\nparcel: parcel.sql\n",
        &[
            ("rows.sql", String::leak(sql)),
            ("parcel.sql", String::leak(parcel.to_owned())),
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
    stage.connection().execute_batch(
        "CREATE TEMP TABLE onbid_rows AS SELECT '9999910100100080000' AS pnu, NULL::VARCHAR AS pnu_basis, \
           NULL::VARCHAR AS pnu_unresolved_reason, NULL::VARCHAR AS register_pnu, '' AS item_name, 'a' AS cltr_mng_no, 1 AS pbct_cdtn_no;",
    )?;
    stage
        .connection()
        .execute_batch(crate::duckdb_parquet_stage::PYTHON_VALUES_SQL)?;
    load_places(&stage)?;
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

/// The open rounds, and whether the object read every one of them: a combination of division and private contract ends once its
/// pages hold the total, or at an answer of no data before any item; an empty page is no end.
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
    let mut ended: Vec<_> = others.iter().map(|asked| line(asked, 200, &none)).collect();
    // One combination holds a round of its own, so that a list always has a row to compare.
    ended[0] = line(&others[0], 200, &page(&["z"], &json!(1)));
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
            false,
        ),
        (vec![(200, page(&[], &json!(0)))], true),
        (vec![(200, page(&[], &Value::Null))], false),
        (
            vec![(200, page(&["a"], &json!(9))), (200, none.clone())],
            false,
        ),
        (vec![(200, page(&["a", "b"], &json!(3)))], false),
        (vec![(200, page(&["a"], &Value::Null))], false),
        (vec![(200, page(&["a"], &json!(2))), (500, none)], false),
    ] {
        let mut lines = ended.clone();
        lines.extend(pages.iter().map(|(status, body)| line(last, *status, body)));
        let lines: Vec<_> = lines.iter().map(Value::to_string).collect();
        let lines = lines.join("\n");
        assert_eq!(same_rows(Role::ItemList, &lines)?, whole, "{pages:?}");
    }
    same_rows(
        Role::ItemList,
        include_str!("../onbid_silver_stage/fixtures/item_list.jsonl"),
    )?;
    Ok(())
}

#[test]
fn the_bid_information_is_the_rows_of_the_role_it_replaces() -> anyhow::Result<()> {
    same_rows(
        Role::ItemBidInfo,
        include_str!("../onbid_silver_stage/fixtures/item_bid_info.jsonl"),
    )?;
    Ok(())
}

/// The media of the item detail, and one file named again: by a later field of its item, on a later line, and through
/// another round.
#[test]
fn the_photos_are_the_rows_of_the_role_they_replace() -> anyhow::Result<()> {
    let fixture = include_str!("../onbid_silver_stage/fixtures/item_photo.jsonl");
    same_rows(Role::ItemPhoto, fixture)?;
    let file = |hash: &str| json!([{"sha256": hash, "media_format": "png", "size_bytes": 1}]);
    let line =
        |more: Value| answer(&json!(200), &items("00", &json!([item("a", &more)]))).to_string();
    let lines = [
        line(
            json!({"potoUrlList": file("one"), "apslEvlClgList": file("one"), "vdoUrlAdrListMedia": file("two")}),
        ),
        line(json!({"pbctCdtnNo": 2, "atchFileList": file("two")})),
    ];
    same_rows(Role::ItemPhoto, &lines.join("\n"))?;
    Ok(())
}

/// Everything else of the item detail, less the names of people, whichever field and depth hold them.
#[test]
fn the_details_are_the_rows_of_the_role_they_replace_and_name_no_one() -> anyhow::Result<()> {
    let fixture = include_str!("../onbid_silver_stage/fixtures/item_detail.jsonl");
    same_rows(Role::ItemDetail, fixture)?;
    let named = json!([item(
        "a",
        &json!({
            "leasInfList": [{"cltrInprNm": "아무개", "b": 1}],
            "ocpyRelList": [{"a": {"acpmPrptOcpyIrpsFlnm": "아무개", "b": 2}}],
            "sqmsList": [{"acpmPrptBondDclFlnm": "아무개"}],
        })
    )]);
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let lines = answer(&json!(200), &items("00", &named)).to_string();
    let path = landed(stage.directory(), &lines)?;
    read(&stage, object("silver/onbid-item-detail")?, &path)?;
    let kept: (String, String, String) = stage.connection().query_row(
        &format!("SELECT leas_inf_list_json, ocpy_rel_list_json, sqms_list_json FROM {ROWS}"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(
        kept,
        (
            r#"[{"b":1}]"#.to_owned(),
            r#"[{"a":{"b":2}}]"#.to_owned(),
            "[{}]".to_owned()
        )
    );
    Ok(())
}

#[test]
fn the_announcements_are_the_rows_of_the_role_they_replace() -> anyhow::Result<()> {
    same_rows(
        Role::Announcement,
        include_str!("../onbid_silver_stage/fixtures/announcement.jsonl"),
    )?;
    Ok(())
}

#[test]
fn the_openings_are_the_rows_of_the_role_they_replace() -> anyhow::Result<()> {
    same_rows(
        Role::AnnouncementBidResult,
        include_str!("../onbid_silver_stage/fixtures/announcement_bid_result.jsonl"),
    )?;
    Ok(())
}

#[test]
fn the_announcement_details_are_the_rows_of_the_role_they_replace() -> anyhow::Result<()> {
    same_rows(
        Role::AnnouncementDetail,
        include_str!("../onbid_silver_stage/fixtures/announcement_detail.jsonl"),
    )?;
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
