//! The keys whose rows differ between two relations, found by folding each side, never by a
//! row-wise difference of both.
//!
//! Each side is folded per key to its row count and the sum of its rows' hashes, and the keys whose
//! folds differ, or that one side lacks, are kept. A row-wise `EXCEPT` of two sides holds every row
//! of both in the engine at once: on 2026-12-12..15 the parcel profile's partial runs filled their
//! 50 GiB task disk spilling the zonings of 시도 41 that way (#2402). The fold holds one row per key
//! and side instead. Every comparison of two sides in this crate goes through here; the rule
//! `tools/semgrep/rules/two-sides-are-compared-by-the-shared-fold.yml` refuses an `EXCEPT`
//! anywhere else.
//!
//! The sides are stacked `UNION ALL BY NAME`, so their columns take one type as `EXCEPT` gave them
//! (an `INTEGER` and a `BIGINT` of the same value hash alike) and a column one side lacks reads as
//! null on it. Keys group with nulls equal, as `EXCEPT` matched them. Duplicates count: a row held
//! twice on one side and once on the other differs. Two different row multisets of one key whose
//! hash sums collide read as unchanged, the price of not holding the rows.

use lakehouse_domain::{
    LakehouseTableContract, GOLD_VERSIONS_DIGEST_COLUMN, GOLD_VERSIONS_REMOVAL_COLUMN,
    GOLD_VERSION_SEQ_COLUMN,
};

/// The query of `keys` of every key whose rows differ between `left` and `right`.
///
/// `left` and `right` are relations as `FROM` takes them: a table, a table function such as
/// `read_parquet(...)` or a parenthesized query. With no `keys` the sides are compared whole: the
/// query gives one row (`changed`) when they differ and none when they hold the same rows.
#[must_use]
pub fn changed_keys_sql(keys: &[&str], left: &str, right: &str) -> String {
    let grouped = if keys.is_empty() {
        String::new()
    } else {
        format!("{}, ", keys.join(", "))
    };
    let folds = format!(
        "SELECT {grouped}fold_side, count(*) AS fold_rows, \
         sum(hash(*COLUMNS(* EXCLUDE (fold_side)))::HUGEINT) AS fold_hash \
         FROM (SELECT *, 0 AS fold_side FROM {left} \
               UNION ALL BY NAME SELECT *, 1 AS fold_side FROM {right}) \
         GROUP BY {grouped}fold_side"
    );
    let (out, group) = if keys.is_empty() {
        ("1 AS changed".to_owned(), String::new())
    } else {
        (keys.join(", "), format!("GROUP BY {} ", keys.join(", ")))
    };
    format!(
        "SELECT {out} FROM ({folds}) {group}\
         HAVING count(*) = 1 OR min(fold_rows) <> max(fold_rows) OR min(fold_hash) <> max(fold_hash)"
    )
}

/// The query of how many rows each side holds that the other does not: one row, `(left_only,
/// right_only)`, `(0, 0)` when both hold the same rows.
///
/// The counts are those of `EXCEPT ALL` both ways (a row held twice on one side and once on the
/// other counts once), taken from how often each row's hash stands on each side, so no row is held.
/// `left` and `right` are relations as [`changed_keys_sql`] takes them; a caller compares what the
/// rows say by projecting both to [`content_columns`].
#[must_use]
pub fn rows_on_one_side_sql(left: &str, right: &str) -> String {
    format!(
        "SELECT CAST(coalesce(sum(greatest(left_rows - right_rows, 0)), 0) AS BIGINT) AS left_only, \
         CAST(coalesce(sum(greatest(right_rows - left_rows, 0)), 0) AS BIGINT) AS right_only \
         FROM (SELECT count(*) FILTER (fold_side = 0) AS left_rows, \
                      count(*) FILTER (fold_side = 1) AS right_rows \
               FROM (SELECT fold_side, hash(*COLUMNS(* EXCLUDE (fold_side))) AS fold_row \
                     FROM (SELECT *, 0 AS fold_side FROM {left} \
                           UNION ALL BY NAME SELECT *, 1 AS fold_side FROM {right})) \
               GROUP BY fold_row)"
    )
}

/// The columns of `contract` that hold a row's content.
///
/// Every column but what a load or a build stamps on the row, and but the digest: it stands for the
/// content and changes with the way it is made.
#[must_use]
pub fn content_columns(contract: &LakehouseTableContract) -> Vec<&'static str> {
    const STAMPED: [&str; 7] = [
        "source_record_id",
        "source_snapshot_id",
        "ingested_at_utc",
        "published_at_utc",
        GOLD_VERSIONS_DIGEST_COLUMN,
        GOLD_VERSION_SEQ_COLUMN,
        GOLD_VERSIONS_REMOVAL_COLUMN,
    ];
    contract
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !STAMPED.contains(name))
        .collect()
}

#[cfg(test)]
mod tests;
