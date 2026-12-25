//! The Onbid folders over synthetic objects (item numbers `99…`, PNUs under the synthetic 99999 code, 2099 dates).
//!
//! `fixtures/onbid_<object>.txt` is what the Spark job these loads replaced built from `onbid_<object>.jsonl`, one row
//! per line, its columns joined by `|`, sorted, with two corrections: a provider time is read as its fixed 12 or 14
//! digits, not as the job's `strptime` misread a 12-digit minute (09:30 as 09:03:00), and a person's name is left out of
//! every API's lists, not only the item detail's.

use anyhow::Context;
use serde_json::{json, Value};

use super::{answer, item, items, landed, load_places, load_reference, of_run, parcels, read};
use crate::{
    dataset_folders::object,
    dataset_object::{LandedObject, ObjectRows, ROWS},
    duckdb_parquet_stage::DuckDbParquetStage,
};

/// The object the expected rows are stamped with.
const OBJECT_KEY: &str =
    "bronze/source=datagokr__synthetic/year=2099/month=01/day=02/onbid-20990102t030405z.gz";

/// `columns` of [`ROWS`] as the expected rows are written: each as text, `NULL` for none, a time as UTC to the
/// microsecond, joined by `|`, sorted.
fn texts(stage: &DuckDbParquetStage, columns: &[&str]) -> anyhow::Result<Vec<String>> {
    let columns = columns
        .iter()
        .map(|name| {
            format!(
                "coalesce(CASE WHEN typeof({name}) = 'TIMESTAMP WITH TIME ZONE' \
                 THEN strftime(make_timestamp(epoch_us(TRY_CAST({name} AS TIMESTAMPTZ))), '%Y-%m-%d %H:%M:%S.%f') \
                 ELSE CAST({name} AS VARCHAR) END, 'NULL')"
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

/// The rows of `folder` over the synthetic `source` are the job's, but for the parcel, which the resolver finds.
fn the_jobs_rows(folder: &str, source: &str) -> anyhow::Result<()> {
    let fixture = |kind: &str| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("src/dataset_object/fixtures/onbid_{source}.{kind}"));
        std::fs::read_to_string(&path).with_context(|| path.display().to_string())
    };
    let folder = object(folder)?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let path = landed(stage.directory(), &fixture("jsonl")?)?;
    if folder.names_a_parcel() {
        load_places(&stage, folder, &path)?;
    }
    let object = LandedObject {
        object_key: OBJECT_KEY,
        ..of_run(&path)
    };
    folder.read(&stage, &object)?;
    let written: Vec<_> = folder
        .contract()
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| *name != "ingested_at_utc")
        .collect();
    let of_parcel = |at: usize| {
        folder.names_a_parcel()
            && ["pnu", "pnu_basis", "pnu_unresolved_reason"].contains(&written[at])
    };
    let kept: Vec<_> = (0..written.len()).filter(|at| !of_parcel(*at)).collect();
    let mut expected: Vec<String> = fixture("txt")?
        .lines()
        .map(|line| {
            let cells: Vec<_> = line.split('|').collect();
            assert_eq!(cells.len(), written.len(), "{line}");
            let cells: Vec<_> = kept.iter().map(|at| cells[*at]).collect();
            cells.join("|")
        })
        .collect();
    expected.sort();
    let columns: Vec<_> = kept.iter().map(|at| written[*at]).collect();
    assert_eq!(texts(&stage, &columns)?, expected);
    Ok(())
}

#[test]
fn the_item_list_is_the_jobs() -> anyhow::Result<()> {
    the_jobs_rows("silver/onbid-item-list", "item_list")
}

#[test]
fn the_bid_results_are_the_jobs() -> anyhow::Result<()> {
    the_jobs_rows("silver/onbid-item-bid-result", "item_bid_result")
}

#[test]
fn the_photos_are_the_jobs() -> anyhow::Result<()> {
    the_jobs_rows("silver/onbid-item-photo", "item_photo")
}

#[test]
fn the_details_are_the_jobs() -> anyhow::Result<()> {
    the_jobs_rows("silver/onbid-item-detail", "item_detail")
}

#[test]
fn the_bid_information_is_the_jobs() -> anyhow::Result<()> {
    the_jobs_rows("silver/onbid-item-bid-info", "item_bid_info")
}

#[test]
fn the_announcements_are_the_jobs() -> anyhow::Result<()> {
    the_jobs_rows("silver/onbid-announcement", "announcement")
}

#[test]
fn the_openings_are_the_jobs() -> anyhow::Result<()> {
    the_jobs_rows(
        "silver/onbid-announcement-bid-result",
        "announcement_bid_result",
    )
}

#[test]
fn the_announcement_details_are_the_jobs() -> anyhow::Result<()> {
    the_jobs_rows("silver/onbid-announcement-detail", "announcement_detail")
}

/// The kinds of answer a request may get, and the values that are no time or no count.
#[test]
fn a_bid_result_is_an_item_of_an_answer_that_succeeded() -> anyhow::Result<()> {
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
    let lines: Vec<_> = answers.iter().map(Value::to_string).collect();
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let path = landed(stage.directory(), &lines.join("\n\n"))?;
    let found = read(&stage, object("silver/onbid-item-bid-result")?, &path)?;
    let expected = ObjectRows {
        lines: 16,
        lines_with_rows: 5,
        rows: 5,
        whole: false,
    };
    assert_eq!(found, expected);
    assert_eq!(
        texts(
            &stage,
            &[
                "source_line_number",
                "cltr_mng_no",
                "winning_bid_amount_krw",
                "bid_begins_at",
                "opened_at",
                "opbd_bgng_dt",
                "fee_rate"
            ]
        )?,
        [
            "12|result, no header|NULL|NULL|NULL|NULL|NULL",
            "14|values|NULL|NULL|NULL|2099-01-02 00:30:00.000000|1234.5",
            "16|twice|NULL|NULL|NULL|NULL|2.0",
            "6|a decimal status|NULL|NULL|NULL|NULL|NULL",
            "8|one item, no list|NULL|NULL|NULL|NULL|NULL",
        ]
    );
    Ok(())
}

/// The code the provider gives, then the address its item name begins with.
#[test]
fn an_item_stands_on_the_parcel_of_its_code_then_of_its_name() -> anyhow::Result<()> {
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
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let path = landed(stage.directory(), &lines)?;
    let folder = object("silver/onbid-item-list")?;
    load_places(&stage, folder, &path)?;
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

/// The open rounds, and whether the object read every one of them: a combination of division and private contract ends once its
/// pages hold the total, or at an answer of no data before any item; an empty page is no end.
#[test]
fn the_item_list_is_whole_when_every_combination_ended() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let folder = object("silver/onbid-item-list")?;
    load_reference(&stage)?;
    stage
        .connection()
        .execute_batch("CREATE TEMP TABLE place_parcels (pnu VARCHAR);")?;
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"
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
        let path = landed(stage.directory(), &lines.join("\n"))?;
        assert_eq!(read(&stage, folder, &path)?.whole, whole, "{pages:?}");
    }
    Ok(())
}

/// One file named again by a later field of its item, on a later line, and through another round: the last stands.
#[test]
fn a_photo_is_one_row_of_its_item_whichever_field_and_round_name_it() -> anyhow::Result<()> {
    let file = |hash: &str| json!([{"sha256": hash, "media_format": "png", "size_bytes": 1}]);
    let line =
        |more: Value| answer(&json!(200), &items("00", &json!([item("a", &more)]))).to_string();
    let lines = [
        line(
            json!({"potoUrlList": file("one"), "apslEvlClgList": file("one"), "vdoUrlAdrListMedia": file("two")}),
        ),
        line(json!({"pbctCdtnNo": 2, "atchFileList": file("two")})),
    ];
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let path = landed(stage.directory(), &lines.join("\n"))?;
    read(&stage, object("silver/onbid-item-photo")?, &path)?;
    let columns = [
        "cltr_mng_no",
        "pbct_cdtn_no",
        "sha256",
        "media_kind",
        "source_line_number",
    ];
    assert_eq!(
        texts(&stage, &columns)?,
        ["a|1|one|appraisal|1", "a|2|two|announcement_attachment|2"]
    );
    Ok(())
}

/// The lists of an item detail less the names of people, whichever field and depth hold them.
#[test]
fn a_detail_names_no_one() -> anyhow::Result<()> {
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
