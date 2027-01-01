//! What closing a sale closes, on invented sales of 2099.

use super::*;
use crate::{duckdb_parquet_stage::DuckDbParquetStage, intelligence_documents_stage::relation};

type Tables = HashMap<&'static str, String>;

/// Every table of the module by its contract, with no row.
fn empty(stage: &DuckDbParquetStage) -> anyhow::Result<Tables> {
    reads()?
        .into_iter()
        .chain([&SILVER_PUBLIC_CLOSING])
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

/// Two cases of court `B` on show, one of court `C` with the first one's number, and one of `B` only its result is of.
fn court_sales(at: &mut Tables) -> anyhow::Result<()> {
    hold(
        at,
        &SILVER_COURT_AUCTION_ITEM,
        &[
            "'B' AS court_office_code, '합성지방법원' AS court_name, 'c1' AS case_no, '2099타경1' AS user_case_no, \
             'Y' AS item_in_progress_yn, DATE '2099-01-08' AS sale_date",
            "'B' AS court_office_code, '합성지방법원' AS court_name, 'c2' AS case_no, '2099타경2' AS user_case_no, \
             'Y' AS item_in_progress_yn, DATE '2099-01-08' AS sale_date",
            "'C' AS court_office_code, '가상지방법원' AS court_name, 'c1' AS case_no, '2099타경1' AS user_case_no, \
             'Y' AS item_in_progress_yn, DATE '2099-01-08' AS sale_date",
        ],
    );
    hold(
        at,
        &SILVER_COURT_AUCTION_SALE_RESULT,
        &["'B' AS court_office_code, 'sold' AS case_no, '2098타경9' AS user_case_no"],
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
    let document = |place: &str, list: &str, court: &str, case: &str| {
        format!(
            "{place} AS place_id, '{{\"{list}\": [{{\"court_office_code\": \"{court}\", \"case_no\": \"{case}\"}}]}}' AS court_auction_json"
        )
    };
    let documents = [
        document("'P-1'", "rounds", "B", "c1"),
        document("'P-1'", "cases", "B", "c2"),
        document("'P-2'", "sale_results", "B", "c1"),
        document("'P-3'", "rounds", "C", "c1"),
        document("NULL", "items", "B", "c1"),
        // It was taken off since.
        "'P-2' AS place_id, 'removed' AS row_state".to_owned(),
    ];
    hold(at, gold(COURT)?, &documents.each_ref().map(String::as_str));
    Ok(())
}

/// A case is found by either name of its court and either number, and closes every place that ever held it and every file
/// but one another sale on show names.
#[test]
fn a_case_closes_its_places_and_its_own_files() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let mut at = empty(&stage)?;
    court_sales(&mut at)?;
    let alone = [
        "B/c1: shares 1",
        "B/c1: parcel-court-auction/P-1",
        "B/c1: parcel-court-auction/P-2",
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
            "B/c1: parcel-court-auction/P-1",
            "B/c1: parcel-court-auction/P-2",
            "B/c1: an older copy",
            "B/c1: both",
            "B/c1: once",
            "B/c1: own",
            "B/c1: paper",
            "B/c2: shares 0",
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

/// An item closes a place whose document only lists it among the items sold with another, and of its notice's files those
/// no other item is sold by.
#[test]
fn an_onbid_item_closes_its_places_and_its_own_files() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let mut at = empty(&stage)?;
    let sold_by = |number: &str, notice: i64| {
        format!(
            "'{number}' AS cltr_mng_no, {notice} AS onbid_pbanc_no, {notice} AS pbct_no, TIMESTAMP '2099-01-09 08:00:00' AS bid_ends_at"
        )
    };
    let items = [sold_by("i1", 1), sold_by("i2", 1), sold_by("i3", 3)];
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
    hold(
        &mut at,
        gold(ONBID)?,
        &[
            "'P-1' AS place_id, '{\"rounds\": [{\"cltr_mng_no\": \"i1\"}], \"items\": [{\"cltr_mng_no\": \"i1\"}]}' AS public_auction_json",
            "'P-2' AS place_id, '{\"rounds\": [{\"cltr_mng_no\": \"i2\"}], \"items\": [{\"cltr_mng_no\": \"i2\", \"detail\": \
               {\"batc_bid_cltr_clg_list\": [{\"cltr_mng_no\": \"i1\"}, {\"cltr_mng_no\": null}]}}]}' AS public_auction_json",
        ],
    );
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
    stage.connection().execute_batch(LOT_RULE)?;
    let mut at = empty(&stage)?;
    let lot = |number: i64| format!("'999991010010{number:03}0000'");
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

/// A Gold still holding a closed sale leaves out what was closed before it, and one holding none, everything.
#[test]
fn a_gold_leaves_out_the_closings_before_a_sale_it_holds() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let mut at = empty(&stage)?;
    court_sales(&mut at)?;
    let lane = ByPnuLane::named(COURT)?.context("the court lane")?;
    let documents = gold(COURT)?.table_name;
    let through = |at: &Tables| -> anyhow::Result<i64> {
        let closings = &at[SILVER_PUBLIC_CLOSING.table_name.as_str()];
        let sql = left_out_sql(lane, &at[documents.as_str()], closings).context("a sale lane")?;
        let rows = stage.json_rows(&sql)?;
        let row: serde_json::Value = serde_json::from_str(rows.first().context("one row")?)?;
        row["revision"].as_i64().context("a revision")
    };
    assert_eq!(through(&at)?, 0);
    let closing = |revision: i64, state: &str, case: &str| {
        format!(
            "{revision} AS revision, '{state}' AS row_state, 'case/B/{case}' AS subject, 'case' AS kind, \
             'B' AS court_office_code, '{case}' AS case_no"
        )
    };
    hold(
        &mut at,
        &SILVER_PUBLIC_CLOSING,
        &[
            "1 AS revision, 'closed' AS row_state, 'file/own' AS subject, 'file' AS kind, 'own' AS file_hash",
            &closing(3, "closed", "elsewhere"),
        ],
    );
    assert_eq!(through(&at)?, 3);
    hold(
        &mut at,
        &SILVER_PUBLIC_CLOSING,
        &[&closing(2, "closed", "c1")],
    );
    assert_eq!(through(&at)?, 1);
    hold(
        &mut at,
        &SILVER_PUBLIC_CLOSING,
        &[&closing(4, "removed", "c1")],
    );
    assert_eq!(through(&at)?, 4);
    assert!(left_out_sql(ByPnuLane::Parcel, "documents", "closings").is_none());
    Ok(())
}
