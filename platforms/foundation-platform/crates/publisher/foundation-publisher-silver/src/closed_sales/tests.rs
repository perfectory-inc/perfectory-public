//! What closing a sale closes, on invented sales of 2099.

use super::*;
use crate::{duckdb_parquet_stage::DuckDbParquetStage, intelligence_documents_stage::relation};

type Tables = HashMap<&'static str, String>;

/// Two 동 of no 시도, one of which had the other's code before.
const DONG: i64 = 9_999_910_100;
const FORMER: i64 = 9_999_810_100;

/// A lot of `dong`, as SQL.
fn lot(dong: i64, number: i64) -> String {
    format!("'{dong}1{number:04}0000'")
}

/// Every table of the module by its contract, with no row.
fn empty(stage: &DuckDbParquetStage) -> anyhow::Result<Tables> {
    stage.connection().execute_batch(LOT_RULE)?;
    READS
        .into_iter()
        .map(|table| Ok((table.table_name.as_str(), relation(stage, table, None)?)))
        .collect()
}

/// `rows` as rows of `table` beside those it has, the columns they do not name null.
fn hold(at: &mut Tables, table: &LakehouseTableContract, rows: &[&str]) {
    let name = table.table_name.as_str();
    let rows = rows
        .iter()
        .map(|row| format!(" UNION ALL BY NAME SELECT {row}"))
        .collect::<Vec<_>>()
        .concat();
    at.insert(name, format!("(SELECT * FROM {}{rows})", at[name]));
}

/// Each row in a few words: its sale, then what it closes or, in the sale's own row, how many files it shares.
fn closes(stage: &DuckDbParquetStage, at: &Tables, sales: &[Sale]) -> anyhow::Result<Vec<String>> {
    let joined =
        |parts: [Option<String>; 3]| parts.into_iter().flatten().collect::<Vec<_>>().join("/");
    stage
        .json_rows(&closes_sql(sales, at)?)?
        .iter()
        .map(|row| {
            let row: Closes = serde_json::from_str(row)?;
            let sale = joined([row.court_office_code, row.case_no, row.cltr_mng_no]);
            let what = row.shared_files.map_or_else(
                || joined([row.lane, row.place_id, row.file_hash]),
                |shared| format!("shares {shared}"),
            );
            Ok(format!("{sale}: {what}"))
        })
        .collect()
}

fn case(court: &str, case: &str) -> Sale {
    Sale::Court {
        court: court.to_owned(),
        case: case.to_owned(),
    }
}

fn item(number: &str) -> Sale {
    Sale::Onbid {
        number: number.to_owned(),
    }
}

/// `lots` as the lots of one place each, as the number table holds them.
fn numbers(at: &mut Tables, lots: &[(String, &str)]) {
    let rows = lots
        .iter()
        .map(|(lot, place)| format!("{lot} AS pnu, {place} AS place_id"))
        .collect::<Vec<_>>();
    let rows = rows.iter().map(String::as_str).collect::<Vec<_>>();
    hold(at, &GOLD_PLACE_NUMBER, &rows);
}

/// Two cases of court `B` on show, one of court `C` with the first one's number, and one of `B` only its result is of.
fn court_sales(at: &mut Tables) {
    let listed = |court: &str, named: &str, case: &str, number: &str, lot: &str| {
        format!(
            "'{court}' AS court_office_code, '{named}' AS court_name, '{case}' AS case_no, '{number}' AS user_case_no, \
             'Y' AS item_in_progress_yn, DATE '2099-01-08' AS sale_date, {lot}"
        )
    };
    let (here, there) = ("합성지방법원", "가상지방법원");
    let items = [
        listed(
            "B",
            here,
            "c1",
            "2099타경1",
            &format!("{} AS pnu", lot(DONG, 1)),
        ),
        // An earlier row of it, whose lot the load did not find: the court wrote it under the code its 동 had.
        listed(
            "B",
            here,
            "c1",
            "2099타경1",
            &format!("{} AS source_code_pnu_raw", lot(FORMER, 4)),
        ),
        listed(
            "B",
            here,
            "c2",
            "2099타경2",
            &format!("{} AS pnu", lot(DONG, 1)),
        ),
        listed(
            "C",
            there,
            "c1",
            "2099타경1",
            &format!("{} AS pnu", lot(DONG, 3)),
        ),
    ];
    hold(
        at,
        &SILVER_COURT_AUCTION_ITEM,
        &items.each_ref().map(String::as_str),
    );
    hold(
        at,
        &SILVER_COURT_AUCTION_SALE_RESULT,
        &[
            "'B' AS court_office_code, 'sold' AS case_no, '2098타경9' AS user_case_no",
            &format!(
                "'B' AS court_office_code, 'c1' AS case_no, '2099타경1' AS user_case_no, {} AS pnu",
                lot(DONG, 2)
            ),
        ],
    );
    hold(
        at,
        &SILVER_COURT_AUCTION_ITEM_PHOTO,
        &[
            "'B' AS court_office_code, 'c1' AS case_no, 'own' AS sha256",
            "'B' AS court_office_code, 'c1' AS case_no, 'both' AS sha256",
            "'B' AS court_office_code, 'c2' AS case_no, 'both' AS sha256",
            "'B' AS court_office_code, 'c1' AS case_no, 'once' AS sha256",
            "'B' AS court_office_code, 'sold' AS case_no, 'once' AS sha256",
        ],
    );
    hold(
        at,
        &SILVER_COURT_AUCTION_APPRAISAL_REPORT,
        &["'B' AS court_office_code, 'c1' AS case_no, 'paper' AS sha256"],
    );
    hold(
        at,
        &SILVER_MEDIA_PAPER_CHECK,
        &[
            "'paper' AS sha256, 'an older copy' AS shown_sha256",
            "'paper' AS sha256, NULL AS shown_sha256",
        ],
    );
    numbers(
        at,
        &[
            // Another place had the first lot's number before, and no place has it since.
            (lot(DONG, 1), "'P-0'"),
            (lot(DONG, 1), "'P-1'"),
            (lot(DONG, 1), "NULL"),
            (lot(DONG, 2), "'P-2'"),
            (lot(DONG, 3), "'P-3'"),
            (lot(DONG, 4), "'P-4'"),
        ],
    );
    let codes = [(FORMER, 1), (DONG, 0)].map(|(code, hops)| {
        format!("'{code}' AS code, '{DONG}' AS current_code, 'current' AS status, {hops} AS hops")
    });
    hold(
        at,
        &SILVER_LEGAL_DONG_CODE_CURRENT,
        &codes.each_ref().map(String::as_str),
    );
}

/// A case is found by either name of its court and either number, and closes every place that has had the number of a lot
/// its rows say, and every file but one another sale on show names.
#[test]
fn a_case_closes_its_places_and_its_own_files() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let mut at = empty(&stage)?;
    court_sales(&mut at);
    let alone = [
        "B/c1: shares 1",
        "B/c1: parcel-court-auction/P-0",
        "B/c1: parcel-court-auction/P-1",
        "B/c1: parcel-court-auction/P-2",
        "B/c1: parcel-court-auction/P-4",
        "B/c1: an older copy",
        "B/c1: once",
        "B/c1: own",
        "B/c1: paper",
    ];
    for asked in [case("B", "c1"), case("합성지방법원", "2099타경1")] {
        assert_eq!(closes(&stage, &at, &[asked])?, alone);
    }
    // Asked for together, the two close the file only they name.
    let both = closes(&stage, &at, &[case("B", "c1"), case("B", "c2")])?;
    assert_eq!(
        both,
        [
            "B/c1: shares 0",
            "B/c1: parcel-court-auction/P-0",
            "B/c1: parcel-court-auction/P-1",
            "B/c1: parcel-court-auction/P-2",
            "B/c1: parcel-court-auction/P-4",
            "B/c1: an older copy",
            "B/c1: both",
            "B/c1: once",
            "B/c1: own",
            "B/c1: paper",
            "B/c2: shares 0",
            "B/c2: parcel-court-auction/P-0",
            "B/c2: parcel-court-auction/P-1",
            "B/c2: both",
        ]
    );
    assert_eq!(
        closes(&stage, &at, &[case("B", "2098타경9")])?,
        ["B/sold: shares 1"]
    );
    // A number no table has, and nothing asked for.
    assert!(closes(&stage, &at, &[case("B", "c3")])?.is_empty());
    assert!(closes(&stage, &at, &[])?.is_empty());
    Ok(())
}

/// The row groups `plan` read of the file it reads, and how many the file has.
fn row_groups(plan: &serde_json::Value) -> Option<(u64, u64)> {
    if plan["extra_info"]["Function"] == "READ_PARQUET" {
        let read = plan["row_groups_scanned"].as_u64();
        return read.zip(plan["total_row_groups_to_scan"].as_u64());
    }
    plan["children"].as_array()?.iter().find_map(row_groups)
}

/// How long a closing takes hangs on what it closes: of the nation's numbers it reads the row group its lot is in.
#[test]
fn a_closing_reads_the_numbers_beside_its_lots_alone() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let mut at = empty(&stage)?;
    let file = stage.directory().join("numbers.parquet");
    let file = crate::duckdb_parquet_stage::sql_path(&file)?;
    stage.connection().execute_batch(&format!(
        "SET threads = 1; \
         COPY (SELECT ({DONG} + number // 9999)::VARCHAR || '1' || printf('%04d', 1 + number % 9999) || '0000' AS pnu, \
           'P-' || number AS place_id FROM range(400000) t(number) ORDER BY pnu) \
         TO '{file}' (FORMAT parquet, ROW_GROUP_SIZE 20000); RESET tracked_metrics;"
    ))?;
    at.insert(
        GOLD_PLACE_NUMBER.table_name.as_str(),
        format!("(SELECT * FROM read_parquet('{file}'))"),
    );
    hold(
        &mut at,
        &SILVER_COURT_AUCTION_ITEM,
        &[&format!(
            "'B' AS court_office_code, 'c1' AS case_no, {} AS pnu",
            lot(DONG, 7)
        )],
    );
    let asked = [case("B", "c1")];
    assert_eq!(
        closes(&stage, &at, &asked)?,
        ["B/c1: shares 0", "B/c1: parcel-court-auction/P-6"]
    );
    let plan: String = stage.connection().query_row(
        &format!(
            "EXPLAIN (ANALYZE, FORMAT json) {}",
            closes_sql(&asked, &at)?
        ),
        [],
        |row| row.get(1),
    )?;
    let plan: serde_json::Value = serde_json::from_str(&plan)?;
    assert_eq!(row_groups(&plan["operator"][0]), Some((1, 20)));
    Ok(())
}

/// An item closes the places of the items sold with it too, whose documents list it, and of its notice's files those no
/// other item is sold by.
#[test]
fn an_onbid_item_closes_its_places_and_its_own_files() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let mut at = empty(&stage)?;
    let sold_by = |number: &str, notice: i64, lot: &str| {
        format!(
            "'{number}' AS cltr_mng_no, {notice} AS onbid_pbanc_no, {notice} AS pbct_no, {lot} AS pnu, \
             TIMESTAMP '2099-01-09 08:00:00' AS bid_ends_at"
        )
    };
    let items = [
        sold_by("i1", 1, &lot(DONG, 1)),
        sold_by("i2", 1, &lot(DONG, 2)),
        sold_by("i3", 3, "NULL"),
    ];
    hold(
        &mut at,
        &SILVER_ONBID_REAL_ESTATE_ITEM,
        &items.each_ref().map(String::as_str),
    );
    hold(
        &mut at,
        &SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
        &["'i1' AS cltr_mng_no, 'photo' AS sha256"],
    );
    hold(
        &mut at,
        &SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
        &[
            "'i1' AS cltr_mng_no, '[{\"sha256\": \"appraisal\"}, {\"apslEvlOrgNm\": \"none\"}]' AS apsl_evl_clg_list_json",
            // One entry, as the provider writes it.
            "'i3' AS cltr_mng_no, '{\"sha256\": \"only\"}' AS apsl_evl_clg_list_json",
            "'i2' AS cltr_mng_no, '[{\"cltrMngNo\": \"i1\"}, {\"cltrMngNo\": null}]' AS batc_bid_cltr_clg_list_json",
        ],
    );
    hold(
        &mut at,
        &SILVER_ONBID_ANNOUNCEMENT_DETAIL,
        &[
            "1 AS onbid_pbanc_no, 1 AS pbct_no, '[{\"sha256\": \"of two\"}]' AS atch_file_list_json",
            "3 AS onbid_pbanc_no, 3 AS pbct_no, '[{\"sha256\": \"of one\"}]' AS atch_file_list_json",
        ],
    );
    numbers(&mut at, &[(lot(DONG, 1), "'P-1'"), (lot(DONG, 2), "'P-2'")]);
    assert_eq!(
        closes(&stage, &at, &[item("i1")])?,
        [
            "i1: shares 1",
            "i1: parcel-public-auction/P-1",
            "i1: parcel-public-auction/P-2",
            "i1: appraisal",
            "i1: photo",
        ]
    );
    assert_eq!(
        closes(&stage, &at, &[item("i3")])?,
        ["i3: shares 0", "i3: of one", "i3: only"]
    );
    Ok(())
}

/// A sale lies on every lot one of its rows says, and an Onbid item also on those of the items it is sold with.
#[test]
fn a_sale_lies_on_every_lot_its_rows_say() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let mut at = empty(&stage)?;
    let lot = |number: i64| lot(DONG, number);
    let case = "'B' AS court_office_code, 'c1' AS case_no";
    let listed = [
        // The load found another lot than the court wrote, found none, and the court wrote none either.
        format!(
            "{case}, {} AS pnu, {} AS source_code_pnu_raw",
            lot(1),
            lot(9)
        ),
        format!("{case}, {} AS source_code_pnu_raw", lot(2)),
        format!("{case}, '99999' AS source_code_pnu_raw"),
    ];
    hold(
        &mut at,
        &SILVER_COURT_AUCTION_ITEM,
        &listed.each_ref().map(String::as_str),
    );
    hold(
        &mut at,
        &SILVER_COURT_AUCTION_SALE_RESULT,
        &[&format!("{case}, {} AS pnu", lot(3))],
    );
    let items = [
        format!("'i1' AS cltr_mng_no, {} AS ltno_pnu_raw", lot(1)),
        format!("'i2' AS cltr_mng_no, {} AS pnu", lot(2)),
    ];
    hold(
        &mut at,
        &SILVER_ONBID_REAL_ESTATE_ITEM,
        &items.each_ref().map(String::as_str),
    );
    hold(
        &mut at,
        &SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
        &["'i2' AS cltr_mng_no, '[{\"cltrMngNo\": \"i1\"}]' AS batc_bid_cltr_clg_list_json"],
    );
    let lots = |lane: &str| -> anyhow::Result<String> {
        let rows = stage.json_rows(&format!(
            "SELECT string_agg(concat_ws(' ', sale, pnu[13:15]), ', ' ORDER BY sale, pnu) AS lots FROM ({})",
            lots_sql(lane, &at)?
        ))?;
        rows.first().cloned().context("one row")
    };
    assert_eq!(lots(COURT)?, r#"{"lots":"B/c1 001, B/c1 002, B/c1 003"}"#);
    assert_eq!(lots(ONBID)?, r#"{"lots":"i1 001, i1 002, i2 002"}"#);
    assert!(lots("parcel").is_err());
    Ok(())
}
