//! The sales documents hold, and which closings those leave out.
//!
//! Apart from what a closing closes ([`crate::closed_sales`]), whose rules no bake's version counts.

use lakehouse_domain::SILVER_PUBLIC_CLOSING;

/// The lanes whose documents hold sales.
pub(crate) const COURT: &str = "parcel-court-auction";
pub(crate) const ONBID: &str = "parcel-public-auction";
/// A case as one value: two courts may number a case alike.
pub(crate) const CASE: &str = "court_office_code || '/' || case_no";

/// The sales the documents of `lane` in `documents` hold, by place; `None` for a lane whose documents hold none.
pub(crate) fn held_sql(lane: &str, documents: &str) -> Option<String> {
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

/// The last `revision` of `closings` up to which `documents` leave every closed sale out; `None` for a lane whose documents
/// hold no sale.
///
/// `documents` are the rows a bake serves, and `closings` every row of `silver.public_closing`. A sale opened again counts
/// as none.
#[must_use]
pub fn left_out_sql(lane: &str, documents: &str, closings: &str) -> Option<String> {
    let held = held_sql(lane, documents)?;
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
