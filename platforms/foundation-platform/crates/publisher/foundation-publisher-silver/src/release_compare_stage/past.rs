//! An edition older than ones the table holds, set between them.
//!
//! It is compared as every release is, with the rows of the editions before it. The one after it was compared without it,
//! so what that one left unsaid is said here ([`close`], `past.sql`), and no key's current row moves.

use std::collections::BTreeSet;

use anyhow::{bail, ensure, Context};
use lakehouse_domain::LakehouseTableContract;

use super::{
    edition_text, edition_value, fingerprint, marker_order, narrow, qualified, same, stamped,
    CompareRule, Stamp,
};
use crate::{
    duckdb_parquet_stage::{column_names, literal, DuckDbParquetStage},
    row_fold::changed_keys_sql,
    silver_changes::REMOVED,
};

const PAST_SQL: &str = include_str!("past.sql");

/// The edition next after `edition` that the table holds: of `history`'s rows, or `recorded` of a release that changed no
/// row. `None` when it is the newest.
///
/// # Errors
/// The table orders its releases by no edition, or `DuckDB` fails.
pub fn next(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    history: &str,
    edition: &str,
    recorded: &BTreeSet<String>,
) -> anyhow::Result<Option<String>> {
    let column = rule
        .edition_column
        .with_context(|| format!("{} orders its releases by no edition", contract.table_name))?;
    let text = edition_text(contract, column)?;
    let held: Option<String> = stage.connection().query_row(
        &format!(
            "SELECT min({text}) FROM {history} WHERE {text} > {}",
            literal(edition)
        ),
        [],
        |row| row.get(0),
    )?;
    Ok(recorded
        .iter()
        .find(|recorded| recorded.as_str() > edition)
        .cloned()
        .into_iter()
        .chain(held)
        .min())
}

/// The rows of `history` in the editions before `edition`: what an edition set there is compared with.
///
/// # Errors
/// What [`edition_value`] refuses.
pub fn before(
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    history: &str,
    edition: Stamp<'_>,
) -> anyhow::Result<String> {
    let (column, value) = edition_value(contract, rule, edition)?
        .with_context(|| format!("{} orders its releases by no edition", contract.table_name))?;
    Ok(format!(
        "(SELECT * FROM (SELECT * FROM {history}) h WHERE {column} < {value})"
    ))
}

/// After a bucket's compare with `main` ([`before`]'s rows), leaves what the edition `next` must say of the keys it moved
/// as the view `rc_seam_rows`. Returns how many rows it says and how many removal markers.
///
/// # Errors
/// The rows would change a key's current row (they are not appended), or `DuckDB` fails.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub fn close(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rule: &CompareRule,
    (release, main, history): (&str, &str, &str),
    in_bucket: &str,
    next: Stamp<'_>,
) -> anyhow::Result<(u64, u64)> {
    let table = contract.table_name;
    let latest = contract
        .current_row_latest()
        .context("a compared table keeps a newest row per key")?;
    let Some(edition) = edition_value(contract, rule, next)? else {
        bail!("{table} orders its releases by no edition");
    };
    let columns = column_names(contract);
    let narrow = narrow(rule);
    let content = fingerprint(&rule.content);
    let before = format!(
        "(SELECT * FROM (SELECT * FROM {main}) g WHERE {in_bucket} AND EXISTS (SELECT 1 FROM rc_seam k WHERE {})) rc_before",
        same(rule, "k", "g")
    );
    let mut sql = PAST_SQL.to_owned();
    for (name, value) in [
        ("{history}", history.to_owned()),
        ("{in_bucket}", in_bucket.to_owned()),
        ("{edition}", edition.0.to_owned()),
        ("{next}", edition.1.clone()),
        ("{narrow}", narrow.clone()),
        ("{fingerprint}", content.clone()),
        (
            "{before_full}",
            latest.current_rows_sql(&before, &columns, "TRUE"),
        ),
        ("{release}", release.to_owned()),
        (
            "{stamped}",
            stamped(&columns, rule, Some(&edition), next, "r", None),
        ),
        (
            "{marker}",
            stamped(&columns, rule, Some(&edition), next, "m", Some(REMOVED)),
        ),
        ("{key}", rule.key.join(", ")),
        ("{k_key}", qualified(rule, "k")),
        ("{m_key}", qualified(rule, "m")),
        ("{marker_order}", marker_order(&columns, rule)),
        ("{same_k_h}", same(rule, "k", "h")),
        ("{same_k_m}", same(rule, "k", "m")),
        ("{same_c_m}", same(rule, "c", "m")),
    ] {
        sql = sql.replace(name, &value);
    }
    stage
        .connection()
        .execute_batch(&sql)
        .with_context(|| format!("DuckDB failed to set an older edition into {table}"))?;
    // The table's own rule over the rows it holds, and over them with what is about to be appended.
    let says: Vec<&str> = rule.key.iter().copied().chain(["rc_fp"]).collect();
    let now = |rows: &str| format!("({})", latest.current_rows_sql(rows, &says, "TRUE"));
    let moved: i64 = stage.connection().query_row(
        &format!(
            "SELECT count(*) FROM ({})",
            changed_keys_sql(
                &rule.key,
                &now("rc_held"),
                &now(&format!(
                    "(SELECT * FROM rc_held UNION ALL SELECT {narrow}, {content} AS rc_fp FROM rc_changes \
                     UNION ALL SELECT {narrow}, {content} AS rc_fp FROM rc_seam_rows)"
                )),
            )
        ),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        moved == 0,
        "an edition older than the held ones would change the current rows of {moved} keys of {table}; nothing of it is appended"
    );
    let (rows, markers): (i64, i64) = stage.connection().query_row(
        &format!(
            "SELECT count(*) FILTER (WHERE {0} IS NULL), count(*) FILTER (WHERE {0} IS NOT NULL) FROM rc_seam_rows",
            rule.removal_column
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok((u64::try_from(rows)?, u64::try_from(markers)?))
}
