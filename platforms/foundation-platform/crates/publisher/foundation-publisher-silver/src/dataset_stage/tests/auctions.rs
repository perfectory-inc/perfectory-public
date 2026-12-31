//! The 공매 and 경매 folders on synthetic inputs (PNUs under `99999`, dates in 2099): what a document says, that it holds
//! the registry's fields, and that a place's rows meet whichever of its numbers they were written under.
//!
//! Every column of every input holds a value of its own, so a field read from another column shows.

use std::collections::BTreeSet;

use anyhow::Context;
use duckdb::Connection;
use foundation_shared_kernel::{decode_provider_html_text, entity_references};
use serde_json::{json, Value};

use super::{json_paths, registered_paths};
use crate::{
    dataset_stage::DatasetStage,
    duckdb_parquet_stage::open_engine,
    kind_versions_stage::{partial_for_test, read_for_test, KindVersionsStage, PLACES_SOURCE},
    place_door::{test_places, NUMBERS_SOURCE},
};

const EDITION: &str = "synthetic__parcel-209906";
const PNU: &str = "9999910100100010000";
const OTHER: &str = "9999910100100020000";
/// The number [`PNU`] stood under before.
const OLD: &str = "9999910100100030000";
/// A number no place has held.
const GONE: &str = "9999910100100040000";
/// The number [`OTHER`]'s place comes to stand under.
const MOVED: &str = "9999910100100060000";

/// What the documents leave out.
const CLOSED: &str = "silver.public_closing";

/// The columns the inputs are joined by: one value in every table.
const KEYS: [&str; 15] = [
    "appraisal_no",
    "case_no",
    "cltr_mng_no",
    "court_office_code",
    "item_seq",
    "object_seq",
    "onbid_pbanc_no",
    "pbanc_mng_no",
    "pbct_cdtn_no",
    "pbct_no",
    "property_seq",
    "round_seq",
    "source_snapshot_id",
    "user_case_no",
    "written_date",
];

struct Auction {
    folder: &'static str,
    section: &'static str,
    lane: &'static str,
    /// The prefix of its own inputs' names.
    inputs: &'static str,
    /// What the inputs hold beside one row each ([`fill`]).
    rows: &'static str,
}

impl Auction {
    fn stage(&self) -> anyhow::Result<&'static DatasetStage> {
        crate::dataset_folders::stage(self.folder)
    }
}

const PUBLIC: Auction = Auction {
    folder: "by-pnu/public-auction",
    section: "public_auction",
    lane: "parcel-public-auction",
    inputs: "silver.onbid_",
    rows: "\
INSERT INTO silver_onbid_real_estate_item SELECT base.* REPLACE (n AS pbct_cdtn_no, ends AS bid_ends_at, p AS pnu, raw AS ltno_pnu_raw) \
  FROM silver_onbid_real_estate_item base, (VALUES \
    (901, TIMESTAMPTZ '2098-02-01 00:00:00+00', NULL, '@old@'), \
    (902, NULL, '@pnu@', NULL), \
    (903, TIMESTAMPTZ '2099-02-01 00:00:00+00', '@gone@', NULL), \
    (904, TIMESTAMPTZ '2099-02-02 00:00:00+00', '@other@', NULL), \
    (905, TIMESTAMPTZ '2099-02-02 00:00:00+00', NULL, 'not a pnu')) more(n, ends, p, raw); \
INSERT INTO silver_onbid_real_estate_item SELECT base.* REPLACE (906 AS pbct_cdtn_no, 'removed' AS row_state) \
  FROM silver_onbid_real_estate_item base WHERE pbct_cdtn_no = 904; \
INSERT INTO silver_onbid_real_estate_item SELECT base.* REPLACE ('unknown' AS cltr_mng_no, i AS pbct_cdtn_no, \
    to_timestamp(4091904000 + i * 3600) AS bid_ends_at, NULL AS onbid_pbanc_no, \
    repeat('가', 90000) AS item_name) \
  FROM silver_onbid_real_estate_item base, range(910, 914) more(i) WHERE pbct_cdtn_no = 904; \
UPDATE silver_onbid_real_estate_item_photo SET media_kind = 'photo'; \
UPDATE silver_onbid_real_estate_item_detail SET apsl_evl_clg_list_json = \
  '[{\"apslEvlOrgNm\":\"first\",\"apslApprNm\":\"합성 평가사\",\"sha256\":\"paper-received\",\"media_format\":\"pdf\",\"size_bytes\":9},{\"apslEvlOrgNm\":\"second\",\"sha256\":\"paper-withheld\",\"media_format\":\"pdf\",\"size_bytes\":2},{\"apslEvlOrgNm\":\"third\",\"sha256\":\"paper-unchecked\",\"media_format\":\"pdf\",\"size_bytes\":3}]'; \
UPDATE silver_onbid_announcement_detail SET atch_file_list_json = \
  '[{\"btbdAtchFileNm\":\"1. 감정평가서(합성이름).pdf\",\"sha256\":\"paper-received\",\"media_format\":\"pdf\",\"size_bytes\":9},{\"btbdAtchFileNm\":\"공고문.pdf\",\"sha256\":\"paper-withheld\",\"media_format\":\"pdf\",\"size_bytes\":2},{\"btbdAtchFileNm\":\"합성이름.pdf\",\"sha256\":\"paper-unchecked\",\"media_format\":\"pdf\",\"size_bytes\":3}]'; \
INSERT INTO silver_onbid_real_estate_item_photo SELECT base.* REPLACE (kind AS media_kind, sha AS sha256, seq AS sequence, \
    CASE WHEN starts_with(sha, 'paper-') THEN 'pdf' ELSE 'jpg' END AS media_format, \
    to_timestamp(epoch_us(ingested_at_utc) // 1000000 + seq * 3600) AS ingested_at_utc) \
  FROM silver_onbid_real_estate_item_photo base, (SELECT sequence AS first FROM silver_onbid_real_estate_item_photo), LATERAL (VALUES \
    ('photo_original', 'b', first), ('map', 'c', first), ('map', 'd', NULL), ('appraisal', 'paper-received', 902), \
    ('appraisal', 'paper-withheld', 904), ('appraisal', 'paper-unchecked', 905), ('photo', 'f', 903), \
    ('photo', 'paper-photo', 906), ('photo_original', 'paper-original', 903), ('map', 'paper-map', 907), \
    ('announcement_attachment', 'attached-image', 908)) more(kind, sha, seq); \
INSERT INTO silver_onbid_item_bid_result SELECT base.* REPLACE (pbct_cdtn_no + 1 AS pbct_cdtn_no, NULL AS opened_at) \
  FROM silver_onbid_item_bid_result base; \
INSERT INTO silver_onbid_announcement_detail SELECT base.* REPLACE ('other revision' AS pbanc_mng_no, 'z' AS source_snapshot_id, \
    repeat('가', 20001) AS anncm_al_cont) FROM silver_onbid_announcement_detail base; \
UPDATE silver_onbid_announcement SET onbid_pbanc_nm = NULL;",
};

const COURT: Auction = Auction {
    folder: "by-pnu/court-auction",
    section: "court_auction",
    lane: "parcel-court-auction",
    inputs: "silver.court_auction_",
    rows: "\
UPDATE silver_court_auction_item SET item_in_progress_yn = 'Y'; \
UPDATE silver_court_auction_appraisal_report SET sha256 = 'paper-received'; \
INSERT INTO silver_court_auction_item SELECT base.* REPLACE (n AS item_seq, on_day AS sale_date, p AS pnu, raw AS source_code_pnu_raw, \
    listed AS item_in_progress_yn) \
  FROM silver_court_auction_item base, (VALUES \
    (901, DATE '2098-02-01', NULL, '@old@', 'Y'), \
    (902, NULL, '@pnu@', NULL, 'Y'), \
    (903, DATE '2099-02-01', '@gone@', NULL, 'Y'), \
    (904, DATE '2099-02-02', '@other@', NULL, 'Y'), \
    (905, DATE '2099-02-02', '@other@', NULL, 'N')) more(n, on_day, p, raw, listed); \
INSERT INTO silver_court_auction_item SELECT base.* REPLACE (906 AS item_seq, 'removed' AS row_state) \
  FROM silver_court_auction_item base WHERE item_seq = 904; \
INSERT INTO silver_court_auction_item SELECT base.* REPLACE ('unread' AS case_no, i AS item_seq, repeat('가', 80000) AS building_name) \
  FROM silver_court_auction_item base, range(910, 913) more(i) WHERE item_seq = 904; \
INSERT INTO silver_court_auction_sale_result SELECT base.* REPLACE (900 + i AS item_seq, \
    CASE WHEN i < 60 THEN DATE '2098-01-01' + CAST(i % 7 AS INTEGER) END AS sale_date, \
    CASE i WHEN 0 THEN '@old@' WHEN 1 THEN '@gone@' WHEN 2 THEN '@other@' ELSE '@pnu@' END AS pnu) \
  FROM silver_court_auction_sale_result base, range(61) more(i); \
INSERT INTO silver_court_auction_item_photo SELECT base.* REPLACE ('b' AS sha256, NULL AS sequence) FROM silver_court_auction_item_photo base; \
INSERT INTO silver_court_auction_item_photo SELECT base.* REPLACE ('paper-photo' AS sha256, 'pdf' AS media_format) \
  FROM silver_court_auction_item_photo base WHERE sha256 = 'b'; \
INSERT INTO silver_court_auction_item_schedule SELECT base.* REPLACE (901 AS schedule_seq, 'no such code' AS result_code) \
  FROM silver_court_auction_item_schedule base; \
INSERT INTO silver_court_auction_item_schedule SELECT base.* REPLACE ('earlier' AS source_snapshot_id, 'an older read' AS schedule_place) \
  FROM silver_court_auction_item_schedule base; \
INSERT INTO silver_court_auction_case_party SELECT base.* REPLACE (n AS party_seq, coalesce(kind, party_kind_name) AS party_kind_name) \
  FROM silver_court_auction_case_party base, (VALUES (901, 'another'), (902, NULL)) more(n, kind); \
INSERT INTO silver_court_auction_survey SELECT base.* REPLACE (0 AS round_seq, 'an earlier round' AS lease_text) FROM silver_court_auction_survey base; \
INSERT INTO silver_court_auction_appraisal SELECT base.* REPLACE (0 AS round_seq, 'an earlier round' AS opinion) FROM silver_court_auction_appraisal base; \
UPDATE silver_court_auction_sale_notice_item SET list = 'correction'; \
INSERT INTO silver_court_auction_sale_notice_item SELECT base.* REPLACE (which AS list, 901 AS list_seq, p AS property_seq) \
  FROM silver_court_auction_sale_notice_item base, (SELECT property_seq AS seq FROM silver_court_auction_sale_notice_item), \
    LATERAL (VALUES ('cancellation', seq), ('sale', seq), ('correction', NULL)) more(which, p);",
};

/// A value for `column` of `table`, as SQL: its name's, so two columns hold two values.
fn value(table: &str, column: &str, kind: &str) -> String {
    let named = if KEYS.contains(&column) {
        column.to_owned()
    } else {
        format!("{table}.{column}")
    };
    let number = named.bytes().map(u32::from).sum::<u32>() % 800 + 1;
    match (column, kind) {
        ("row_state", _) => "NULL".to_owned(),
        ("pnu", _) => format!("'{PNU}'"),
        (list, "string") if list.ends_with("_json") => "'[{}]'".to_owned(),
        (_, "long" | "int") => number.to_string(),
        (_, "double") => format!("{number}.5"),
        (_, "date") => format!("DATE '2099-01-01' + {number}"),
        // The linked DuckDB has no ICU, which adding an interval to a TIMESTAMPTZ needs.
        (_, "timestamp") => format!("to_timestamp(4070908800 + {number} * 3600)"),
        _ => format!("'{named}'"),
    }
}

/// Every table `auction` reads of its own source, each with one row on [`PNU`], the checks of its papers, and nothing
/// closed.
fn fill(connection: &Connection, auction: &Auction) -> anyhow::Result<()> {
    let papers = lakehouse_domain::SILVER_MEDIA_PAPER_CHECK.table_name;
    for table in auction.stage()?.inputs() {
        if !table.starts_with(auction.inputs) && table != papers.as_str() && table != CLOSED {
            continue;
        }
        let columns = crate::dataset_stage::contract(table)?
            .columns
            .iter()
            .map(|column| {
                let kind = match column.logical_type {
                    "long" => "BIGINT",
                    "int" => "INTEGER",
                    "double" => "DOUBLE",
                    "date" => "DATE",
                    "timestamp" => "TIMESTAMPTZ",
                    _ => "VARCHAR",
                };
                format!(
                    "CAST({} AS {kind}) AS {}",
                    value(table, column.name, column.logical_type),
                    column.name
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {} AS SELECT {columns};",
            table.replace('.', "_")
        ))?;
    }
    connection.execute_batch("DELETE FROM silver_public_closing;")?;
    Ok(())
}

/// The site's name of the code each column a contract names holds here.
fn name_codes(connection: &Connection) -> anyhow::Result<()> {
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../../../datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json"
    ))?;
    connection.execute_batch("DELETE FROM silver_court_auction_code;")?;
    for group in contract["common_codes"]["groups"]
        .as_array()
        .context("the contract lists the code groups")?
    {
        let text = |field: &str| group[field].as_str();
        let system = text("system").context("a group's system")?;
        for column in group["names"].as_array().into_iter().flatten() {
            let column = column.as_str().context("a column's name")?;
            connection.execute(
                "INSERT INTO silver_court_auction_code (system_code, owner_code, group_code, code, name, \
                   source_snapshot_id) VALUES (?, ?, ?, ?, 'the name of ' || ?, 'source_snapshot_id')",
                duckdb::params![
                    system,
                    text("owner").unwrap_or(system),
                    text("group").context("a group's name")?,
                    column,
                    column
                ],
            )?;
        }
    }
    Ok(())
}

/// The two places: [`PNU`], once [`OLD`], and the other parcel under `other`, its current number first.
fn stand(connection: &Connection, other: &[&str]) -> anyhow::Result<()> {
    connection.execute_batch(&test_places(&[
        ("P-1", "9999910100", &[PNU, OLD]),
        ("P-2", "9999910100", other),
    ]))?;
    Ok(())
}

/// The inputs of `auction`: one row each ([`fill`]), its own `rows`, and what the checks say of its papers.
fn setup(connection: &Connection, auction: &Auction) -> anyhow::Result<()> {
    fill(connection, auction)?;
    connection.execute_batch(
        "UPDATE silver_media_paper_check SET sha256 = 'paper-received', shown_sha256 = 'paper-shown', shown_size_bytes = 1; \
         INSERT INTO silver_media_paper_check SELECT base.* REPLACE ('paper-withheld' AS sha256, NULL AS shown_sha256, NULL AS shown_size_bytes) \
           FROM silver_media_paper_check base;",
    )?;
    connection.execute_batch(
        &auction
            .rows
            .replace("@pnu@", PNU)
            .replace("@old@", OLD)
            .replace("@other@", OTHER)
            .replace("@gone@", GONE),
    )?;
    if auction.section == COURT.section {
        name_codes(connection)?;
    }
    Ok(())
}

type Row = (String, String, Option<String>, String);

fn built(connection: &Connection, auction: &Auction) -> anyhow::Result<Vec<Row>> {
    Ok(connection
        .prepare(&format!(
            "SELECT pnu, {}_json, place_id, row_digest FROM built ORDER BY pnu",
            auction.section
        ))?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?)
}

/// Every document the folder builds of the inputs of `auction` once `change` is made to them.
fn documents(auction: &Auction, change: &str) -> anyhow::Result<Vec<Row>> {
    let connection = open_engine(None, None)?;
    stand(&connection, &[OTHER])?;
    setup(&connection, auction)?;
    connection.execute_batch(change)?;
    let stage = auction.stage()?;
    read_for_test(stage, &connection, EDITION, "")?;
    stage.build(
        &connection,
        true,
        "999990000000000001",
        "2099-01-01T00:00:00Z",
    )?;
    crate::kind_versions_stage::ensure_no_commit_tables(&connection)?;
    built(&connection, auction)
}

/// The documents of the two places after `change`, each shown under its place's number.
fn said(auction: &Auction, change: &str) -> anyhow::Result<[Value; 2]> {
    let rows = documents(auction, change)?;
    let [(PNU, own, Some("P-1")), (OTHER, other, Some("P-2"))] = rows
        .iter()
        .map(|(pnu, document, place, _)| (pnu.as_str(), document, place.as_deref()))
        .collect::<Vec<_>>()[..]
    else {
        anyhow::bail!("one document of each place, under its number: {rows:?}");
    };
    Ok([serde_json::from_str(own)?, serde_json::from_str(other)?])
}

/// How many places the folder's one check of `built` refuses.
fn refused(auction: &Auction, connection: &Connection) -> anyhow::Result<i64> {
    let checks = auction.stage()?.result_checks();
    let [check] = checks.as_slice() else {
        anyhow::bail!("the documents are held to their steps' places: {checks:?}");
    };
    assert!(check.blocking);
    Ok(connection.query_row(&check.sql, [], |row| row.get(0))?)
}

/// `field` of each entry of `list`.
fn each(list: &Value, field: &str) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry[field].clone())
        .collect()
}

/// The rounds soonest-closing first, the one whose bidding ended with them, each item and announcement once: of the
/// place, whichever of its numbers Onbid wrote.
#[test]
fn a_public_auction_document_says_what_onbid_lists() -> anyhow::Result<()> {
    let [own, other] = said(
        &PUBLIC,
        "INSERT INTO silver_onbid_real_estate_item_photo SELECT base.* REPLACE ('older' AS sha256, \
           to_timestamp(0) AS ingested_at_utc) FROM silver_onbid_real_estate_item_photo base \
           WHERE media_kind = 'photo_original' AND media_format = 'jpg'; \
         UPDATE silver_onbid_real_estate_item_detail SET leas_inf_list_json = NULL, \
           sqms_list_json = '[{\"clandCont\":\"대\",\"sqmsCont\":100}]', paps_inf_json = '{\"dlgtOrgNm\":\"기관\"}';",
    )?;
    let rounds = &own["rounds"];
    // The first is written under the number the parcel stood under before.
    let ends = each(rounds, "bid_ends_at");
    assert_eq!((ends.len(), &ends[0]), (2, &json!("2098-02-01T00:00:00Z")));
    assert_eq!(rounds[0]["pbct_cdtn_no"], 901);
    assert_eq!(
        rounds[1]["usg_lcls_ctgr_name"],
        "silver.onbid_real_estate_item.cltr_usg_lcls_ctgr_nm"
    );
    // The item its two rounds name, once, with its photos by kind, the one with an original with its latest.
    let items = &own["items"];
    assert_eq!(each(items, "cltr_mng_no"), ["cltr_mng_no"]);
    let photo = "silver.onbid_real_estate_item_photo.sha256";
    let photos = &items[0]["photos"];
    assert_eq!(each(photos, "sha256"), ["paper-shown", photo, "f"]);
    let originals = each(photos, "original");
    assert_eq!(originals[1]["sha256"], "b");
    assert!(originals[0].is_null() && originals[2].is_null());
    assert_eq!(each(&items[0]["media"], "sha256"), ["d", "c"]);
    assert_eq!(
        each(&items[0]["history"], "opened_at"),
        [Value::Null, json!("2099-01-30T15:00:00Z")]
    );
    let detail = &items[0]["detail"];
    // A number the provider wrote is text, an object it wrote for a list is a list of one, and none is an empty one.
    assert_eq!(detail["sqms_list"][0]["cland_cont"], "대");
    assert_eq!(detail["sqms_list"][0]["sqms_cont"], "100");
    assert_eq!(each(&detail["paps_inf"], "dlgt_org_nm"), ["기관"]);
    assert_eq!(detail["leas_inf_list"], json!([]));
    assert_eq!(own["announcements"].as_array().map(Vec::len), Some(1));
    assert_eq!(own["source_datasets"].as_array().map(Vec::len), Some(7));
    // Neither what has no end nor what Onbid took off; however long the rest are, none is left out, and an item never read
    // has no detail.
    assert_eq!(
        each(&other["rounds"], "pbct_cdtn_no"),
        [904, 910, 911, 912, 913]
    );
    let unread = &other["items"][1];
    assert_eq!(
        (&unread["cltr_mng_no"], &unread["detail"]),
        (&json!("unknown"), &Value::Null)
    );
    assert_eq!(
        (&unread["media"], &unread["history"]),
        (&json!([]), &json!([]))
    );
    Ok(())
}

/// An announcement has a detail a revision: the one the list names, else the one received last.
#[test]
fn an_announcement_has_the_detail_of_its_named_revision() -> anyhow::Result<()> {
    let announcement = |change: &str| -> anyhow::Result<(Value, Value, usize)> {
        let [own, _] = said(&PUBLIC, change)?;
        assert_eq!(own["announcements"].as_array().map(Vec::len), Some(1));
        let of = &own["announcements"][0];
        Ok((
            of["anncm_al_cont"].clone(),
            of["anncm_al_cont_omitted"].clone(),
            each(&of["atch_file_list"], "paper_kind").len(),
        ))
    };
    let named = json!("silver.onbid_announcement_detail.anncm_al_cont");
    assert_eq!(announcement("")?, (named, json!(false), 3));
    // The last one's text is past the limit: left out, and said to be.
    assert_eq!(
        announcement("UPDATE silver_onbid_announcement SET pbanc_mng_no = NULL;")?,
        (Value::Null, json!(true), 3)
    );
    assert_eq!(
        announcement("DELETE FROM silver_onbid_announcement_detail;")?,
        (Value::Null, json!(false), 0)
    );
    Ok(())
}

/// What is on sale soonest first, each item and case once, and the newest sale results: of the place, whichever of its
/// numbers the site wrote.
#[test]
fn a_court_auction_document_says_what_the_site_lists() -> anyhow::Result<()> {
    let [own, other] = said(&COURT, "")?;
    let rounds = &own["rounds"];
    // The first is written under the number the parcel stood under before.
    let days = each(rounds, "sale_date");
    assert_eq!((days.len(), &days[0]), (2, &json!("2098-02-01")));
    assert_eq!(rounds[0]["item_seq"], 901);
    // Both rounds are of one item of one case: each is said once.
    let (items, cases) = (&own["items"], &own["cases"]);
    assert_eq!(
        (each(items, "case_no"), each(cases, "case_no")),
        (vec![json!("case_no")], vec![json!("case_no")])
    );
    assert_eq!(items[0]["property_seq"], rounds[0]["property_seq"]);
    let (item, case) = (&items[0], &cases[0]);
    let photos = &case["photos"];
    let photo = "silver.court_auction_item_photo.sha256";
    assert_eq!(each(photos, "sha256"), ["b", photo]);
    assert_eq!(each(photos, "media_kind"), ["photo", "photo"]);
    // A code with the site's name for it, or none.
    let usage = "silver.court_auction_item.item_usage_code";
    assert_eq!(item["spec"]["item_usage_code"], usage);
    assert_eq!(
        item["spec"]["item_usage_name"],
        format!("the name of {usage}")
    );
    let results = each(&item["schedule"], "result_name");
    let result = "the name of silver.court_auction_item_schedule.result_code";
    assert_eq!(results.iter().filter(|name| **name == result).count(), 1);
    // The newest survey and appraisal; the notice's corrections and cancellations, not its own listing.
    let of = |table: &str| json!(format!("silver.court_auction_{table}"));
    assert_eq!(case["survey"]["lease_text"], of("survey.lease_text"));
    assert_eq!(case["appraisal"]["opinion"], of("appraisal.opinion"));
    assert_eq!(
        each(&item["notice_changes"], "list"),
        ["cancellation", "correction"]
    );
    // The newest fifty, with how many there are.
    let sales = each(&own["sale_results"], "sale_date");
    assert_eq!(own["sale_result_total"], 60);
    assert_eq!((sales.len(), &sales[1]), (50, &json!("2098-01-07")));
    assert_eq!(own["source_datasets"], json!(["courtauction.go.kr"]));
    // Neither what is not in progress nor what the site took off; however long the rest are, none is left out, and an item
    // or a case never read says so.
    assert_eq!(each(&other["rounds"], "item_seq"), [904, 910, 911, 912]);
    assert_eq!(each(&other["cases"], "case_no"), ["case_no", "unread"]);
    assert_eq!(
        (&other["items"][1]["spec"], &other["cases"][1]["case"]),
        (&Value::Null, &Value::Null)
    );
    Ok(())
}

/// The 물건상세 is asked again only when its 명세서 changes: the days held since are the 사건상세's, each at the price it was to be
/// held at, and the coming one is the list's.
#[test]
fn a_court_auction_document_follows_the_sale_days() -> anyhow::Result<()> {
    // The 물건상세 was read before the sale of 02-10, whose decision was to be on 02-17.
    let read = "UPDATE silver_court_auction_item_spec SET sale_decision_date = DATE '2099-02-17'; \
        UPDATE silver_court_auction_item_schedule SET schedule_kind_code = '01', \
          schedule_date = CASE schedule_seq WHEN 901 THEN DATE '2099-02-10' ELSE DATE '2099-01-10' END, \
          result_code = CASE schedule_seq WHEN 901 THEN NULL ELSE '002' END, \
          minimum_bid_price_krw = CASE schedule_seq WHEN 901 THEN 80 ELSE 100 END;";
    let listed = |sale: &str, decision: &str, price: u8| {
        format!(
            "UPDATE silver_court_auction_item SET sale_date = DATE '{sale}', sale_decision_date = DATE '{decision}', \
               minimum_bid_price_krw = {price} WHERE sale_date IS NOT NULL;"
        )
    };
    let told = |days: &str| {
        format!(
            "INSERT INTO silver_court_auction_case_schedule SELECT base.* REPLACE (which AS list, day AS schedule_date, \
               '01' AS schedule_kind_code, result AS result_code, price AS minimum_bid_price_krw, rate AS deposit_rate_percent) \
             FROM silver_court_auction_case_schedule base, (VALUES {days}) more(which, day, result, price, rate);"
        )
    };
    let coming = "('coming', DATE '2099-02-10', NULL, 80, 10)";
    let held = "('held', DATE '2099-02-10', '002', NULL, NULL)";
    let next = "('coming', DATE '2099-03-10', NULL, 64, 20)";
    let (first, second) = (("2099-01-10", "01", json!("002"), json!(100)), "2099-02-10");
    let none = || Value::Null;
    for (list, days, schedule, rate, decision_place) in [
        // Read for this very sale.
        (
            listed(second, "2099-02-17", 80),
            coming.to_owned(),
            vec![
                (second, "01", none(), json!(80)),
                ("2099-02-17", "02", none(), none()),
            ],
            10,
            json!("silver.court_auction_item_spec.sale_decision_place"),
        ),
        // Held, and no new day yet.
        (
            listed(second, "2099-02-17", 80),
            format!("{coming}, {held}"),
            vec![(second, "01", json!("002"), json!(80))],
            10,
            json!("silver.court_auction_item_spec.sale_decision_place"),
        ),
        // The next day is known.
        (
            listed("2099-03-10", "2099-03-17", 64),
            format!("{coming}, {held}, {next}"),
            vec![
                (second, "01", json!("002"), json!(80)),
                ("2099-03-10", "01", none(), json!(64)),
                ("2099-03-17", "02", none(), none()),
            ],
            20,
            none(),
        ),
        // The court moved the day: nothing was held on the old one.
        (
            listed("2099-03-10", "2099-03-17", 80),
            format!("{coming}, {next}"),
            vec![
                ("2099-03-10", "01", none(), json!(80)),
                ("2099-03-17", "02", none(), none()),
            ],
            20,
            none(),
        ),
    ] {
        let [own, _] = said(&COURT, &format!("{read}{list}{}", told(&days)))?;
        let item = &own["items"][0];
        let found: Vec<_> = item["schedule"]
            .as_array()
            .context("the schedule")?
            .iter()
            .map(|day| {
                [
                    "schedule_date",
                    "schedule_kind_code",
                    "result_code",
                    "minimum_bid_price_krw",
                ]
                .map(|field| day[field].clone())
            })
            .collect();
        let expected: Vec<_> = std::iter::once(first.clone())
            .chain(schedule)
            .map(|(day, kind, result, price)| [json!(day), json!(kind), result, price])
            .collect();
        assert_eq!(found, expected, "{days}");
        // The price the listing is shown at is the newest sale's, not that of one held before it.
        let sale = found.iter().rfind(|day| day[1] == "01").context("a sale")?;
        assert_eq!(own["rounds"][0]["minimum_bid_price_krw"], sale[3], "{days}");
        assert_eq!(item["spec"]["deposit_rate_percent"], rate, "{days}");
        assert_eq!(
            item["spec"]["sale_decision_place"], decision_place,
            "{days}"
        );
        assert_eq!(
            item["spec"]["sale_decision_date"],
            own["rounds"][0]["sale_decision_date"]
        );
    }
    Ok(())
}

/// A paper is named by the file it is shown as. One the checks withhold, or have not read, keeps its name, its format and its
/// place in its list and loses its file.
#[test]
fn a_document_names_the_files_of_the_shown_papers_only() -> anyhow::Result<()> {
    let text = &documents(&PUBLIC, "")?[0].1;
    let files = ["shown", "withheld", "unchecked"].map(|paper| format!("paper-{paper}"));
    let named = files.each_ref().map(|file| text.contains(file.as_str()));
    assert_eq!(named, [true, false, false]);
    // A PDF is a paper whatever list it came in, and a file of a paper list is one whatever its format.
    for file in [
        "paper-received",
        "paper-photo",
        "paper-original",
        "paper-map",
        "attached-image",
        // The provider names a file as it likes, a person's name included.
        "합성이름",
    ] {
        assert!(!text.contains(file), "{file}");
    }
    let document: Value = serde_json::from_str(text)?;
    assert!(each(&document["items"][0]["photos"], "sha256").contains(&"paper-shown".into()));
    for (list, name, said) in [
        (
            &document["items"][0]["detail"]["apsl_evl_clg_list"],
            "apsl_evl_org_nm",
            ["first", "second", "third"].map(Value::from),
        ),
        (
            &document["announcements"][0]["atch_file_list"],
            "paper_kind",
            ["appraisal".into(), "notice".into(), Value::Null],
        ),
    ] {
        assert_eq!(each(list, name), said);
        for (key, shown) in [("sha256", "paper-shown"), ("size_bytes", "1")] {
            assert_eq!(each(list, key), [shown.into(), Value::Null, Value::Null]);
        }
        assert_eq!(each(list, "media_format"), ["pdf", "pdf", "pdf"]);
    }
    let appraisers = each(
        &document["items"][0]["detail"]["apsl_evl_clg_list"],
        "apsl_appr_nm",
    );
    assert_eq!(appraisers, ["합성 평가사".into(), Value::Null, Value::Null]);
    for (change, shown) in [
        ("", true),
        (
            "UPDATE silver_media_paper_check SET shown_sha256 = NULL;",
            false,
        ),
        ("DELETE FROM silver_media_paper_check;", false),
    ] {
        let text = &documents(&COURT, change)?[0].1;
        assert_eq!(text.contains("paper-shown"), shown, "{change}");
        assert!(!text.contains("paper-photo"));
        assert!(!text.contains("paper-received"));
        let document: Value = serde_json::from_str(text)?;
        let appraisal = &document["cases"][0]["appraisal"];
        assert!(appraisal["opinion"].is_string());
        assert_eq!(appraisal["report"].is_object(), shown);
    }
    Ok(())
}

/// A file the front serves nobody is named by no document, be it the file a paper is shown as or a photo.
#[test]
fn a_document_names_no_file_the_front_serves_nobody() -> anyhow::Result<()> {
    for (auction, photos) in [
        (&COURT, "silver_court_auction_item_photo"),
        (&PUBLIC, "silver_onbid_real_estate_item_photo"),
    ] {
        // The front's list keeps 64 nines for tests.
        for (file, named) in [("8".repeat(64), true), ("9".repeat(64), false)] {
            for change in [
                format!("UPDATE silver_media_paper_check SET shown_sha256 = '{file}' WHERE sha256 = 'paper-received';"),
                format!("UPDATE {photos} SET sha256 = '{file}' WHERE sha256 = 'b';"),
            ] {
                let text = &documents(auction, &change)?[0].1;
                assert_eq!(text.contains(&file), named, "{} {change}", auction.lane);
            }
        }
    }
    Ok(())
}

/// One row of [`CLOSED`]: `thing`, closed in `revision` or, `removed`, opened again.
fn closing(revision: i64, state: &str, thing: &str) -> String {
    format!(
        "INSERT INTO silver_public_closing BY NAME \
           SELECT {revision} AS revision, '{state}' AS row_state, 'one' AS subject, {thing};"
    )
}

/// The sale both places have, and the one the second alone has beside it.
const SALES: [(&Auction, [&str; 2]); 2] = [
    (
        &COURT,
        [
            "'case' AS kind, 'court_office_code' AS court_office_code, 'case_no' AS case_no",
            "'case' AS kind, 'court_office_code' AS court_office_code, 'unread' AS case_no",
        ],
    ),
    (
        &PUBLIC,
        [
            "'case' AS kind, 'cltr_mng_no' AS cltr_mng_no",
            "'case' AS kind, 'unknown' AS cltr_mng_no",
        ],
    ),
];

/// A sale closed now is in no document, its results and its line among the items sold with another included, and neither is
/// a file closed now. What was opened again, or is another court's case of the same number, is as it was.
#[test]
fn a_document_leaves_out_what_is_closed() -> anyhow::Result<()> {
    for (auction, [sale, _]) in SALES {
        let (list, number, left) = if auction.section == COURT.section {
            ("cases", "case_no", "unread")
        } else {
            ("items", "cltr_mng_no", "unknown")
        };
        let all = documents(auction, "")?;
        let closed = closing(1, "closed", sale);
        let rows = documents(auction, &closed)?;
        let [(OTHER, text)] = rows
            .iter()
            .map(|(pnu, text, ..)| (pnu.as_str(), text))
            .collect::<Vec<_>>()[..]
        else {
            anyhow::bail!("the place of the closed sale alone has no document: {rows:?}");
        };
        assert!(!text.contains(&format!("\"{number}\":\"{number}\"")));
        let document: Value = serde_json::from_str(text)?;
        assert_eq!(each(&document[list], number), [left]);
        let opened = closed + &closing(2, "removed", sale);
        assert_eq!(documents(auction, &opened)?, all);
        for file in ["b", "paper-shown"] {
            let thing = format!("'file' AS kind, '{file}' AS file_hash");
            let rows = documents(auction, &closing(1, "closed", &thing))?;
            let named = [&all, &rows].map(|rows| rows[0].1.contains(&format!("\"{file}\"")));
            assert_eq!(named, [true, false], "{} {file}", auction.lane);
        }
    }
    let elsewhere = SALES[0].1[0].replace("'court_office_code'", "'another court'");
    assert_eq!(
        documents(&COURT, &closing(1, "closed", &elsewhere))?,
        documents(&COURT, "")?
    );
    let sold_together =
        "UPDATE silver_onbid_real_estate_item_detail SET batc_bid_cltr_clg_list_json = \
        '[{\"cltrMngNo\":\"unknown\"},{\"cltrMngNo\":\"other\"},{}]';";
    let listed = |change: &str| -> anyhow::Result<Vec<Value>> {
        let [own, _] = said(&PUBLIC, &format!("{sold_together}{change}"))?;
        let detail = &own["items"][0]["detail"];
        Ok(each(&detail["batc_bid_cltr_clg_list"], "cltr_mng_no"))
    };
    assert_eq!(listed("")?, [json!("unknown"), json!("other"), Value::Null]);
    assert_eq!(
        listed(&closing(1, "closed", SALES[1].1[1]))?,
        [json!("other"), Value::Null]
    );
    Ok(())
}

/// Only what is closed moves: the places of the sale alone are built again, one with nothing else to no document, and the run
/// is held to that.
#[test]
fn a_closing_builds_the_documents_of_its_places_again() -> anyhow::Result<()> {
    for (auction, sales) in SALES {
        for (sale, places) in sales.into_iter().zip([2, 1]) {
            let folder = auction.stage()?;
            let closed = closing(1, "closed", sale);
            let connection = open_engine(None, None)?;
            setup(&connection, auction)?;
            stand(&connection, &[OTHER])?;
            let (_, targets) = partial_for_test(
                folder,
                &connection,
                EDITION,
                &[CLOSED],
                &|| Ok(connection.execute_batch("DELETE FROM silver_public_closing;")?),
                &|| Ok(connection.execute_batch(&closed)?),
            )?;
            assert_eq!(targets, places, "{} {sale}", auction.lane);
            folder.build(
                &connection,
                false,
                "999990000000000002",
                "2099-01-02T00:00:00Z",
            )?;
            let rows = built(&connection, auction)?;
            let whole = documents(auction, &closed)?;
            assert_eq!(rows.len(), 1, "{} {sale}", auction.lane);
            assert_eq!(
                rows.last().map(|row| &row.1),
                whole.last().map(|row| &row.1)
            );
            assert_eq!(refused(auction, &connection)?, 0);
        }
    }
    Ok(())
}

/// People are named as the source writes them. A date or a long number in a name's own field is the person's, and loses its
/// digits where a text would keep it.
#[test]
fn a_document_names_the_people_its_source_names() -> anyhow::Result<()> {
    let [own, _] = said(
        &COURT,
        "UPDATE silver_court_auction_case_party SET party_name = \
           CASE party_seq WHEN 901 THEN NULL WHEN 902 THEN '주식회사 합성21' ELSE '홍길동(1999.09.09)' END; \
         UPDATE silver_court_auction_survey_tenant SET tenant_name = '홍○○ 990909-9'; \
         UPDATE silver_court_auction_appraisal SET appraiser_name = '합성 평가사';",
    )?;
    let case = &own["cases"][0];
    assert_eq!(
        case["parties"],
        json!([
            {
                "count": 2,
                "kind_name": "silver.court_auction_case_party.party_kind_name",
                "names": ["홍길동(○○○○○○)", "주식회사 합성21"]
            },
            {"count": 1, "kind_name": "another", "names": []}
        ])
    );
    assert_eq!(each(&case["survey"]["tenants"], "name"), ["홍○○ ○○○○○○"]);
    assert_eq!(case["appraisal"]["appraiser_name"], "합성 평가사");
    let [own, _] = said(
        &PUBLIC,
        "UPDATE silver_onbid_real_estate_item_detail SET \
           leas_inf_list_json = '[{\"cltrInprNm\":\"홍길동 99년 9월 9일\"},{\"cltrInprNm\":\" \"}]', \
           rgst_prmr_inf_list_json = '[{\"cltrInprNm\":\"합성은행\"}]', \
           dtbt_rqr_mtrs_list_json = '[{\"acpmPrptBondDclFlnm\":\"합성세무서\"}]', \
           ocpy_rel_list_json = '[{\"acpmPrptOcpyIrpsFlnm\":\"홍길순(99년생)\"}]';",
    )?;
    let detail = &own["items"][0]["detail"];
    for (list, field, names) in [
        (
            "leas_inf_list",
            "cltr_inpr_nm",
            vec![json!("홍길동 ○○○○○○일"), Value::Null],
        ),
        (
            "rgst_prmr_inf_list",
            "cltr_inpr_nm",
            vec![json!("합성은행")],
        ),
        (
            "dtbt_rqr_mtrs_list",
            "acpm_prpt_bond_dcl_flnm",
            vec![json!("합성세무서")],
        ),
        (
            "ocpy_rel_list",
            "acpm_prpt_ocpy_irps_flnm",
            vec![json!("홍길순(○○○○○○)")],
        ),
    ] {
        assert_eq!(each(&detail[list], field), names, "{list}");
    }
    Ok(())
}

/// The two documents show `lines` of what a site wrote, each with what is shown of it: nothing, when all of it is.
fn shows(lines: &[(&str, &str)]) -> anyhow::Result<()> {
    let written = lines.iter().map(|(said, _)| *said).collect::<Vec<_>>();
    let shown = lines
        .iter()
        .map(|(said, shown)| if shown.is_empty() { *said } else { *shown })
        .collect::<Vec<_>>();
    for (auction, change, at) in [
        (
            &COURT,
            "UPDATE silver_court_auction_survey SET possession_summary",
            "/cases/0/survey/possession_summary",
        ),
        (
            &PUBLIC,
            "UPDATE silver_onbid_announcement_detail SET anncm_al_cont",
            "/announcements/0/anncm_al_cont",
        ),
    ] {
        let [own, _] = said(auction, &format!("{change} = '{}';", written.join("\n")))?;
        assert_eq!(
            own.pointer(at),
            Some(&json!(shown.join("\n"))),
            "{}",
            auction.lane
        );
    }
    Ok(())
}

/// A person's numbers in what a site wrote lose their digits. A day, another number, an office's telephone and the digest of a
/// file stay.
#[test]
fn a_document_hides_the_numbers_of_a_person() -> anyhow::Result<()> {
    let digest = format!("01099999999{}01099999999", "a".repeat(42));
    shows(&[
        ("주민번호 999999-9******", "주민번호 ○○○○○○-○******"),
        ("홍길동(999999-9999999)", "홍길동(○○○○○○-○○○○○○○)"),
        (
            "홍길동(990909), 홍**(990909,여)",
            "홍길동(○○○○○○), 홍**(○○○○○○,여)",
        ),
        (
            "홍길동(99년생,여)과 1999. 9. 9.생",
            "홍길동(○○년생,여)과 ○○○○. ○. ○.생",
        ),
        (
            "010-9999-9999,010 9999 ****로 통화",
            "○○○-○○○○-○○○○,○○○ ○○○○ ****로 통화",
        ),
        // A number right after another, one character between them.
        (
            "홍길순(990908,010-9999-9998)",
            "홍길순(○○○○○○,○○○-○○○○-○○○○)",
        ),
        ("전입일 1999. 9. 9., 설정등기(1999.09.09.)", ""),
        ("매각기일(200909), 과수목(20년생) 9주", ""),
        ("문의 02-9999-9999, 사업자 999-99-99999", ""),
        ("사건 2099타경999999, 비율 0.01099999999", ""),
        (digest.as_str(), ""),
    ])
}

/// The home written after a person's name is left out, down to its floor and its unit. The name, what goes on after the home and
/// an address that follows no name, as where a lot stands, stay.
#[test]
fn a_document_leaves_out_the_home_of_a_person() -> anyhow::Result<()> {
    shows(&[
        (
            "임차인 홍길동 서울특별시 합성구 합성로 99, 101동 202호(합성동, 합성아파트) 보증금 9,000원",
            "임차인 홍길동 (주소 생략) 보증금 9,000원",
        ),
        (
            "채무자 홍길순 합성시 합성읍 합성리 산 99-9 합성주택 제1층 제101호",
            "채무자 홍길순 (주소 생략)",
        ),
        // The line after the name holds it.
        ("점유자 홍길동", ""),
        (
            "주소: 합성군 합성면 합성길 99에 거주",
            "주소: (주소 생략)에 거주",
        ),
        ("물건 소재지 서울특별시 합성구 합성로 99, 101동 202호", ""),
        ("임차인 홍길순이 합성시 합성동을 점유", ""),
    ])
}

/// A source writes some texts in HTML and escapes others, once or twice: a document holds the words, a line where the
/// markup ends one.
#[test]
fn a_document_holds_the_words_of_a_text_written_in_html() -> anyhow::Result<()> {
    let html = "<div class=\"x\"><p>합성<span style=\"y\">공고</span>&nbsp;글<BR/>다음 줄</br>&lt;제시외 건물&gt;</p>\
                <table><tr><td>가</td><td>나</td></tr></table></div>";
    let words = "합성공고 글\n다음 줄\n<제시외 건물>\n가 나";
    let escaped =
        "&amp;lt;제시외 건물&amp;gt; <기타> <A동> 1 < 2 & 3, R&D; &nope; &#10112;&#55296;";
    let read = "<제시외 건물> <기타> <A동> 1 < 2 & 3, R&D; &nope; \u{2780}&#55296;";
    // Every name the platform reads (provider_text.rs), as its decoder reads it, a space for the one that joins words.
    let every_name =
        "&amp;-&apos;-&gt;-&ldquo;-&lsquo;-&lt;-&middot;-&nbsp;-&quot;-&rdquo;-&rsquo;-&sim;-&#39;";
    let decoded = decode_provider_html_text(every_name).replace('\u{a0}', " ");
    assert!(entity_references(&decoded).is_empty());
    for (said_as, shown) in [
        (html, words),
        (escaped, read),
        (every_name, decoded.as_str()),
        ("줄\n\n  글", "줄\n\n  글"),
    ] {
        let written = said_as.replace('\'', "''");
        for (auction, column, at) in [
            (
                &COURT,
                "silver_court_auction_appraisal_point SET content",
                "/cases/0/appraisal_points/0/content",
            ),
            (
                &PUBLIC,
                "silver_onbid_announcement_detail SET anncm_al_cont",
                "/announcements/0/anncm_al_cont",
            ),
        ] {
            let [own, _] = said(auction, &format!("UPDATE {column} = '{written}';"))?;
            assert_eq!(own.pointer(at), Some(&json!(shown)), "{}", auction.lane);
        }
    }
    Ok(())
}

#[test]
fn a_document_holds_the_registry_s_fields_and_no_other() -> anyhow::Result<()> {
    for auction in [&PUBLIC, &COURT] {
        let documents = documents(auction, "")?;
        let mut written = BTreeSet::new();
        json_paths(
            &serde_json::from_str(&documents[0].1)?,
            auction.section,
            &mut written,
        );
        assert_eq!(written, registered_paths(auction.lane, auction.section)?);
    }
    Ok(())
}

/// Only the places move: the one that stood under [`OTHER`] stands under [`MOVED`] now. It alone is built again, its
/// document as it was, and the run is held to the places it was asked for.
#[test]
fn a_place_s_new_number_builds_its_document_again() -> anyhow::Result<()> {
    for auction in [&PUBLIC, &COURT] {
        let folder = auction.stage()?;
        let whole = documents(auction, "")?;
        let connection = open_engine(None, None)?;
        setup(&connection, auction)?;
        let (_, targets) = partial_for_test(
            folder,
            &connection,
            EDITION,
            &[PLACES_SOURCE.as_str(), NUMBERS_SOURCE.as_str()],
            &|| stand(&connection, &[OTHER]),
            &|| stand(&connection, &[MOVED, OTHER]),
        )?;
        assert_eq!(targets, 1);
        folder.build(
            &connection,
            false,
            "999990000000000002",
            "2099-01-02T00:00:00Z",
        )?;
        let rows = built(&connection, auction)?;
        let [(pnu, document, place, _)] = rows.as_slice() else {
            anyhow::bail!("the renumbered place alone: {rows:?}");
        };
        assert_eq!((pnu.as_str(), place.as_deref()), (MOVED, Some("P-2")));
        assert_eq!(*document, whole[1].1);
        assert_eq!(refused(auction, &connection)?, 0);
        // A document of a place in no step, then the asked place without one.
        for (change, breaches) in [
            (
                "INSERT INTO built SELECT * REPLACE ('P-9' AS place_id) FROM built;",
                1,
            ),
            ("DELETE FROM built WHERE place_id = 'P-2';", 2),
        ] {
            connection.execute_batch(change)?;
            assert_eq!(refused(auction, &connection)?, breaches, "{change}");
        }
    }
    Ok(())
}
