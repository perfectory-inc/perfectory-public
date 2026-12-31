//! Which closings documents leave out, on invented sales of 2099.

use anyhow::Context as _;

use super::*;
use crate::{duckdb_parquet_stage::DuckDbParquetStage, intelligence_documents_stage::relation};

/// A Gold still holding a closed sale leaves out what was closed before it, and one holding none, everything.
#[test]
fn a_gold_leaves_out_the_closings_before_a_sale_it_holds() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let none = relation(&stage, &SILVER_PUBLIC_CLOSING, None)?;
    let closings = |rows: &[&str]| {
        rows.iter().fold(none.clone(), |all, row| {
            format!("(SELECT * FROM {all} UNION ALL BY NAME SELECT {row})")
        })
    };
    let documents = [("rounds", "c1"), ("cases", "c2"), ("sale_results", "c1")]
        .map(|(list, case)| {
            format!(
                "('P', '{{\"{list}\": [{{\"court_office_code\": \"B\", \"case_no\": \"{case}\"}}]}}')"
            )
        })
        .join(", ");
    let documents = format!("(SELECT * FROM (VALUES {documents}) t(place_id, court_auction_json))");
    let through = |rows: &[&str]| -> anyhow::Result<i64> {
        let sql = left_out_sql(COURT, &documents, &closings(rows)).context("a sale lane")?;
        let rows = stage.json_rows(&sql)?;
        let row: serde_json::Value = serde_json::from_str(rows.first().context("one row")?)?;
        row["revision"].as_i64().context("a revision")
    };
    let closing = |revision: i64, state: &str, case: &str| {
        format!(
            "{revision} AS revision, '{state}' AS row_state, 'case/B/{case}' AS subject, 'case' AS kind, \
             'B' AS court_office_code, '{case}' AS case_no"
        )
    };
    let rows = [
        "1 AS revision, 'closed' AS row_state, 'file/own' AS subject, 'file' AS kind, 'own' AS file_hash",
        &closing(3, "closed", "elsewhere"),
        &closing(2, "closed", "c1"),
        &closing(4, "removed", "c1"),
    ];
    for (held, left_out) in [(0, 0), (2, 3), (3, 1), (4, 4)] {
        assert_eq!(through(&rows[..held])?, left_out, "of {held} rows");
    }
    assert!(left_out_sql("parcel", "documents", "closings").is_none());
    Ok(())
}
