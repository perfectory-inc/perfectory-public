//! The 실거래 by-PNU kind's Gold rows, in `DuckDB` inside the publisher.
//!
//! `document.sql` writes them from the deals `real_transaction_placement_stage::place` placed. The
//! caller appends what the stage writes; nothing here reads the lakehouse or commits.

use std::collections::BTreeMap;

use anyhow::Context;

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "9";

/// A document's bound (`DOCUMENT_BYTE_LIMIT`) less what its envelope is kept
/// (`DOCUMENT_ENVELOPE_BYTES`), measured as Spark's `length` does, in characters.
const DOCUMENT_BUDGET: u32 = 256 * 1024 - 1024;
/// A deal as the document carries it (`TRANSACTION_FIELDS`): its own key, by which the documents of every parcel it may
/// be on say one deal, the provider's columns as the Silver names them, how it was placed, and what it sold and at what a
/// square metre (`DEAL_PRICE`).
const TRANSACTION_FIELDS: [&str; 35] = [
    "row_key",
    "dataset_slug",
    "deal_date",
    "deal_amount_10k_krw",
    "deposit_10k_krw",
    "monthly_rent_10k_krw",
    "rent_kind",
    "building_type",
    "building_use",
    "building_name",
    "building_area_m2",
    "building_area_kind",
    "land_area_m2",
    "land_area_kind",
    "floor",
    "build_year",
    "land_use",
    "jimok",
    "jibun_raw",
    "share_dealing_type",
    "dealing_gbn",
    "cancelled",
    "cancel_date",
    "place_identity_grade",
    "place_tier",
    "place_accuracy",
    "place_accuracy_state",
    "place_lots",
    "place_area_as_of",
    "place_zone_as_of",
    "place_candidate_count",
    "place_probability",
    "sold",
    "price_10k_krw_per_m2",
    "price_basis",
];
/// What a deal sold and its price of a square metre, as the data API tells them of the same deal.
const DEAL_PRICE: &str = include_str!("../../../../config/deal-price.sql");
/// Whether a deal is of land alone; null for the homes, which that rule is not of.
const OF_LAND: &str = "CASE dataset_slug WHEN 'real_transaction_land_trade' THEN true \
    WHEN 'real_transaction_industrial_trade' THEN false WHEN 'real_transaction_commercial_trade' THEN false END";
const DOCUMENT_SQL: &str = include_str!("real_transaction_gold_stage/document.sql");
/// A double as JSON text: `DuckDB`'s own shortest text, which is a JSON number, and `NaN` and the
/// infinities, which JSON has no number for, as strings. The document is text built field by
/// field, so its numbers are written here once.
const JSON_DOUBLE: &str = "CREATE OR REPLACE MACRO json_double(v) AS \
    CASE WHEN isnan(v) THEN '\"NaN\"' WHEN isinf(v) AND v > 0 THEN '\"Infinity\"' \
      WHEN isinf(v) THEN '\"-Infinity\"' ELSE CAST(v AS VARCHAR) END";

/// The content columns of `gold.parcel_real_transaction`: every column but the digest and the two per-commit stamps.
pub const CONTENT_COLUMNS: [&str; 5] = [
    "pnu",
    "real_transaction_json",
    "transaction_total",
    "place_id",
    "place_unit",
];

/// The `row_digest` of a built row: the SHA-256 of `to_json` of every content column.
///
/// The versions table appends only the keys whose digest moved, so a column the digest left out
/// would change unseen.
#[must_use]
pub fn row_digest_sql() -> String {
    let fields = CONTENT_COLUMNS
        .iter()
        .map(|column| format!("'{column}': {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("sha256(to_json({{{fields}}})::VARCHAR)")
}

/// The JSON object of `fields`, as a `DuckDB` text expression over `priced`'s columns (`types`:
/// name → `DuckDB` type), in their order: every key, a missing value null, a date as its ISO
/// text, a double as `json_double` writes it and a list of strings as JSON.
fn entry_sql(types: &BTreeMap<String, String>, fields: &[&str]) -> anyhow::Result<String> {
    let parts = fields
        .iter()
        .map(|field| {
            let kind = types
                .get(*field)
                .with_context(|| format!("priced has no column {field}"))?;
            let value = match kind.as_str() {
                "VARCHAR" | "VARCHAR[]" => format!("to_json({field})"),
                "DATE" => format!("'\"' || CAST({field} AS VARCHAR) || '\"'"),
                "DOUBLE" => format!("json_double({field})"),
                "BIGINT" | "INTEGER" | "SMALLINT" | "TINYINT" | "HUGEINT" | "BOOLEAN" => {
                    format!("CAST({field} AS VARCHAR)")
                }
                other => anyhow::bail!("{field} is a {other}, which the document does not write"),
            };
            Ok(format!(
                "'\"{field}\":' || coalesce(CAST({value} AS VARCHAR), 'null')"
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(format!("('{{' || {} || '}}')", parts.join(" || ',' || ")))
}

/// Builds `gold_rows` and returns its row count.
///
/// The rows are [`CONTENT_COLUMNS`] and `row_digest`, from the `placed` that
/// `real_transaction_placement_stage::place` leaves, `factory_lots(place_id)` (a document though it has no deal) and
/// `served(place_id, place_unit, pnu)`; the caller adds the two per-commit stamps.
///
/// # Errors
/// Returns `DuckDB`'s error, or refuses a `placed` without a field the document carries.
pub fn gold_rows(connection: &duckdb::Connection) -> anyhow::Result<u64> {
    connection.execute_batch(JSON_DOUBLE)?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP VIEW priced AS SELECT *, {} FROM placed",
        DEAL_PRICE.replace("@land@", OF_LAND)
    ))?;
    let types = connection
        .prepare(
            "SELECT column_name, data_type FROM information_schema.columns \
             WHERE table_name = 'priced'",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<BTreeMap<String, String>, _>>()?;
    connection
        .execute_batch(
            &DOCUMENT_SQL
                .replace("{transaction}", &entry_sql(&types, &TRANSACTION_FIELDS)?)
                .replace("{budget}", &DOCUMENT_BUDGET.to_string())
                .replace("{row_digest}", &row_digest_sql()),
        )
        .context("DuckDB failed to build the 실거래 documents")?;
    let rows: i64 = connection.query_row("SELECT count(*) FROM gold_rows", [], |row| row.get(0))?;
    Ok(u64::try_from(rows)?)
}

#[cfg(test)]
mod document_tests;
