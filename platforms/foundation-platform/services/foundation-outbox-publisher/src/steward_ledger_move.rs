//! The lineage steward tables move once to the AWS ledger with their run (root ADR-0635; coordinator 2026-12-03).
//!
//! Two hands write them: Dawneer through foundation-api (claims, decisions, approvals) and the lineage
//! stewardship run (review items, folds). The run moves to AWS with the root switch S; Dawneer stays on the
//! host until it moves too, and there the tables are read-only for foundation-api
//! (infra/compose/stewardship-read-only-here.sql). Their rows go to the AWS ledger once, through the Bronze
//! ledger's move (`bronze_ledger_move`: the same prefix, host job and rollout one-off):
//!
//! - export (inside `export-bronze-ledger-rows`): every row of the five tables as one create-only object,
//!   `<prefix><date>-lineage-stewardship.jsonl.gz`, and never again once one exists. It is refused while
//!   foundation-api may still write any of them: the deploy takes the write away before its jobs start, so a
//!   write left means the host did not, and a decision made after the export would never reach AWS.
//! - import (inside `import-bronze-ledger-rows`): one transaction, each row as it was (ids and every
//!   timestamp), in the order the references need (items, claims, each decision after the one it supersedes,
//!   approvals, folds); a row already there is kept, so a second import inserts nothing.
//!
//! All five move, not only the people's records: the fold reads a decision with its review item (by
//! `item_id`), and the run's next load replaces the items whole anyway. The run itself no longer runs on the
//! host (its host scope left it out with W121), so nothing else writes them there.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use foundation_outbox::R2ObjectStorage;
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use crate::bronze_epoch::put_create_only;
use crate::bronze_ledger_move::{gzip, parse_rows, EXPORT_PREFIX, EXPORT_SUFFIX};

/// The name the steward export carries where a source's export carries its slug.
pub(crate) const EXPORT_NAME: &str = "lineage-stewardship";
const SCHEMA: &str = "foundation-platform.lineage_steward_rows.v1";
/// The steward tables and their keys, in the order an import writes them; the host's read-only grant names
/// the same five (orchestration/tests/test_steward_move.py).
const TABLES: [(&str, &str); 5] = [
    ("lineage_review_item", "item_id"),
    ("lineage_review_claim", "item_id"),
    ("lineage_steward_decision", "decision_id"),
    ("lineage_steward_approval", "approval_id"),
    ("lineage_steward_fold", "decision_id"),
];
const DECISIONS: &str = "lineage_steward_decision";
/// The role foundation-api (Dawneer's door) writes as.
const DAWNEER_ROLE: &str = "foundation_api";

fn table_names() -> [&'static str; 5] {
    TABLES.map(|(table, _)| table)
}

/// Writes the steward export; returns its key when this call wrote it.
///
/// # Errors
/// foundation-api can still write a steward table, or the tables cannot be read or the export written.
pub(crate) async fn export(
    pool: &PgPool,
    storage: &R2ObjectStorage,
    now: DateTime<Utc>,
) -> anyhow::Result<Option<String>> {
    for table in table_names() {
        // Constants of this file, written as the documentation's literals so the role resolves as a name.
        let writable: bool = sqlx::query_scalar(&format!(
            "SELECT has_table_privilege('{DAWNEER_ROLE}', 'catalog.{table}', 'INSERT, UPDATE, DELETE, TRUNCATE')"
        ))
        .fetch_one(pool)
        .await
        .with_context(|| format!("failed to read the privileges on catalog.{table}"))?;
        ensure!(
            !writable,
            "{DAWNEER_ROLE} can still write catalog.{table}: the host did not take the steward tables \
             read-only (infra/compose/stewardship-read-only-here.sql), so nothing is exported"
        );
    }
    let mut rows = BTreeMap::new();
    let mut lines = Vec::new();
    for (table, key) in TABLES {
        let read: Vec<JsonValue> = sqlx::query_scalar(&format!(
            "SELECT to_jsonb(t) FROM catalog.{table} t ORDER BY t.{key}"
        ))
        .fetch_all(pool)
        .await
        .with_context(|| format!("failed to read catalog.{table}"))?;
        rows.insert(table, u64::try_from(read.len())?);
        lines.extend(
            read.into_iter()
                .map(|row| json!({"table": table, "row": row})),
        );
    }
    let mut body = vec![json!({
        "schema_version": SCHEMA,
        "decision": "root ADR-0635 (coordinator 2026-12-03)",
        "source": EXPORT_NAME,
        "created_at_utc": now.to_rfc3339(),
        "rows": rows,
    })];
    body.extend(lines);
    let key = format!(
        "{EXPORT_PREFIX}{}-{EXPORT_NAME}{EXPORT_SUFFIX}",
        now.format("%Y-%m-%d")
    );
    if !put_create_only(storage, &key, gzip(&body)?, "application/gzip").await? {
        return Ok(None);
    }
    println!(
        "lineage-steward-export {}",
        json!({"key": key, "rows": rows})
    );
    Ok(Some(key))
}

/// Imports the steward export `bytes` (read from `key`) into this ledger.
///
/// # Errors
/// The export is not well formed, or a row cannot be inserted; nothing is kept then.
pub(crate) async fn import(pool: &PgPool, key: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let (header, rows) = parse_rows(bytes, SCHEMA, &table_names())?;
    let mut inserted = BTreeMap::<&str, u64>::new();
    let mut tx = pool.begin().await?;
    for (table, row) in in_import_order(rows)? {
        let done = sqlx::query(&format!(
            "INSERT INTO catalog.{table} SELECT * FROM jsonb_populate_record(NULL::catalog.{table}, $1) \
             ON CONFLICT DO NOTHING"
        ))
        .bind(&row)
        .execute(&mut *tx)
        .await
        .with_context(|| format!("failed to insert a catalog.{table} row"))?;
        *inserted.entry(table).or_default() += done.rows_affected();
    }
    tx.commit().await?;
    println!(
        "lineage-steward-import {}",
        json!({"key": key, "rows": header["rows"], "inserted": inserted})
    );
    Ok(())
}

/// The rows table by table in [`TABLES`] order, each decision after the one it supersedes (a foreign key).
fn in_import_order(
    rows: Vec<(String, JsonValue)>,
) -> anyhow::Result<Vec<(&'static str, JsonValue)>> {
    let mut by_table = BTreeMap::<String, Vec<JsonValue>>::new();
    for (table, row) in rows {
        by_table.entry(table).or_default().push(row);
    }
    let mut ordered = Vec::new();
    for table in table_names() {
        let rows = by_table.remove(table).unwrap_or_default();
        let rows = if table == DECISIONS {
            superseded_first(rows)?
        } else {
            rows
        };
        ordered.extend(rows.into_iter().map(|row| (table, row)));
    }
    Ok(ordered)
}

fn superseded_first(mut waiting: Vec<JsonValue>) -> anyhow::Result<Vec<JsonValue>> {
    let mut placed = BTreeSet::<String>::new();
    let mut ordered = Vec::with_capacity(waiting.len());
    while !waiting.is_empty() {
        let (ready, rest): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|row| {
            row["supersedes_decision_id"]
                .as_str()
                .is_none_or(|superseded| placed.contains(superseded))
        });
        ensure!(
            !ready.is_empty(),
            "{} decisions supersede a decision the export does not hold",
            rest.len()
        );
        placed.extend(
            ready
                .iter()
                .filter_map(|row| row["decision_id"].as_str().map(str::to_owned)),
        );
        ordered.extend(ready);
        waiting = rest;
    }
    Ok(ordered)
}

#[cfg(test)]
mod tests;
