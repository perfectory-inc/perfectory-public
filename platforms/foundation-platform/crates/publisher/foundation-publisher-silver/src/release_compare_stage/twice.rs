//! A table a key leaves when two releases in a row do not hold it ([`CompareRule::closing_twice`]).
//!
//! A release is compared as every other is, and what its first absence says is set right after: the rows of a key the
//! release is the first without are appended marked missed and stay current, and one it holds again after such a release
//! is appended as it is. The next without it says its removal marker.

use lakehouse_domain::{lakehouse::MISSED_MARKER, LakehouseTableContract};

use super::{column_names, epoch, qualified, same, stamped, CompareRule, Stamp};
use crate::{duckdb_parquet_stage::DuckDbParquetStage, silver_changes::COMPARED_AT};

/// Over what `compare.sql` left: `rc_told`, its rows; `rc_staged`, `rc_changed` and `rc_removed`, its keys.
///
/// `{standing}` is the current rows of the bucket by their key, each with whether the release before left it out, whether
/// its source is done with it, and its edition; `{edition}` the release's. A release read again, or an older one, says
/// nothing of a key a later one told of. Leaves `rc_waits`, the keys missed once with their rows' number.
const TWICE_SQL: &str = "
CREATE OR REPLACE TEMP TABLE rc_standing AS
SELECT {key}, count(*) AS rc_n, bool_or(rc_missed) AS rc_missed, bool_and(rc_over) AS rc_over, max(rc_edition) AS rc_edition
FROM ({standing}) GROUP BY {key};

INSERT INTO rc_changed SELECT {s_key} FROM rc_standing s
WHERE s.rc_missed AND EXISTS (SELECT 1 FROM rc_staged c WHERE {same})
  AND NOT EXISTS (SELECT 1 FROM rc_changed c WHERE {same});

CREATE OR REPLACE TEMP TABLE rc_waits AS
SELECT {s_key}, s.rc_n, s.rc_edition < {edition} AS rc_first FROM rc_standing s
WHERE EXISTS (SELECT 1 FROM rc_removed c WHERE {same}) AND NOT (s.rc_edition < {edition} AND (s.rc_missed OR s.rc_over));

DELETE FROM rc_removed c WHERE EXISTS (SELECT 1 FROM rc_waits s WHERE {same});
DELETE FROM rc_waits WHERE NOT rc_first;

CREATE OR REPLACE TEMP VIEW rc_changes AS
FROM rc_told UNION ALL SELECT {missed} FROM ({waiting}) m;
";

/// `compare`, the statements of one bucket's compare, and after them what two releases in a row add to it. `edition` is
/// the release's as a value of the table's edition column, `at_once_when` what one release is enough by.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub(super) fn render(
    (compare, at_once_when): (&str, &str),
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    (main, in_bucket): (&str, &str),
    edition: &(&'static str, String),
    stamp: Stamp<'_>,
) -> Option<String> {
    let latest = contract.current_row_latest()?;
    let columns = column_names(contract);
    let (column, value) = edition;
    let standing = format!(
        "(SELECT {narrow}, {removal} IS NOT DISTINCT FROM '{MISSED_MARKER}' AS rc_missed, ({at_once_when}) IS TRUE AS rc_over, \
         {column} AS rc_edition FROM (SELECT * FROM {main}) CROSS JOIN (SELECT {at} AS {COMPARED_AT}) WHERE {in_bucket}) rc_rows",
        narrow = super::narrow(rule),
        removal = rule.removal_column,
        at = epoch(stamp.run_at),
    );
    let says: Vec<&str> = rule
        .key
        .iter()
        .copied()
        .chain(["rc_missed", "rc_over", "rc_edition"])
        .collect();
    let waiting = format!(
        "(SELECT * FROM (SELECT * FROM {main}) g WHERE {in_bucket} AND EXISTS (SELECT 1 FROM rc_waits k WHERE {})) rc_stays",
        same(rule, "k", "g")
    );
    let mut sql = TWICE_SQL.to_owned();
    for (name, said) in [
        (
            "{standing}",
            latest.current_rows_sql(&standing, &says, "TRUE"),
        ),
        (
            "{waiting}",
            latest.current_rows_sql(&waiting, &columns, "TRUE"),
        ),
        (
            "{missed}",
            stamped(
                &columns,
                rule,
                Some(edition),
                stamp,
                "m",
                Some(MISSED_MARKER),
            ),
        ),
        ("{key}", rule.key.join(", ")),
        ("{s_key}", qualified(rule, "s")),
        ("{same}", same(rule, "s", "c")),
        ("{edition}", value.clone()),
    ] {
        sql = sql.replace(name, &said);
    }
    Some(format!(
        "{}\n{sql}",
        compare.replace("rc_changes", "rc_told")
    ))
}

/// How many rows of the bucket just compared are missed once: none of a table one release closes a key of.
///
/// # Errors
/// `DuckDB` fails.
pub(super) fn missed_rows(stage: &DuckDbParquetStage, rule: &CompareRule) -> anyhow::Result<u64> {
    if rule.closed_at_once_when.is_none() {
        return Ok(0);
    }
    let rows: i64 = stage.connection().query_row(
        "SELECT CAST(coalesce(sum(rc_n), 0) AS BIGINT) FROM rc_waits",
        [],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(rows)?)
}

/// Adds to `rc_left` the keys of the bucket just compared whose current rows do not stay beside the release's: those it
/// holds and those it removes.
///
/// # Errors
/// `DuckDB` fails.
pub fn note_left(stage: &DuckDbParquetStage, rule: &CompareRule) -> anyhow::Result<()> {
    let key = rule.key.join(", ");
    stage.connection().execute_batch(&format!(
        "CREATE TEMP TABLE IF NOT EXISTS rc_left AS SELECT {key} FROM rc_removed WITH NO DATA; \
         INSERT INTO rc_left SELECT {key} FROM rc_removed UNION ALL SELECT {key} FROM rc_staged;"
    ))?;
    Ok(())
}

/// The keys [`note_left`] noted, as a predicate on the key columns.
#[must_use]
pub fn left(rule: &CompareRule) -> String {
    let key = rule.key.join(", ");
    format!("({key}) IN (SELECT ({key}) FROM rc_left)")
}
