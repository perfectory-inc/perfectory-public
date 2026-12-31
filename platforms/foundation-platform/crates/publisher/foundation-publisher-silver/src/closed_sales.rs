//! What closing a sale closes: itself, the places its documents are under and the files it names.
//!
//! A sale is a court's case or an Onbid item. The tables keep everything of it; `silver.public_closing` says what of it is
//! not shown, from the rows [`closes_sql`] answers. [`left_out_sql`] asks a Gold which closings its documents leave out.

use std::collections::HashMap;

use anyhow::Context as _;
use foundation_publisher_core::by_pnu_gateway_contract::ByPnuLane;
use lakehouse_domain::{
    LakehouseTableContract, SILVER_COURT_AUCTION_APPRAISAL_REPORT, SILVER_COURT_AUCTION_ITEM,
    SILVER_COURT_AUCTION_ITEM_PHOTO, SILVER_COURT_AUCTION_SALE_RESULT, SILVER_MEDIA_PAPER_CHECK,
    SILVER_ONBID_ANNOUNCEMENT_DETAIL, SILVER_ONBID_REAL_ESTATE_ITEM,
    SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL, SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
    SILVER_PUBLIC_CLOSING,
};
use serde::{Deserialize, Serialize};

use crate::duckdb_parquet_stage::literal;

/// The lanes whose documents hold sales.
const COURT: &str = "parcel-court-auction";
const ONBID: &str = "parcel-public-auction";
/// A case as one value: two courts may number a case alike.
const CASE: &str = "court_office_code || '/' || case_no";

/// A sale, as a person or a table names it.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Sale {
    /// A court's case.
    Court {
        /// The court's name or its code.
        court: String,
        /// The case by either of the numbers the court gives it.
        case: String,
    },
    /// An Onbid item.
    Onbid {
        /// Its 물건관리번호.
        number: String,
    },
}

/// What one row of [`closes_sql`] closes: a sale, a place's document in a lane, or a file. The columns are those of
/// `silver.public_closing`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Closes {
    /// The court of the sale the row is of.
    pub court_office_code: Option<String>,
    /// The case of the sale the row is of.
    pub case_no: Option<String>,
    /// The Onbid item the row is of.
    pub cltr_mng_no: Option<String>,
    /// The lane of the document it closes.
    pub lane: Option<String>,
    /// The place of the document it closes.
    pub place_id: Option<String>,
    /// The file it closes.
    pub file_hash: Option<String>,
    /// In a sale's own row alone: how many of its files another sale on show names too. No row closes those.
    pub shared_files: Option<i64>,
}

/// The tables [`closes_sql`] reads.
///
/// # Errors
/// The contract of the by-PNU lanes cannot be read.
pub fn reads() -> anyhow::Result<Vec<&'static LakehouseTableContract>> {
    let mut tables = vec![
        &SILVER_COURT_AUCTION_ITEM,
        &SILVER_COURT_AUCTION_SALE_RESULT,
        &SILVER_COURT_AUCTION_ITEM_PHOTO,
        &SILVER_COURT_AUCTION_APPRAISAL_REPORT,
        &SILVER_ONBID_REAL_ESTATE_ITEM,
        &SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
        &SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
        &SILVER_ONBID_ANNOUNCEMENT_DETAIL,
        &SILVER_MEDIA_PAPER_CHECK,
    ];
    tables.extend([gold(COURT)?, gold(ONBID)?]);
    Ok(tables)
}

fn gold(lane: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    Ok(ByPnuLane::named(lane)?
        .with_context(|| format!("the contract names no lane {lane}"))?
        .gold())
}

/// The rows `at` answers of `table`.
fn rows_of<'a, S: std::hash::BuildHasher>(
    at: &'a HashMap<&str, String, S>,
    table: &LakehouseTableContract,
) -> anyhow::Result<&'a str> {
    let name = table.table_name.as_str();
    at.get(name)
        .map(String::as_str)
        .with_context(|| format!("{name} is not read"))
}

/// The sales the documents of `lane` in `documents` hold, by place; `None` for a lane whose documents hold none.
fn held_sql(lane: &str, documents: &str) -> Option<String> {
    let cases = r#"[{"court_office_code": "VARCHAR", "case_no": "VARCHAR"}]"#;
    match lane {
        COURT => Some(format!(
            "SELECT DISTINCT place_id, {CASE} AS sale FROM (
               SELECT place_id, unnest(list_concat(said.rounds, said.items, said.cases, said.sale_results), recursive := true)
               FROM (SELECT place_id, from_json(court_auction_json, '{{\"rounds\": {cases}, \"items\": {cases}, \"cases\": {cases}, \"sale_results\": {cases}}}') AS said
                 FROM {documents}))"
        )),
        // At any depth: an item's document lists the items sold together with it.
        ONBID => Some(format!(
            "SELECT DISTINCT place_id, unnest(json_extract_string(public_auction_json, '$..cltr_mng_no')) AS sale FROM {documents}"
        )),
        _ => None,
    }
}

/// The function [`lots_sql`] calls, for its session to make first: the rule a document's SQL places a sale by.
pub const LOT_RULE: &str = include_str!("../../../../datasets/functions/auction_lot.sql");

/// The lots the sales of `lane` lie on, as rows of `pnu` and `sale` (a case as [`CASE`] writes it, or an item's number).
///
/// `at` answers a table's rows by its name ([`reads`]). Of the rows in force these are the lots a document made of them is
/// found by; of every row, those of each document still served that was made of an earlier one.
///
/// # Errors
/// `lane` holds no sale, or `at` answers no rows of a table.
pub fn lots_sql<S: std::hash::BuildHasher>(
    lane: &str,
    at: &HashMap<&str, String, S>,
) -> anyhow::Result<String> {
    let rows = |table: &LakehouseTableContract| rows_of(at, table);
    match lane {
        COURT => Ok(format!(
            "SELECT auction_lot(pnu, source_code_pnu_raw) AS pnu, {CASE} AS sale FROM {items} WHERE auction_lot(pnu, source_code_pnu_raw) IS NOT NULL
             UNION SELECT pnu, {CASE} FROM {results} WHERE pnu IS NOT NULL",
            items = rows(&SILVER_COURT_AUCTION_ITEM)?,
            results = rows(&SILVER_COURT_AUCTION_SALE_RESULT)?,
        )),
        // An item's document lists the items sold together with it.
        ONBID => Ok(format!(
            "WITH lots AS (
               SELECT DISTINCT auction_lot(pnu, ltno_pnu_raw) AS pnu, cltr_mng_no FROM {items} WHERE auction_lot(pnu, ltno_pnu_raw) IS NOT NULL
             )
             SELECT pnu, cltr_mng_no AS sale FROM lots
             UNION
             SELECT pnu, unnest(json_extract_string(batc_bid_cltr_clg_list_json, '$..cltrMngNo')) FROM lots JOIN {details} USING (cltr_mng_no)",
            items = rows(&SILVER_ONBID_REAL_ESTATE_ITEM)?,
            details = rows(&SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL)?,
        )),
        _ => anyhow::bail!("the documents of {lane} hold no sale"),
    }
}

/// What closing `sales` closes, as rows of [`Closes`]. A sale no table names has no row; every other has one of itself.
///
/// `at` answers a table's rows, the superseded ones among them, by its name ([`reads`]): a document or a file an earlier
/// row named may still be served.
///
/// # Errors
/// `at` answers no rows of a table.
pub fn closes_sql<S: std::hash::BuildHasher>(
    sales: &[Sale],
    at: &HashMap<&str, String, S>,
) -> anyhow::Result<String> {
    let rows = |table: &LakehouseTableContract| rows_of(at, table);
    let current = |table: &LakehouseTableContract, columns: &[&str]| -> anyhow::Result<String> {
        Ok(table
            .current_row_latest()
            .with_context(|| format!("{} keeps no newest row per key", table.table_name.as_str()))?
            .current_rows_sql(rows(table)?, columns, "TRUE"))
    };
    let held = |lane: &str| -> anyhow::Result<String> {
        held_sql(lane, rows(gold(lane)?)?)
            .with_context(|| format!("the documents of {lane} hold no sale"))
    };
    Ok(format!(
        "WITH asked AS (
           SELECT unnest(from_json({asked}, '[{{\"court\": \"VARCHAR\", \"case\": \"VARCHAR\", \"number\": \"VARCHAR\"}}]'), recursive := true)
         ), sales AS (
           SELECT DISTINCT {CASE} AS sale, court_office_code, case_no, CAST(NULL AS VARCHAR) AS cltr_mng_no
           FROM (
             SELECT court_office_code, court_name, case_no, user_case_no FROM {items}
             UNION SELECT court_office_code, court_name, case_no, user_case_no FROM {results}
           ) JOIN asked ON asked.court IN (court_office_code, court_name) AND asked.\"case\" IN (case_no, user_case_no)
           UNION ALL
           SELECT DISTINCT cltr_mng_no, NULL, NULL, cltr_mng_no FROM {onbid_items} JOIN asked ON number = cltr_mng_no
         ), on_show AS (
           SELECT {CASE} AS sale FROM ({items_now}) WHERE item_in_progress_yn = 'Y' AND sale_date IS NOT NULL
           UNION SELECT cltr_mng_no FROM ({onbid_items_now}) WHERE bid_ends_at IS NOT NULL
         ), received AS (
           SELECT {CASE} AS sale, sha256 FROM {photos}
           UNION SELECT {CASE}, sha256 FROM {reports}
           UNION SELECT cltr_mng_no, sha256 FROM {onbid_photos}
           UNION SELECT cltr_mng_no, unnest(json_extract_string(apsl_evl_clg_list_json, '$..sha256')) FROM {details}
           UNION
           SELECT cltr_mng_no, unnest(json_extract_string(atch_file_list_json, '$..sha256'))
           FROM (SELECT DISTINCT cltr_mng_no, onbid_pbanc_no, pbct_no FROM {onbid_items}) JOIN {announcements} USING (onbid_pbanc_no, pbct_no)
         ), files AS (
           -- A paper is shown as the copy its check made.
           SELECT sale, sha256, sha256 AS file_hash FROM received WHERE sha256 IS NOT NULL
           UNION SELECT sale, sha256, shown_sha256 FROM received JOIN {checks} USING (sha256) WHERE shown_sha256 IS NOT NULL
         ), shared AS (
           SELECT DISTINCT file_hash FROM files SEMI JOIN on_show USING (sale) ANTI JOIN sales USING (sale)
         ), held AS (
           SELECT '{COURT}' AS lane, place_id, sale FROM ({court})
           UNION ALL SELECT '{ONBID}', place_id, sale FROM ({onbid})
         )
         SELECT * EXCLUDE (sale) FROM (
           SELECT sales.*, coalesce(shared_files, 0) AS shared_files
           FROM sales LEFT JOIN (
             SELECT sale, count(DISTINCT sha256) AS shared_files FROM files SEMI JOIN shared USING (file_hash) GROUP BY sale
           ) USING (sale)
           -- Without its place a row would close the lane.
           UNION ALL BY NAME SELECT sales.*, lane, place_id FROM sales JOIN held USING (sale) WHERE place_id IS NOT NULL
           UNION ALL BY NAME
           SELECT DISTINCT sales.*, file_hash FROM sales JOIN files USING (sale) ANTI JOIN shared USING (file_hash)
         ) ORDER BY ALL",
        asked = literal(&serde_json::to_string(sales)?),
        items = rows(&SILVER_COURT_AUCTION_ITEM)?,
        results = rows(&SILVER_COURT_AUCTION_SALE_RESULT)?,
        onbid_items = rows(&SILVER_ONBID_REAL_ESTATE_ITEM)?,
        items_now = current(
            &SILVER_COURT_AUCTION_ITEM,
            &["court_office_code", "case_no", "item_in_progress_yn", "sale_date"]
        )?,
        onbid_items_now = current(
            &SILVER_ONBID_REAL_ESTATE_ITEM,
            &["cltr_mng_no", "bid_ends_at"]
        )?,
        photos = rows(&SILVER_COURT_AUCTION_ITEM_PHOTO)?,
        reports = rows(&SILVER_COURT_AUCTION_APPRAISAL_REPORT)?,
        onbid_photos = rows(&SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO)?,
        details = rows(&SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL)?,
        announcements = rows(&SILVER_ONBID_ANNOUNCEMENT_DETAIL)?,
        checks = rows(&SILVER_MEDIA_PAPER_CHECK)?,
        court = held(COURT)?,
        onbid = held(ONBID)?,
    ))
}

/// The last `revision` of `closings` up to which `documents` leave every closed sale out; `None` for a lane whose documents
/// hold no sale.
///
/// `documents` are the rows a bake serves, and `closings` every row of `silver.public_closing`. A sale opened again counts
/// as none.
#[must_use]
pub fn left_out_sql(lane: ByPnuLane, documents: &str, closings: &str) -> Option<String> {
    let held = held_sql(lane.name(), documents)?;
    let closed = SILVER_PUBLIC_CLOSING
        .current_row_latest()?
        .current_rows_sql(closings, &["*"], "kind = 'case'");
    Some(format!(
        "SELECT coalesce(
           (SELECT min(revision) - 1 FROM (SELECT revision, coalesce({CASE}, cltr_mng_no) AS sale FROM ({closed}))
             SEMI JOIN ({held}) USING (sale)),
           (SELECT max(revision) FROM {closings}), 0) AS revision"
    ))
}

#[cfg(test)]
mod tests;
